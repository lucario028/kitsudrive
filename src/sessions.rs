//! Estado de conexión y exploración independiente por proveedor.

use crate::gdrive::{DriveClient, DriveEndpoints};
use crate::gdrive_oauth::TokenSet;
use crate::kumoyami::{lookup_directory, KumoClient, KumoEndpoints, KumoInfo};
use crate::models::{AppConfig, AuthMode, ConnectionProfile, RemoteEntry, SourceKind};
use crate::openlist::OpenListClient;
use crate::persist::{self, StorePaths};
use std::collections::HashSet;
use uuid::Uuid;

/// Instantánea de exploración de un proveedor.
#[derive(Debug, Clone)]
pub struct BrowseState {
    pub current_path: String,
    pub history: Vec<String>,
    pub history_index: usize,
    pub entries: Vec<RemoteEntry>,
    pub selected: HashSet<String>,
    pub filter: String,
    pub provider: String,
    pub drive_crumbs: Vec<(String, String)>,
    pub kumo_library: bool,
}

impl BrowseState {
    pub fn for_source(source: SourceKind) -> Self {
        let (path, crumbs): (String, Vec<(String, String)>) = match source {
            SourceKind::GoogleDrive => ("root".into(), vec![("root".into(), "Mi unidad".into())]),
            SourceKind::KumoYami | SourceKind::OpenList => ("/".into(), Vec::new()),
        };
        Self {
            current_path: path.clone(),
            history: vec![path],
            history_index: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            filter: String::new(),
            provider: String::new(),
            drive_crumbs: crumbs,
            kumo_library: false,
        }
    }
}

/// Sesión viva de un proveedor: conexión, perfil y listado.
#[derive(Debug, Clone)]
pub struct ProviderSession {
    pub source: SourceKind,
    pub connected: bool,
    pub connecting: bool,
    pub user_label: String,
    pub profile_id: Option<Uuid>,
    pub browse: BrowseState,
}

impl ProviderSession {
    pub fn new(source: SourceKind) -> Self {
        Self {
            source,
            connected: false,
            connecting: false,
            user_label: String::new(),
            profile_id: None,
            browse: BrowseState::for_source(source),
        }
    }

    pub fn status_es(&self) -> &'static str {
        if self.connecting {
            "Conectando…"
        } else if self.connected {
            "Conectado"
        } else {
            "Sin conexión"
        }
    }
}

/// Tres sesiones independientes. Cambiar de pestaña no desconecta a las demás.
#[derive(Debug, Clone)]
pub struct SessionHub {
    pub active: SourceKind,
    pub openlist: ProviderSession,
    pub drive: ProviderSession,
    pub kumo: ProviderSession,
}

impl SessionHub {
    pub fn new(active: SourceKind) -> Self {
        Self {
            active,
            openlist: ProviderSession::new(SourceKind::OpenList),
            drive: ProviderSession::new(SourceKind::GoogleDrive),
            kumo: ProviderSession::new(SourceKind::KumoYami),
        }
    }

    pub fn session(&self, source: SourceKind) -> &ProviderSession {
        match source {
            SourceKind::OpenList => &self.openlist,
            SourceKind::GoogleDrive => &self.drive,
            SourceKind::KumoYami => &self.kumo,
        }
    }

    pub fn session_mut(&mut self, source: SourceKind) -> &mut ProviderSession {
        match source {
            SourceKind::OpenList => &mut self.openlist,
            SourceKind::GoogleDrive => &mut self.drive,
            SourceKind::KumoYami => &mut self.kumo,
        }
    }

    pub fn active_session(&self) -> &ProviderSession {
        self.session(self.active)
    }

    /// Cambia el proveedor visible y conserva las otras sesiones intactas.
    pub fn switch_to(&mut self, source: SourceKind) {
        self.active = source;
    }

    pub fn mark_connecting(&mut self, source: SourceKind) {
        let session = self.session_mut(source);
        session.connecting = true;
    }

    pub fn mark_connected(
        &mut self,
        source: SourceKind,
        user_label: impl Into<String>,
        profile_id: Option<Uuid>,
    ) {
        let session = self.session_mut(source);
        session.connecting = false;
        session.connected = true;
        session.user_label = user_label.into();
        if profile_id.is_some() {
            session.profile_id = profile_id;
        }
    }

    pub fn mark_disconnected(&mut self, source: SourceKind) {
        let session = self.session_mut(source);
        session.connecting = false;
        session.connected = false;
        session.user_label.clear();
        session.browse.entries.clear();
        session.browse.selected.clear();
    }

    pub fn is_connected(&self, source: SourceKind) -> bool {
        self.session(source).connected
    }

    pub fn store_listing(
        &mut self,
        source: SourceKind,
        path: String,
        entries: Vec<RemoteEntry>,
        provider: String,
    ) {
        let session = self.session_mut(source);
        if session.browse.current_path != path {
            session.browse.current_path = path.clone();
            if session.browse.history.last() != Some(&path) {
                session.browse.history.push(path);
                session.browse.history_index = session.browse.history.len() - 1;
            }
            session.browse.selected.clear();
        }
        session.browse.entries = entries;
        session.browse.provider = provider;
    }
}

pub fn profile_for_source(config: &AppConfig, source: SourceKind) -> Option<ConnectionProfile> {
    let wanted = match source {
        SourceKind::OpenList => config.last_profile_id,
        SourceKind::GoogleDrive => config.last_drive_profile_id,
        SourceKind::KumoYami => config.last_kumo_profile_id,
    };
    if let Some(id) = wanted {
        if let Some(profile) = config
            .profiles
            .iter()
            .find(|p| p.id == id && p.source == source)
            .cloned()
        {
            return Some(profile);
        }
    }
    config.profiles.iter().find(|p| p.source == source).cloned()
}

pub fn can_auto_connect(
    source: SourceKind,
    profile: &ConnectionProfile,
    paths: &StorePaths,
) -> bool {
    match source {
        SourceKind::OpenList => !profile.base_url.trim().is_empty(),
        SourceKind::GoogleDrive => {
            if profile.drive_client_id.trim().is_empty() {
                return false;
            }
            let tokens = persist::load_drive_tokens(paths)
                .get(&profile.id.to_string())
                .cloned()
                .unwrap_or_default();
            !tokens.access_token.is_empty() || !tokens.refresh_token.is_empty()
        }
        SourceKind::KumoYami => {
            !profile.base_url.trim().is_empty() || !profile.kumo_server_code.trim().is_empty()
        }
    }
}

#[derive(Clone)]
pub struct OpenListReady {
    pub client: OpenListClient,
    pub user_label: String,
    pub entries: Vec<RemoteEntry>,
    pub provider: String,
}

#[derive(Clone)]
pub struct DriveReady {
    pub client: DriveClient,
    pub user_label: String,
    pub entries: Vec<RemoteEntry>,
}

#[derive(Clone)]
pub struct KumoReady {
    pub client: KumoClient,
    pub info: KumoInfo,
    pub user_label: String,
    pub token: String,
    pub entries: Vec<RemoteEntry>,
    pub files_url: String,
    pub library_url: String,
}

pub async fn connect_and_load_openlist(url: &str, auth: AuthMode) -> Result<OpenListReady, String> {
    let client = OpenListClient::new(url, auth).map_err(|e| e.to_string())?;
    let _ = client.ping().await;
    let user = client.authenticate().await.map_err(|e| e.to_string())?;
    let listing = client
        .list_all("/", "", false)
        .await
        .map_err(|e| e.to_string())?;
    let user_label = if user.username.is_empty() {
        "conectado".into()
    } else {
        user.username
    };
    Ok(OpenListReady {
        client,
        user_label,
        entries: listing.entries,
        provider: listing.provider,
    })
}

pub async fn connect_and_load_drive(
    profile: &ConnectionProfile,
    tokens: TokenSet,
    endpoints: DriveEndpoints,
    paths: Option<StorePaths>,
) -> Result<DriveReady, String> {
    let client = DriveClient::new(
        profile.drive_client_id.clone(),
        profile.drive_client_secret.clone(),
        tokens,
        profile.id.to_string(),
        endpoints,
        paths,
    )
    .map_err(|e| e.to_string())?;
    let user_label = client.about_user().await.map_err(|e| e.to_string())?;
    let listing = client
        .list_folder("root", None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(DriveReady {
        client,
        user_label,
        entries: listing.entries,
    })
}

pub async fn connect_and_load_kumo(
    profile: &ConnectionProfile,
    stored_token: String,
    endpoints: &KumoEndpoints,
) -> Result<KumoReady, String> {
    let mut files_url = profile.base_url.clone();
    let mut library_url = profile.kumo_library_url.clone();
    if files_url.trim().is_empty() && !profile.kumo_server_code.trim().is_empty() {
        let resolved = lookup_directory(&profile.kumo_server_code, endpoints)
            .await
            .map_err(|e| e.to_string())?;
        files_url = resolved.files_url;
        if library_url.trim().is_empty() {
            library_url = resolved.library_url;
        }
    }
    if files_url.trim().is_empty() {
        return Err("El perfil de KumoYami no tiene URL ni código de servidor".into());
    }
    if library_url.trim().is_empty() {
        library_url = files_url.clone();
    }
    let mut token = stored_token;
    if token.is_empty() {
        if let AuthMode::Token { token: saved } = &profile.auth {
            token = saved.clone();
        }
    }
    let client =
        KumoClient::new(&files_url, &library_url, token.clone()).map_err(|e| e.to_string())?;
    if token.is_empty() {
        if let AuthMode::Password {
            username, password, ..
        } = &profile.auth
        {
            if !username.is_empty() {
                token = client
                    .login_password(username, password)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let info = client.info().await.map_err(|e| e.to_string())?;
    let user_label = client
        .me_label()
        .await
        .unwrap_or_else(|_| info.name.clone());
    let entries = client.list_files("/").await.map_err(|e| e.to_string())?;
    Ok(KumoReady {
        client,
        info,
        user_label,
        token,
        entries,
        files_url,
        library_url,
    })
}

pub async fn auto_connect_from_saved(
    source: SourceKind,
    config: &AppConfig,
    paths: &StorePaths,
    drive_endpoints: DriveEndpoints,
    kumo_endpoints: &KumoEndpoints,
) -> Result<AutoConnectResult, String> {
    let profile = profile_for_source(config, source)
        .ok_or_else(|| format!("No hay un perfil guardado de {}", source.label_es()))?;
    if !can_auto_connect(source, &profile, paths) {
        return Err(format!(
            "{} no tiene credenciales guardadas suficientes para conectar solo",
            source.label_es()
        ));
    }
    match source {
        SourceKind::OpenList => {
            let ready = connect_and_load_openlist(&profile.base_url, profile.auth.clone()).await?;
            Ok(AutoConnectResult::OpenList { profile, ready })
        }
        SourceKind::GoogleDrive => {
            let tokens = persist::load_drive_tokens(paths)
                .get(&profile.id.to_string())
                .cloned()
                .unwrap_or_default();
            let ready =
                connect_and_load_drive(&profile, tokens, drive_endpoints, Some(paths.clone()))
                    .await?;
            Ok(AutoConnectResult::Drive { profile, ready })
        }
        SourceKind::KumoYami => {
            let stored = persist::load_kumo_tokens(paths)
                .get(&profile.id.to_string())
                .cloned()
                .unwrap_or_default();
            let ready = connect_and_load_kumo(&profile, stored, kumo_endpoints).await?;
            Ok(AutoConnectResult::Kumo { profile, ready })
        }
    }
}

pub enum AutoConnectResult {
    OpenList {
        profile: ConnectionProfile,
        ready: OpenListReady,
    },
    Drive {
        profile: ConnectionProfile,
        ready: DriveReady,
    },
    Kumo {
        profile: ConnectionProfile,
        ready: KumoReady,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::RemoteEntry;

    fn sample_entry(name: &str) -> RemoteEntry {
        RemoteEntry {
            name: name.into(),
            path: format!("/{name}"),
            size: 1,
            is_dir: false,
            modified: None,
            created: None,
            sign: String::new(),
            obj_type: 0,
            resource_key: String::new(),
            mime_type: String::new(),
            export_ext: String::new(),
            locked: false,
        }
    }

    #[test]
    fn cambiar_proveedor_conserva_conexion_y_listado() {
        let mut hub = SessionHub::new(SourceKind::OpenList);
        hub.mark_connected(SourceKind::OpenList, "admin", None);
        hub.store_listing(
            SourceKind::OpenList,
            "/".into(),
            vec![sample_entry("docs")],
            "OpenList".into(),
        );
        hub.switch_to(SourceKind::GoogleDrive);
        hub.switch_to(SourceKind::KumoYami);
        assert!(hub.is_connected(SourceKind::OpenList));
        hub.switch_to(SourceKind::OpenList);
        assert!(hub.is_connected(SourceKind::OpenList));
        assert_eq!(hub.session(SourceKind::OpenList).status_es(), "Conectado");
        assert_eq!(hub.session(SourceKind::OpenList).user_label, "admin");
        assert_eq!(hub.session(SourceKind::OpenList).browse.entries.len(), 1);
        assert!(!hub.is_connected(SourceKind::GoogleDrive));
        assert_eq!(
            hub.session(SourceKind::GoogleDrive).status_es(),
            "Sin conexión"
        );
    }
}
