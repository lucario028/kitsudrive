use eframe::egui::{
    self, Align, Color32, FontId, Layout, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};
use openlist_descargas::engine::DownloadManager;
use openlist_descargas::format::{
    format_bytes, format_datetime, format_eta, format_percent, format_speed,
};
use openlist_descargas::gdrive::{profile_key, DriveClient, DriveEndpoints};
use openlist_descargas::gdrive_oauth::{
    parse_credentials_json, run_desktop_oauth, OAuthClientConfig, TokenSet,
};
use openlist_descargas::gdrive_url::parse_drive_ref;
use openlist_descargas::kumoyami::{
    lookup_directory, parse_kumo_link, DevicePoll, DeviceStart, KumoClient, KumoEndpoints, KumoInfo,
};
use openlist_descargas::models::{
    parent_remote, sanitize_relative, AppConfig, AuthMode, ConnectionProfile, DownloadQueue,
    ExistingFilePolicy, MountInfo, RemoteEntry, SourceKind, TaskStatus,
};
use openlist_descargas::mounts::{
    detect_mounts, device_id_for_path, mount_for_path, space_for_path,
};
use openlist_descargas::openlist::OpenListClient;
use openlist_descargas::persist::{self, StorePaths};
use openlist_descargas::recursive::{
    expand_drive_selection, expand_kumo_selection, expand_selection, password_for,
};
use openlist_descargas::sessions::{
    auto_connect_from_saved, can_auto_connect, profile_for_source, AutoConnectResult, BrowseState,
    SessionHub,
};
use openlist_descargas::space::{
    pending_bytes_on_volume, project_space, projection_summary_es, selection_size, SpaceLevel,
    SpaceProjection, VolumeRef,
};
use openlist_descargas::vault;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use uuid::Uuid;

const ACCENT: Color32 = Color32::from_rgb(46, 196, 182);
const ACCENT_DIM: Color32 = Color32::from_rgb(28, 122, 114);
const BG: Color32 = Color32::from_rgb(16, 20, 26);
const PANEL: Color32 = Color32::from_rgb(24, 30, 38);
const PANEL_ALT: Color32 = Color32::from_rgb(32, 40, 50);
const TEXT: Color32 = Color32::from_rgb(230, 236, 240);
const MUTED: Color32 = Color32::from_rgb(150, 162, 174);
const DANGER: Color32 = Color32::from_rgb(232, 93, 93);
const WARN: Color32 = Color32::from_rgb(240, 180, 70);
const OK: Color32 = Color32::from_rgb(90, 200, 130);
const WIDE: f32 = 1100.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    Guest,
    Password,
    Token,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppSection {
    Explore,
    Queues,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KumoMode {
    Files,
    Library,
}

enum BgMsg {
    Connected {
        user_label: String,
        client: OpenListClient,
    },
    DriveConnected {
        user_label: String,
        client: DriveClient,
    },
    KumoConnected {
        user_label: String,
        client: KumoClient,
        info: KumoInfo,
        token: String,
    },
    AutoReady(AutoConnectResult),
    ConnectError {
        source: SourceKind,
        message: String,
    },
    DriveTokens(TokenSet),
    CredentialsImported {
        client_id: String,
        client_secret: String,
    },
    DirectoryResolved {
        files_url: String,
        library_url: String,
        name: String,
    },
    DeviceStarted(DeviceStart),
    DeviceApproved(String),
    Listed {
        source: SourceKind,
        path: String,
        entries: Vec<RemoteEntry>,
        provider: String,
    },
    ListError {
        source: SourceKind,
        path: String,
        message: String,
        needs_password: bool,
    },
    SearchDone {
        source: SourceKind,
        entries: Vec<RemoteEntry>,
    },
    Queued {
        queue_id: Uuid,
        files: Vec<openlist_descargas::recursive::QueuedFile>,
        password: String,
        source: SourceKind,
        base_url: String,
        auth: AuthMode,
        profile_id: Option<Uuid>,
    },
    QueueError(String),
    FolderPicked(PathBuf),
    DiskSnapshot {
        mounts: Vec<MountInfo>,
        spaces: Vec<PathDisk>,
    },
}

#[derive(Debug, Clone)]
struct PathDisk {
    dest: PathBuf,
    total_bytes: u64,
    available_bytes: u64,
    device_id: Option<u64>,
    mount_point: Option<PathBuf>,
    drive_label: String,
}

pub struct DescargasApp {
    rt: tokio::runtime::Handle,
    paths: StorePaths,
    config: AppConfig,
    manager: DownloadManager,
    tx: Sender<BgMsg>,
    rx: Receiver<BgMsg>,

    section: AppSection,
    source: SourceKind,
    sessions: SessionHub,
    url_input: String,
    kumo_url_input: String,
    auth_kind: AuthKind,
    kumo_auth_kind: AuthKind,
    kumo_username: String,
    kumo_password: String,
    kumo_token: String,
    drive_client_id: String,
    drive_client_secret: String,
    drive_share_input: String,
    drive_client: Option<DriveClient>,
    drive_crumbs: Vec<(String, String)>,
    drive_link_listing: bool,
    show_drive_help: bool,
    show_kumo_help: bool,
    oauth_busy: bool,
    show_drive_secret: bool,
    show_openlist_secret: bool,
    show_kumo_secret: bool,
    username: String,
    password: String,
    otp: String,
    token: String,
    profile_name: String,
    selected_profile: Option<Uuid>,
    connecting: bool,
    connected: bool,
    user_label: String,
    client: Option<OpenListClient>,
    kumo_client: Option<KumoClient>,
    kumo_info: Option<KumoInfo>,
    kumo_code: String,
    kumo_library_url: String,
    kumo_share_input: String,
    kumo_mode: KumoMode,
    kumo_user_code: String,
    kumo_verify_url: String,
    kumo_device_busy: bool,
    show_share_bar: bool,
    status: String,
    status_error: bool,

    current_path: String,
    history: Vec<String>,
    history_index: usize,
    entries: Vec<RemoteEntry>,
    selected: HashSet<String>,
    filter: String,
    listing: bool,
    provider: String,
    folder_passwords: HashMap<String, String>,
    password_prompt: Option<PasswordPrompt>,
    mounts: Vec<MountInfo>,
    last_mount_refresh: Instant,
    disk_spaces: HashMap<PathBuf, PathDisk>,
    disk_refresh_inflight: bool,
    disk_refresh_needed: bool,
    disk_refresh_frozen: bool,
    selected_queue: Option<Uuid>,
    show_new_queue: bool,
    show_edit_queue: bool,
    show_folder_picker: bool,
    queue_form: QueueForm,
    picker: FolderPicker,
    demo: bool,
    screenshot_path: Option<PathBuf>,
    demo_section: Option<String>,
    frames: u32,
    screenshot_requested: bool,
    default_dir_input: String,
    default_parallel: usize,
    default_policy: ExistingFilePolicy,
    default_auto_extract: bool,
    default_extract_dir_input: String,
    default_delete_archive_after_extract: bool,
    vault_label: String,
    vault_password: String,
}

struct PasswordPrompt {
    path: String,
    password: String,
    retry_list: bool,
}

struct QueueForm {
    name: String,
    dest: String,
    max_parallel: usize,
    policy: ExistingFilePolicy,
    mount_index: usize,
    subfolder: String,
    auto_extract: bool,
    extract_dir: String,
    delete_archive_after_extract: bool,
}

impl Default for QueueForm {
    fn default() -> Self {
        Self {
            name: "Cola principal".into(),
            dest: default_download_dir().display().to_string(),
            max_parallel: 3,
            policy: ExistingFilePolicy::SkipIfComplete,
            mount_index: 0,
            subfolder: "OpenList".into(),
            auto_extract: false,
            extract_dir: String::new(),
            delete_archive_after_extract: false,
        }
    }
}

struct FolderPicker {
    current: PathBuf,
    entries: Vec<PathBuf>,
    new_name: String,
    error: String,
}

impl FolderPicker {
    fn open(start: PathBuf) -> Self {
        let mut picker = Self {
            current: start,
            entries: Vec::new(),
            new_name: String::new(),
            error: String::new(),
        };
        picker.refresh();
        picker
    }

    fn refresh(&mut self) {
        self.entries.clear();
        self.error.clear();
        match std::fs::read_dir(&self.current) {
            Ok(rd) => {
                for entry in rd.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        self.entries.push(path);
                    }
                }
                self.entries.sort();
            }
            Err(e) => self.error = format!("No se pudo leer la carpeta: {e}"),
        }
    }
}

impl DescargasApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        rt: tokio::runtime::Handle,
        demo: bool,
        screenshot_path: Option<PathBuf>,
        demo_section: Option<String>,
    ) -> Self {
        apply_theme(&cc.egui_ctx);
        Self::bootstrap(rt, StorePaths::xdg(), demo, screenshot_path, demo_section)
    }

    fn bootstrap(
        rt: tokio::runtime::Handle,
        paths: StorePaths,
        demo: bool,
        screenshot_path: Option<PathBuf>,
        demo_section: Option<String>,
    ) -> Self {
        let _ = paths.ensure_dirs();
        let config = persist::load_config(&paths);
        let last_source = config.last_source;
        let default_dir_input = config
            .default_download_dir
            .clone()
            .unwrap_or_else(default_download_dir)
            .display()
            .to_string();
        let default_parallel = config.default_parallel.unwrap_or(3).clamp(1, 32);
        let default_policy = config.default_policy.unwrap_or_default();
        let default_auto_extract = config.default_auto_extract;
        let default_extract_dir_input = config
            .default_extract_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let default_delete_archive_after_extract = config.default_delete_archive_after_extract;
        let manager = DownloadManager::new(paths.clone(), !demo, rt.clone());
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            rt,
            paths,
            config,
            manager,
            tx,
            rx,
            section: AppSection::Explore,
            source: last_source,
            sessions: SessionHub::new(last_source),
            url_input: "http://127.0.0.1:5244".into(),
            kumo_url_input: String::new(),
            auth_kind: AuthKind::Guest,
            kumo_auth_kind: AuthKind::Guest,
            kumo_username: String::new(),
            kumo_password: String::new(),
            kumo_token: String::new(),
            drive_client_id: String::new(),
            drive_client_secret: String::new(),
            drive_share_input: String::new(),
            drive_client: None,
            drive_crumbs: vec![("root".into(), "Mi unidad".into())],
            drive_link_listing: false,
            show_drive_help: false,
            show_kumo_help: false,
            oauth_busy: false,
            show_drive_secret: false,
            show_openlist_secret: false,
            show_kumo_secret: false,
            username: String::new(),
            password: String::new(),
            otp: String::new(),
            token: String::new(),
            profile_name: String::new(),
            selected_profile: None,
            connecting: false,
            connected: false,
            user_label: String::new(),
            client: None,
            kumo_client: None,
            kumo_info: None,
            kumo_code: String::new(),
            kumo_library_url: String::new(),
            kumo_share_input: String::new(),
            kumo_mode: KumoMode::Files,
            kumo_user_code: String::new(),
            kumo_verify_url: String::new(),
            kumo_device_busy: false,
            show_share_bar: false,
            status: "Elige una fuente y conéctate desde Configuración.".into(),
            status_error: false,
            current_path: "/".into(),
            history: vec!["/".into()],
            history_index: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            filter: String::new(),
            listing: false,
            provider: String::new(),
            folder_passwords: HashMap::new(),
            password_prompt: None,
            mounts: Vec::new(),
            last_mount_refresh: Instant::now() - Duration::from_secs(8),
            disk_spaces: HashMap::new(),
            disk_refresh_inflight: false,
            disk_refresh_needed: true,
            disk_refresh_frozen: false,
            selected_queue: None,
            show_new_queue: false,
            show_edit_queue: false,
            show_folder_picker: false,
            queue_form: QueueForm::default(),
            picker: FolderPicker::open(default_download_dir()),
            demo,
            screenshot_path,
            demo_section,
            frames: 0,
            screenshot_requested: false,
            default_dir_input,
            default_parallel,
            default_policy,
            default_auto_extract,
            default_extract_dir_input,
            default_delete_archive_after_extract,
            vault_label: String::new(),
            vault_password: String::new(),
        };
        app.queue_form.max_parallel = app.default_parallel;
        app.queue_form.policy = app.default_policy;
        app.queue_form.dest = app.default_dir_input.clone();
        app.manager.set_profiles(app.config.profiles.clone());
        app.restore_profile_for_source();
        app.restore_saved_profiles_for_all_sources();
        app.manager
            .set_active_drive_profile(app.config.last_drive_profile_id);
        app.manager
            .set_active_kumo_profile(app.config.last_kumo_profile_id);
        let queues = app.manager.snapshot();
        app.selected_queue = app
            .config
            .last_queue_id
            .filter(|id| queues.iter().any(|q| q.id == *id))
            .or_else(|| queues.first().map(|q| q.id));
        if app.selected_queue.is_none() && !demo {
            let mut q = DownloadQueue::new("Cola principal", PathBuf::from(&app.default_dir_input));
            q.max_parallel = app.default_parallel;
            q.existing_policy = app.default_policy;
            let id = app.manager.create_queue(q);
            app.selected_queue = Some(id);
        }
        if demo {
            app.load_demo();
        } else {
            app.ensure_all_saved_providers();
            app.ensure_provider_ready();
        }
        app
    }

    fn load_demo(&mut self) {
        self.connected = true;
        self.source = SourceKind::KumoYami;
        self.user_label = "cuenta demo".into();
        self.current_path = "/".into();
        self.provider = "KumoYami · Archivos".into();
        self.kumo_mode = KumoMode::Files;
        self.entries = demo_kumo_entries();
        self.selected.insert("/clase.mp4".into());
        self.selected.insert("/notas.pdf".into());
        self.selected.insert("/Anime".into());
        self.status = "Demostración: explorador limpio, sin credenciales a la vista.".into();
        let dest = default_download_dir();
        let mut q1 = DownloadQueue::new("HDD Archivo", dest.clone());
        q1.max_parallel = 2;
        let mut t1 = openlist_descargas::models::DownloadTask::new(
            "/clase.mp4".into(),
            "clase.mp4".into(),
            84_200_000,
            String::new(),
            String::new(),
        );
        t1.status = TaskStatus::Downloading;
        t1.downloaded = 31_000_000;
        t1.speed_bps = 12.4 * 1024.0 * 1024.0;
        t1.source = SourceKind::KumoYami;
        let mut t2 = openlist_descargas::models::DownloadTask::new(
            "/notas.pdf".into(),
            "notas.pdf".into(),
            1_240_112,
            String::new(),
            String::new(),
        );
        t2.status = TaskStatus::Completed;
        t2.downloaded = 1_240_112;
        q1.tasks = vec![t1, t2];
        let id1 = self.manager.create_queue(q1);
        let mut q2 = DownloadQueue::new("USB Respaldo", dest.join("usb"));
        q2.max_parallel = 1;
        q2.paused = true;
        self.manager.create_queue(q2);
        self.selected_queue = Some(id1);
        self.seed_demo_disk_pressure();
        self.section = match self.demo_section.as_deref() {
            Some("colas") => AppSection::Queues,
            Some("configuracion") | Some("configuración") => AppSection::Settings,
            _ => AppSection::Explore,
        };
        if self.section == AppSection::Settings {
            self.selected.clear();
            self.status = "Demostración: las credenciales viven solo en Configuración.".into();
        }
    }

    fn restore_profile_for_source(&mut self) {
        let wanted = match self.source {
            SourceKind::OpenList => self.config.last_profile_id,
            SourceKind::GoogleDrive => self.config.last_drive_profile_id,
            SourceKind::KumoYami => self.config.last_kumo_profile_id,
        };
        if let Some(id) = wanted {
            if let Some(profile) = self
                .config
                .profiles
                .iter()
                .find(|p| p.id == id && p.source == self.source)
                .cloned()
            {
                self.apply_profile(&profile);
                return;
            }
        }
        if let Some(profile) = self
            .config
            .profiles
            .iter()
            .find(|p| p.source == self.source)
            .cloned()
        {
            self.apply_profile(&profile);
            return;
        }
        self.selected_profile = self.sessions.session(self.source).profile_id;
        if self.selected_profile.is_none() {
            self.profile_name.clear();
        }
    }

    fn restore_saved_profiles_for_all_sources(&mut self) {
        for source in [
            SourceKind::OpenList,
            SourceKind::GoogleDrive,
            SourceKind::KumoYami,
        ] {
            if let Some(profile) = profile_for_source(&self.config, source) {
                self.apply_profile(&profile);
            }
        }
        self.restore_profile_for_source();
    }

    fn apply_profile(&mut self, profile: &ConnectionProfile) {
        self.sessions.session_mut(profile.source).profile_id = Some(profile.id);
        if self.source == profile.source {
            self.selected_profile = Some(profile.id);
            self.profile_name = profile.name.clone();
        }
        match profile.source {
            SourceKind::GoogleDrive => {
                self.drive_client_id = profile.drive_client_id.clone();
                self.drive_client_secret = profile.drive_client_secret.clone();
                self.config.last_drive_profile_id = Some(profile.id);
                self.manager.set_active_drive_profile(Some(profile.id));
            }
            SourceKind::KumoYami => {
                self.kumo_url_input = profile.base_url.clone();
                self.kumo_library_url = profile.kumo_library_url.clone();
                self.kumo_code = profile.kumo_server_code.clone();
                self.config.last_kumo_profile_id = Some(profile.id);
                self.manager.set_active_kumo_profile(Some(profile.id));
                self.sessions.kumo.profile_id = Some(profile.id);
                match &profile.auth {
                    AuthMode::Token { token } => {
                        self.kumo_auth_kind = AuthKind::Token;
                        self.kumo_token = token.clone();
                    }
                    AuthMode::Password {
                        username, password, ..
                    } => {
                        self.kumo_auth_kind = AuthKind::Password;
                        self.kumo_username = username.clone();
                        self.kumo_password = password.clone();
                    }
                    AuthMode::Guest => self.kumo_auth_kind = AuthKind::Guest,
                }
            }
            SourceKind::OpenList => {
                self.url_input = profile.base_url.clone();
                self.config.last_profile_id = Some(profile.id);
                self.sessions.openlist.profile_id = Some(profile.id);
                match &profile.auth {
                    AuthMode::Guest => self.auth_kind = AuthKind::Guest,
                    AuthMode::Password {
                        username,
                        password,
                        otp_code,
                    } => {
                        self.auth_kind = AuthKind::Password;
                        self.username = username.clone();
                        self.password = password.clone();
                        self.otp = otp_code.clone();
                    }
                    AuthMode::Token { token } => {
                        self.auth_kind = AuthKind::Token;
                        self.token = token.clone();
                    }
                }
            }
        }
    }

    fn stash_browse(&mut self) {
        let browse = BrowseState {
            current_path: self.current_path.clone(),
            history: self.history.clone(),
            history_index: self.history_index,
            entries: self.entries.clone(),
            selected: self.selected.clone(),
            filter: self.filter.clone(),
            provider: self.provider.clone(),
            drive_crumbs: self.drive_crumbs.clone(),
            kumo_library: self.kumo_mode == KumoMode::Library,
        };
        self.sessions.session_mut(self.source).browse = browse;
        self.sessions.session_mut(self.source).profile_id = self.selected_profile;
    }

    fn restore_browse(&mut self) {
        let browse = self.sessions.session(self.source).browse.clone();
        self.current_path = browse.current_path;
        self.history = browse.history;
        self.history_index = browse.history_index;
        self.entries = browse.entries;
        self.selected = browse.selected;
        self.filter = browse.filter;
        self.provider = browse.provider;
        self.drive_crumbs = browse.drive_crumbs;
        self.kumo_mode = if browse.kumo_library {
            KumoMode::Library
        } else {
            KumoMode::Files
        };
        self.listing = false;
    }

    fn sync_connection_ui(&mut self) {
        let session = self.sessions.session(self.source);
        self.connected = session.connected;
        self.connecting = session.connecting;
        self.user_label = session.user_label.clone();
        if let Some(id) = session.profile_id {
            self.selected_profile = Some(id);
        }
    }

    fn source_has_client(&self, source: SourceKind) -> bool {
        match source {
            SourceKind::OpenList => self.client.is_some(),
            SourceKind::GoogleDrive => self.drive_client.is_some(),
            SourceKind::KumoYami => self.kumo_client.is_some(),
        }
    }

    fn ensure_provider_ready(&mut self) {
        if self.demo {
            return;
        }
        self.sessions.switch_to(self.source);
        if self.sessions.is_connected(self.source) && self.source_has_client(self.source) {
            self.sync_connection_ui();
            if self.entries.is_empty() {
                self.set_status("Conectando…", false);
                self.refresh_list(false);
            } else {
                self.set_status(format!("Conectado como {}.", self.user_label), false);
            }
            return;
        }
        if self.sessions.session(self.source).connecting {
            self.sync_connection_ui();
            self.set_status("Conectando…", false);
            return;
        }
        if let Some(profile) = profile_for_source(&self.config, self.source) {
            if can_auto_connect(self.source, &profile, &self.paths) {
                self.apply_profile(&profile);
                self.start_auto_connect(self.source);
                return;
            }
        }
        self.sync_connection_ui();
        if !self.connected {
            self.set_status(
                format!(
                    "{}: abre Configuración para conectar.",
                    self.source.label_es()
                ),
                false,
            );
        }
    }

    fn ensure_all_saved_providers(&mut self) {
        if self.demo {
            return;
        }
        for source in [
            SourceKind::OpenList,
            SourceKind::GoogleDrive,
            SourceKind::KumoYami,
        ] {
            if source == self.source {
                continue;
            }
            if self.sessions.is_connected(source) || self.sessions.session(source).connecting {
                continue;
            }
            if let Some(profile) = profile_for_source(&self.config, source) {
                if can_auto_connect(source, &profile, &self.paths) {
                    self.apply_profile(&profile);
                    self.start_auto_connect(source);
                }
            }
        }
    }

    fn start_auto_connect(&mut self, source: SourceKind) {
        if self.sessions.session(source).connecting {
            return;
        }
        self.sessions.mark_connecting(source);
        if self.source == source {
            self.connecting = true;
            self.set_status("Conectando…", false);
        }
        let config = self.config.clone();
        let paths = self.paths.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            match auto_connect_from_saved(
                source,
                &config,
                &paths,
                DriveEndpoints::default(),
                &KumoEndpoints::default(),
            )
            .await
            {
                Ok(ready) => {
                    let _ = tx.send(BgMsg::AutoReady(ready));
                }
                Err(message) => {
                    let _ = tx.send(BgMsg::ConnectError { source, message });
                }
            }
        });
    }

    fn current_auth(&self) -> AuthMode {
        match self.auth_kind {
            AuthKind::Guest => AuthMode::Guest,
            AuthKind::Password => AuthMode::Password {
                username: self.username.clone(),
                password: self.password.clone(),
                otp_code: self.otp.clone(),
            },
            AuthKind::Token => AuthMode::Token {
                token: self.token.clone(),
            },
        }
    }

    fn kumo_auth(&self) -> AuthMode {
        match self.kumo_auth_kind {
            AuthKind::Guest => AuthMode::Guest,
            AuthKind::Password => AuthMode::Password {
                username: self.kumo_username.clone(),
                password: self.kumo_password.clone(),
                otp_code: String::new(),
            },
            AuthKind::Token => AuthMode::Token {
                token: self.kumo_token.clone(),
            },
        }
    }

    fn apply_auto_ready(&mut self, ready: AutoConnectResult) {
        match ready {
            AutoConnectResult::OpenList { profile, ready } => {
                self.apply_profile(&profile);
                self.client = Some(ready.client);
                self.sessions.mark_connected(
                    SourceKind::OpenList,
                    ready.user_label.clone(),
                    Some(profile.id),
                );
                self.sessions.store_listing(
                    SourceKind::OpenList,
                    "/".into(),
                    ready.entries,
                    ready.provider,
                );
                if self.source == SourceKind::OpenList {
                    self.restore_browse();
                    self.sync_connection_ui();
                    if self.section != AppSection::Settings {
                        self.section = AppSection::Explore;
                    }
                    self.set_status(format!("Conectado como {}.", ready.user_label), false);
                }
            }
            AutoConnectResult::Drive { profile, ready } => {
                self.apply_profile(&profile);
                self.drive_client = Some(ready.client);
                self.manager.invalidate_drive_clients();
                self.sessions.mark_connected(
                    SourceKind::GoogleDrive,
                    ready.user_label.clone(),
                    Some(profile.id),
                );
                self.sessions.store_listing(
                    SourceKind::GoogleDrive,
                    "root".into(),
                    ready.entries,
                    "Google Drive".into(),
                );
                if self.source == SourceKind::GoogleDrive {
                    self.restore_browse();
                    self.sync_connection_ui();
                    if self.section != AppSection::Settings {
                        self.section = AppSection::Explore;
                    }
                    self.set_status(
                        format!("Google Drive conectado como {}.", ready.user_label),
                        false,
                    );
                }
            }
            AutoConnectResult::Kumo { profile, ready } => {
                self.apply_profile(&profile);
                self.kumo_url_input = ready.files_url.clone();
                self.kumo_library_url = ready.library_url.clone();
                self.kumo_client = Some(ready.client);
                self.kumo_info = Some(ready.info);
                if !ready.token.is_empty() {
                    self.kumo_token = ready.token.clone();
                    let _ = persist::save_kumo_token(
                        &self.paths,
                        &profile.id.to_string(),
                        &ready.token,
                    );
                }
                self.manager.invalidate_kumo_clients();
                self.sessions.mark_connected(
                    SourceKind::KumoYami,
                    ready.user_label.clone(),
                    Some(profile.id),
                );
                self.sessions.store_listing(
                    SourceKind::KumoYami,
                    "/".into(),
                    ready.entries,
                    "KumoYami · Archivos".into(),
                );
                if self.source == SourceKind::KumoYami {
                    self.restore_browse();
                    self.sync_connection_ui();
                    if self.section != AppSection::Settings {
                        self.section = AppSection::Explore;
                    }
                    self.set_status(
                        format!("KumoYami conectado como {}.", ready.user_label),
                        false,
                    );
                }
            }
        }
    }

    fn save_config(&mut self) {
        self.config.last_source = self.source;
        match self.source {
            SourceKind::OpenList => self.config.last_profile_id = self.selected_profile,
            SourceKind::GoogleDrive => self.config.last_drive_profile_id = self.selected_profile,
            SourceKind::KumoYami => self.config.last_kumo_profile_id = self.selected_profile,
        }
        self.config.last_queue_id = self.selected_queue;
        self.config.default_download_dir = Some(PathBuf::from(&self.default_dir_input));
        self.config.default_parallel = Some(self.default_parallel);
        self.config.default_policy = Some(self.default_policy);
        self.config.default_auto_extract = self.default_auto_extract;
        self.config.default_extract_dir = if self.default_extract_dir_input.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.default_extract_dir_input.trim()))
        };
        self.config.default_delete_archive_after_extract =
            self.default_delete_archive_after_extract;
        let _ = persist::save_config(&self.paths, &self.config);
        self.manager.set_profiles(self.config.profiles.clone());
        self.manager
            .set_active_drive_profile(self.config.last_drive_profile_id);
        self.manager
            .set_active_kumo_profile(self.config.last_kumo_profile_id);
        self.manager.persist_now();
    }

    fn set_status(&mut self, msg: impl Into<String>, error: bool) {
        self.status = msg.into();
        self.status_error = error;
    }

    fn connect(&mut self) {
        if self.demo {
            return;
        }
        match self.source {
            SourceKind::GoogleDrive => self.connect_drive(),
            SourceKind::KumoYami => self.connect_kumo(),
            SourceKind::OpenList => self.connect_openlist(),
        }
    }

    fn connect_openlist(&mut self) {
        let url = self.url_input.clone();
        let auth = self.current_auth();
        self.connecting = true;
        self.sessions.mark_connecting(SourceKind::OpenList);
        self.set_status("Conectando…", false);
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = async {
                let client = OpenListClient::new(&url, auth)?;
                let _ = client.ping().await;
                let user = client.authenticate().await?;
                Ok::<_, openlist_descargas::openlist::OpenListError>((client, user))
            }
            .await;
            match result {
                Ok((client, user)) => {
                    let label = if user.username.is_empty() {
                        "conectado".into()
                    } else {
                        user.username
                    };
                    let _ = tx.send(BgMsg::Connected {
                        user_label: label,
                        client,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::OpenList,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn refresh_list(&mut self, refresh: bool) {
        if self.demo {
            self.load_demo_listing();
            return;
        }
        match self.source {
            SourceKind::GoogleDrive => self.refresh_drive_list(),
            SourceKind::KumoYami => self.refresh_kumo_list(),
            SourceKind::OpenList => self.refresh_openlist(refresh),
        }
    }

    fn refresh_openlist(&mut self, refresh: bool) {
        let Some(client) = self.client.clone() else {
            self.set_status("Conéctate a OpenList desde Configuración.", true);
            return;
        };
        let path = self.current_path.clone();
        let password = password_for(&path, &self.folder_passwords);
        self.listing = true;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            match client.list_all(&path, &password, refresh).await {
                Ok(result) => {
                    let _ = tx.send(BgMsg::Listed {
                        source: SourceKind::OpenList,
                        path,
                        entries: result.entries,
                        provider: result.provider,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ListError {
                        source: SourceKind::OpenList,
                        path,
                        needs_password: e.is_folder_password(),
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn navigate(&mut self, path: String) {
        if path == self.current_path {
            self.refresh_list(false);
            return;
        }
        if self.history_index + 1 < self.history.len() {
            self.history.truncate(self.history_index + 1);
        }
        self.history.push(path.clone());
        self.history_index = self.history.len() - 1;
        if self.source == SourceKind::GoogleDrive {
            self.sync_drive_crumbs(&path);
        }
        self.current_path = path;
        self.selected.clear();
        self.drive_link_listing = false;
        self.refresh_list(false);
    }

    fn sync_drive_crumbs(&mut self, path: &str) {
        if let Some(idx) = self.drive_crumbs.iter().position(|(id, _)| id == path) {
            self.drive_crumbs.truncate(idx + 1);
            return;
        }
        let name = self
            .entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| path.to_string());
        self.drive_crumbs.push((path.to_string(), name));
    }

    fn go_back(&mut self) {
        if self.history_index > 0 {
            self.history_index -= 1;
            self.current_path = self.history[self.history_index].clone();
            self.selected.clear();
            self.refresh_list(false);
        }
    }

    fn go_up(&mut self) {
        if self.source == SourceKind::GoogleDrive {
            if self.drive_crumbs.len() > 1 {
                self.drive_crumbs.pop();
                if let Some((id, _)) = self.drive_crumbs.last() {
                    self.navigate(id.clone());
                }
            }
            return;
        }
        if self.source == SourceKind::KumoYami && self.kumo_mode == KumoMode::Library {
            if self.current_path == "library:" {
                return;
            }
            if self.current_path.starts_with("library:") {
                self.navigate("library:".into());
                return;
            }
            let parent = parent_remote(&self.current_path);
            if parent == "/" {
                self.navigate("library:".into());
            } else {
                self.navigate(parent);
            }
            return;
        }
        let parent = parent_remote(&self.current_path);
        if parent != self.current_path {
            self.navigate(parent);
        }
    }

    fn search_remote(&mut self) {
        if self.filter.trim().is_empty() {
            self.refresh_list(false);
            return;
        }
        match self.source {
            SourceKind::GoogleDrive => {
                let Some(client) = self.drive_client.clone() else {
                    return;
                };
                let keywords = self.filter.clone();
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    match client.search(&keywords).await {
                        Ok(list) => {
                            let _ = tx.send(BgMsg::SearchDone {
                                source: SourceKind::GoogleDrive,
                                entries: list.entries,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::ListError {
                                source: SourceKind::GoogleDrive,
                                path: String::new(),
                                message: e.to_string(),
                                needs_password: false,
                            });
                        }
                    }
                });
            }
            SourceKind::KumoYami => {
                let Some(client) = self.kumo_client.clone() else {
                    return;
                };
                let keywords = self.filter.clone();
                let library = self.kumo_mode == KumoMode::Library;
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    let found = if library {
                        client.search_library(&keywords).await
                    } else {
                        client.search_files(&keywords).await
                    };
                    match found {
                        Ok(entries) => {
                            let _ = tx.send(BgMsg::SearchDone {
                                source: SourceKind::KumoYami,
                                entries,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::ListError {
                                source: SourceKind::KumoYami,
                                path: String::new(),
                                message: e.to_string(),
                                needs_password: e.is_password(),
                            });
                        }
                    }
                });
            }
            SourceKind::OpenList => {
                let Some(client) = self.client.clone() else {
                    return;
                };
                let parent = self.current_path.clone();
                let keywords = self.filter.clone();
                let password = password_for(&parent, &self.folder_passwords);
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    let found = client
                        .search(&parent, &keywords, &password)
                        .await
                        .unwrap_or_default();
                    let _ = tx.send(BgMsg::SearchDone {
                        source: SourceKind::OpenList,
                        entries: found,
                    });
                });
            }
        }
    }

    fn enqueue_selected(&mut self) {
        let Some(queue_id) = self.selected_queue else {
            self.set_status("Crea o selecciona una cola de descargas.", true);
            return;
        };
        let selected: Vec<RemoteEntry> = self
            .visible_entries()
            .into_iter()
            .filter(|e| self.selected.contains(&e.path))
            .cloned()
            .collect();
        if selected.is_empty() {
            self.set_status("Selecciona archivos o carpetas para descargar.", true);
            return;
        }
        if self.demo {
            self.set_status(
                format!(
                    "Demostración: {} elemento(s) listos para la cola.",
                    selected.len()
                ),
                false,
            );
            return;
        }
        let source = self.source;
        let tx = self.tx.clone();
        let profile_id = self
            .sessions
            .session(source)
            .profile_id
            .or(self.selected_profile);
        let base_url = self
            .client
            .as_ref()
            .map(|c| c.base_url().to_string())
            .unwrap_or_else(|| self.url_input.clone());
        let auth = self.current_auth();
        self.set_status("Preparando la cola (incluye carpetas)…", false);
        match source {
            SourceKind::GoogleDrive => {
                let Some(client) = self.drive_client.clone() else {
                    self.set_status("Conéctate a Google Drive desde Configuración.", true);
                    return;
                };
                self.rt.spawn(async move {
                    match expand_drive_selection(&client, &selected).await {
                        Ok(files) => {
                            let _ = tx.send(BgMsg::Queued {
                                queue_id,
                                files,
                                password: String::new(),
                                source,
                                base_url: String::new(),
                                auth: AuthMode::Guest,
                                profile_id,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::QueueError(e.to_string()));
                        }
                    }
                });
            }
            SourceKind::KumoYami => {
                let Some(client) = self.kumo_client.clone() else {
                    self.set_status("Conéctate a KumoYami desde Configuración.", true);
                    return;
                };
                let passwords = self.folder_passwords.clone();
                self.rt.spawn(async move {
                    match expand_kumo_selection(&client, &selected, &passwords).await {
                        Ok(files) => {
                            let _ = tx.send(BgMsg::Queued {
                                queue_id,
                                files,
                                password: String::new(),
                                source,
                                base_url: String::new(),
                                auth: AuthMode::Guest,
                                profile_id,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::QueueError(e.to_string()));
                        }
                    }
                });
            }
            SourceKind::OpenList => {
                let Some(client) = self.client.clone() else {
                    self.set_status("Conéctate a OpenList desde Configuración.", true);
                    return;
                };
                let passwords = self.folder_passwords.clone();
                let current = self.current_path.clone();
                self.rt.spawn(async move {
                    match expand_selection(&client, &current, &selected, &passwords).await {
                        Ok(files) => {
                            let password = password_for(&current, &passwords);
                            let _ = tx.send(BgMsg::Queued {
                                queue_id,
                                files,
                                password,
                                source,
                                base_url,
                                auth,
                                profile_id,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::QueueError(e.to_string()));
                        }
                    }
                });
            }
        }
    }

    fn visible_entries(&self) -> Vec<&RemoteEntry> {
        let filter = self.filter.trim().to_lowercase();
        let mut items: Vec<&RemoteEntry> = self
            .entries
            .iter()
            .filter(|e| filter.is_empty() || e.name.to_lowercase().contains(&filter))
            .collect();
        items.sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });
        items
    }

    fn poll_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BgMsg::Connected { user_label, client } => {
                    self.client = Some(client);
                    self.sessions.mark_connected(
                        SourceKind::OpenList,
                        user_label.clone(),
                        self.sessions
                            .openlist
                            .profile_id
                            .or(self.config.last_profile_id),
                    );
                    if self.source == SourceKind::OpenList {
                        self.connecting = false;
                        self.connected = true;
                        self.user_label = user_label.clone();
                        self.set_status(format!("Conectado como {user_label}."), false);
                        if self.entries.is_empty() {
                            self.current_path = "/".into();
                            self.history = vec!["/".into()];
                            self.history_index = 0;
                        }
                        self.section = AppSection::Explore;
                        self.refresh_list(false);
                    }
                }
                BgMsg::DriveConnected { user_label, client } => {
                    self.oauth_busy = false;
                    self.drive_client = Some(client);
                    self.manager.invalidate_drive_clients();
                    self.sessions.mark_connected(
                        SourceKind::GoogleDrive,
                        user_label.clone(),
                        self.sessions
                            .drive
                            .profile_id
                            .or(self.config.last_drive_profile_id),
                    );
                    if self.source == SourceKind::GoogleDrive {
                        self.connecting = false;
                        self.connected = true;
                        self.user_label = user_label.clone();
                        self.set_status(
                            format!("Google Drive conectado como {user_label}."),
                            false,
                        );
                        if self.entries.is_empty() {
                            self.current_path = "root".into();
                            self.drive_crumbs = vec![("root".into(), "Mi unidad".into())];
                            self.history = vec!["root".into()];
                            self.history_index = 0;
                        }
                        self.section = AppSection::Explore;
                        self.refresh_list(false);
                    }
                }
                BgMsg::KumoConnected {
                    user_label,
                    client,
                    info,
                    token,
                } => {
                    self.kumo_device_busy = false;
                    self.kumo_client = Some(client);
                    self.kumo_info = Some(info);
                    if !token.is_empty() {
                        self.kumo_token = token.clone();
                        let key = profile_key(
                            self.sessions
                                .kumo
                                .profile_id
                                .or(self.selected_profile)
                                .or(self.config.last_kumo_profile_id),
                        );
                        let _ = persist::save_kumo_token(&self.paths, &key, &token);
                    }
                    self.manager.invalidate_kumo_clients();
                    self.sessions.mark_connected(
                        SourceKind::KumoYami,
                        user_label.clone(),
                        self.sessions
                            .kumo
                            .profile_id
                            .or(self.config.last_kumo_profile_id),
                    );
                    if self.source == SourceKind::KumoYami {
                        self.connecting = false;
                        self.connected = true;
                        self.user_label = user_label.clone();
                        self.set_status(format!("KumoYami conectado como {user_label}."), false);
                        if self.entries.is_empty() {
                            self.current_path = if self.kumo_mode == KumoMode::Library {
                                "library:".into()
                            } else {
                                "/".into()
                            };
                            self.history = vec![self.current_path.clone()];
                            self.history_index = 0;
                        }
                        self.section = AppSection::Explore;
                        self.refresh_list(false);
                    }
                }
                BgMsg::AutoReady(ready) => {
                    self.apply_auto_ready(ready);
                }
                BgMsg::DriveTokens(tokens) => {
                    let key = profile_key(
                        self.sessions
                            .drive
                            .profile_id
                            .or(self.config.last_drive_profile_id)
                            .or(self.selected_profile),
                    );
                    let _ = persist::save_drive_token(&self.paths, &key, &tokens);
                    self.manager.invalidate_drive_clients();
                    self.connect_drive();
                }
                BgMsg::CredentialsImported {
                    client_id,
                    client_secret,
                } => {
                    self.drive_client_id = client_id;
                    self.drive_client_secret = client_secret;
                    self.set_status("Credenciales de Google importadas.", false);
                }
                BgMsg::DirectoryResolved {
                    files_url,
                    library_url,
                    name,
                } => {
                    self.kumo_url_input = files_url;
                    self.kumo_library_url = library_url;
                    self.set_status(
                        format!("Servidor {name} resuelto. Ya puedes conectar."),
                        false,
                    );
                }
                BgMsg::DeviceStarted(start) => {
                    self.kumo_user_code = start.user_code.clone();
                    self.kumo_verify_url = if start.verification_uri_complete.is_empty() {
                        start.verification_uri.clone()
                    } else {
                        start.verification_uri_complete.clone()
                    };
                    self.set_status(
                        format!("Aprueba el código {} en el navegador.", start.user_code),
                        false,
                    );
                    if !self.kumo_verify_url.is_empty() {
                        let _ = open_url(&self.kumo_verify_url);
                    }
                    self.poll_device_login(start);
                }
                BgMsg::DeviceApproved(token) => {
                    self.kumo_token = token.clone();
                    self.kumo_auth_kind = AuthKind::Token;
                    let key = profile_key(
                        self.sessions
                            .kumo
                            .profile_id
                            .or(self.selected_profile)
                            .or(self.config.last_kumo_profile_id),
                    );
                    let _ = persist::save_kumo_token(&self.paths, &key, &token);
                    self.kumo_device_busy = false;
                    self.connect_kumo();
                }
                BgMsg::ConnectError { source, message } => {
                    self.oauth_busy = false;
                    self.kumo_device_busy = false;
                    self.sessions.session_mut(source).connecting = false;
                    match source {
                        SourceKind::OpenList => self.client = None,
                        SourceKind::GoogleDrive => self.drive_client = None,
                        SourceKind::KumoYami => self.kumo_client = None,
                    }
                    self.sessions.mark_disconnected(source);
                    if self.source == source {
                        self.connecting = false;
                        self.connected = false;
                        self.user_label.clear();
                        self.set_status(format!("No se pudo conectar: {message}"), true);
                    }
                }
                BgMsg::Listed {
                    source,
                    path,
                    entries,
                    provider,
                } => {
                    self.sessions.store_listing(
                        source,
                        path.clone(),
                        entries.clone(),
                        provider.clone(),
                    );
                    let adopt_drive_link = source == SourceKind::GoogleDrive
                        && self.drive_link_listing
                        && self.source == SourceKind::GoogleDrive;
                    if self.source == source && (path == self.current_path || adopt_drive_link) {
                        if adopt_drive_link {
                            self.drive_link_listing = false;
                        }
                        if path != self.current_path {
                            if source == SourceKind::GoogleDrive {
                                self.sync_drive_crumbs(&path);
                                if let Some(name) = provider.strip_prefix("Google Drive · ") {
                                    if let Some(last) = self.drive_crumbs.last_mut() {
                                        if last.0 == path {
                                            last.1 = name.to_string();
                                        }
                                    }
                                }
                            }
                            self.current_path = path.clone();
                            if self.history.last() != Some(&path) {
                                self.history.push(path.clone());
                                self.history_index = self.history.len() - 1;
                            }
                            self.selected.clear();
                        }
                        self.listing = false;
                        self.entries = entries;
                        self.provider = provider;
                        self.set_status(
                            format!("{} elementos en {}", self.entries.len(), self.current_path),
                            false,
                        );
                    }
                }
                BgMsg::ListError {
                    source,
                    path,
                    message,
                    needs_password,
                } => {
                    if self.source != source {
                        continue;
                    }
                    self.listing = false;
                    self.drive_link_listing = false;
                    if needs_password {
                        self.password_prompt = Some(PasswordPrompt {
                            path,
                            password: String::new(),
                            retry_list: true,
                        });
                        self.set_status("Esta carpeta pide contraseña.", true);
                    } else {
                        self.set_status(format!("Error al listar: {message}"), true);
                    }
                }
                BgMsg::SearchDone { source, entries } => {
                    if self.source == source && !entries.is_empty() {
                        self.entries = entries;
                        self.set_status("Resultados de búsqueda.", false);
                    }
                }
                BgMsg::Queued {
                    queue_id,
                    files,
                    password,
                    source,
                    base_url,
                    auth,
                    profile_id,
                } => {
                    let count = files.len();
                    if source == SourceKind::GoogleDrive {
                        self.manager.set_active_drive_profile(
                            profile_id.or(self.config.last_drive_profile_id),
                        );
                    }
                    if source == SourceKind::KumoYami {
                        self.manager.set_active_kumo_profile(
                            profile_id.or(self.config.last_kumo_profile_id),
                        );
                    }
                    self.manager
                        .enqueue_files(queue_id, files, password, base_url, auth, profile_id);
                    self.selected.clear();
                    self.drive_link_listing = false;
                    self.set_status(format!("Se agregaron {count} archivo(s) a la cola."), false);
                }
                BgMsg::QueueError(err) => {
                    self.drive_link_listing = false;
                    self.set_status(format!("No se pudo preparar la descarga: {err}"), true);
                }
                BgMsg::FolderPicked(path) => {
                    let shown = path.display().to_string();
                    if self.section == AppSection::Settings {
                        self.default_dir_input = shown.clone();
                    }
                    self.queue_form.dest = shown;
                    self.disk_refresh_needed = true;
                }
                BgMsg::DiskSnapshot { mounts, spaces } => {
                    self.disk_refresh_inflight = false;
                    if self.disk_refresh_frozen {
                        continue;
                    }
                    self.mounts = mounts;
                    self.disk_spaces = spaces
                        .into_iter()
                        .map(|space| (space.dest.clone(), space))
                        .collect();
                    self.last_mount_refresh = Instant::now();
                }
            }
        }
    }

    fn save_profile(&mut self) {
        let name = if self.profile_name.trim().is_empty() {
            format!("Perfil {}", self.config.profiles.len() + 1)
        } else {
            self.profile_name.trim().to_string()
        };
        match self.source {
            SourceKind::GoogleDrive => {
                if let Some(id) = self.selected_profile {
                    if let Some(profile) = self
                        .config
                        .profiles
                        .iter_mut()
                        .find(|p| p.id == id && p.source == SourceKind::GoogleDrive)
                    {
                        profile.name = name;
                        profile.source = SourceKind::GoogleDrive;
                        profile.drive_client_id = self.drive_client_id.clone();
                        profile.drive_client_secret = self.drive_client_secret.clone();
                        self.config.last_drive_profile_id = Some(id);
                        self.sessions.drive.profile_id = Some(id);
                        self.save_config();
                        self.set_status("Perfil de Google Drive actualizado.", false);
                        return;
                    }
                }
                let profile = ConnectionProfile::new_drive(
                    name,
                    self.drive_client_id.clone(),
                    self.drive_client_secret.clone(),
                );
                self.selected_profile = Some(profile.id);
                self.profile_name = profile.name.clone();
                self.config.last_drive_profile_id = Some(profile.id);
                self.sessions.drive.profile_id = Some(profile.id);
                self.config.profiles.push(profile);
            }
            SourceKind::KumoYami => {
                let auth = if !self.kumo_token.trim().is_empty()
                    && self.kumo_auth_kind == AuthKind::Token
                {
                    AuthMode::Token {
                        token: self.kumo_token.clone(),
                    }
                } else {
                    self.kumo_auth()
                };
                if let Some(id) = self.selected_profile {
                    if let Some(profile) = self
                        .config
                        .profiles
                        .iter_mut()
                        .find(|p| p.id == id && p.source == SourceKind::KumoYami)
                    {
                        profile.name = name;
                        profile.source = SourceKind::KumoYami;
                        profile.base_url =
                            openlist_descargas::models::normalize_base_url(&self.kumo_url_input);
                        profile.kumo_library_url =
                            openlist_descargas::models::normalize_base_url(&self.kumo_library_url);
                        profile.kumo_server_code = self.kumo_code.clone();
                        profile.auth = auth;
                        self.config.last_kumo_profile_id = Some(id);
                        self.sessions.kumo.profile_id = Some(id);
                        self.save_config();
                        self.set_status("Perfil de KumoYami actualizado.", false);
                        return;
                    }
                }
                let profile = ConnectionProfile::new_kumo(
                    name,
                    &self.kumo_url_input,
                    &self.kumo_library_url,
                    &self.kumo_code,
                    auth,
                );
                self.selected_profile = Some(profile.id);
                self.profile_name = profile.name.clone();
                self.config.last_kumo_profile_id = Some(profile.id);
                self.config.profiles.push(profile);
                self.sessions.kumo.profile_id = self.selected_profile;
            }
            SourceKind::OpenList => {
                let auth = self.current_auth();
                if let Some(id) = self.selected_profile {
                    if let Some(profile) = self
                        .config
                        .profiles
                        .iter_mut()
                        .find(|p| p.id == id && p.source == SourceKind::OpenList)
                    {
                        profile.name = name;
                        profile.source = SourceKind::OpenList;
                        profile.base_url =
                            openlist_descargas::models::normalize_base_url(&self.url_input);
                        profile.auth = auth;
                        self.config.last_profile_id = Some(id);
                        self.sessions.openlist.profile_id = Some(id);
                        self.save_config();
                        self.set_status("Perfil actualizado.", false);
                        return;
                    }
                }
                let profile = ConnectionProfile::new(name, &self.url_input, auth);
                self.selected_profile = Some(profile.id);
                self.profile_name = profile.name.clone();
                self.config.last_profile_id = Some(profile.id);
                self.sessions.openlist.profile_id = Some(profile.id);
                self.config.profiles.push(profile);
            }
        }
        self.save_config();
        self.set_status("Perfil guardado.", false);
    }

    fn switch_source(&mut self, source: SourceKind) {
        if self.source == source {
            return;
        }
        self.stash_browse();
        self.source = source;
        self.sessions.switch_to(source);
        self.show_share_bar = false;
        self.restore_browse();
        self.restore_profile_for_source();
        self.sync_connection_ui();
        self.save_config();
        if self.demo {
            self.connected = true;
            self.user_label = "cuenta demo".into();
            self.load_demo_listing();
            return;
        }
        self.ensure_provider_ready();
    }

    fn open_drive_root(&mut self, id: &str, name: &str) {
        self.drive_crumbs = vec![(id.to_string(), name.to_string())];
        if self.current_path == id {
            self.refresh_list(false);
        } else {
            self.navigate(id.to_string());
        }
    }

    fn drive_root_id(&self) -> &str {
        self.drive_crumbs
            .first()
            .map(|(id, _)| id.as_str())
            .unwrap_or("root")
    }

    fn load_demo_listing(&mut self) {
        self.listing = false;
        match self.source {
            SourceKind::GoogleDrive => {
                self.provider = "Google Drive".into();
                if self.current_path.is_empty() || self.current_path == "/" {
                    self.current_path = "root".into();
                    self.drive_crumbs = vec![("root".into(), "Mi unidad".into())];
                }
                self.entries = demo_drive_entries(&self.current_path);
            }
            SourceKind::KumoYami => {
                self.provider = if self.kumo_mode == KumoMode::Library {
                    "KumoYami · Biblioteca".into()
                } else {
                    "KumoYami · Archivos".into()
                };
                self.entries = demo_kumo_entries();
            }
            SourceKind::OpenList => {
                self.provider = "OpenList".into();
                self.entries = demo_kumo_entries();
            }
        }
    }

    fn connect_drive(&mut self) {
        if self.drive_client_id.trim().is_empty() {
            self.set_status(
                "Indica el Client ID de Google o importa credentials.json.",
                true,
            );
            self.section = AppSection::Settings;
            return;
        }
        if self.selected_profile.is_none() {
            self.save_profile();
        }
        let tokens = persist::load_drive_tokens(&self.paths)
            .get(&profile_key(self.selected_profile))
            .cloned();
        if tokens
            .as_ref()
            .map(|t| t.access_token.is_empty() && t.refresh_token.is_empty())
            .unwrap_or(true)
        {
            self.start_drive_oauth();
            return;
        }
        let tokens = tokens.unwrap_or_default();
        let client_id = self.drive_client_id.clone();
        let client_secret = self.drive_client_secret.clone();
        let key = profile_key(self.selected_profile);
        let paths = self.paths.clone();
        self.connecting = true;
        self.sessions.mark_connecting(SourceKind::GoogleDrive);
        self.set_status("Conectando con Google Drive…", false);
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = async {
                let client = DriveClient::new(
                    client_id,
                    client_secret,
                    tokens,
                    key,
                    DriveEndpoints::default(),
                    Some(paths),
                )?;
                let label = client.about_user().await?;
                Ok::<_, openlist_descargas::gdrive::DriveError>((client, label))
            }
            .await;
            match result {
                Ok((client, label)) => {
                    let _ = tx.send(BgMsg::DriveConnected {
                        user_label: label,
                        client,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::GoogleDrive,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn start_drive_oauth(&mut self) {
        self.oauth_busy = true;
        self.connecting = true;
        self.sessions.mark_connecting(SourceKind::GoogleDrive);
        self.set_status("Abriendo el navegador para autorizar Google Drive…", false);
        let cfg = OAuthClientConfig::google(
            self.drive_client_id.clone(),
            self.drive_client_secret.clone(),
        );
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let http = match reqwest::Client::builder().build() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::GoogleDrive,
                        message: e.to_string(),
                    });
                    return;
                }
            };
            match run_desktop_oauth(&http, &cfg, true).await {
                Ok(tokens) => {
                    let _ = tx.send(BgMsg::DriveTokens(tokens));
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::GoogleDrive,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn refresh_drive_list(&mut self) {
        let Some(client) = self.drive_client.clone() else {
            self.set_status("Inicia sesión en Google Drive desde Configuración.", true);
            return;
        };
        let path = self.current_path.clone();
        self.listing = true;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            match client.list_folder(&path, None).await {
                Ok(list) => {
                    let _ = tx.send(BgMsg::Listed {
                        source: SourceKind::GoogleDrive,
                        path,
                        entries: list.entries,
                        provider: "Google Drive".into(),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ListError {
                        source: SourceKind::GoogleDrive,
                        path,
                        needs_password: false,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn open_drive_link(&mut self) {
        let Some(parsed) = parse_drive_ref(&self.drive_share_input) else {
            self.set_status(
                "Pega un enlace o identificador válido de Google Drive.",
                true,
            );
            return;
        };
        let Some(client) = self.drive_client.clone() else {
            self.set_status("Inicia sesión en Google Drive para abrir el enlace.", true);
            return;
        };
        let queue_id = self.selected_queue;
        let profile_id = self
            .sessions
            .drive
            .profile_id
            .or(self.selected_profile)
            .or(self.config.last_drive_profile_id);
        self.drive_link_listing = true;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            match client
                .resolve_item(&parsed.id, parsed.resource_key.as_deref())
                .await
            {
                Ok(item) if item.is_dir => match client
                    .list_folder(&item.id, Some(item.resource_key.as_str()))
                    .await
                {
                    Ok(list) => {
                        let _ = tx.send(BgMsg::Listed {
                            source: SourceKind::GoogleDrive,
                            path: item.id,
                            entries: list.entries,
                            provider: format!("Google Drive · {}", item.name),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgMsg::ListError {
                            source: SourceKind::GoogleDrive,
                            path: item.id,
                            needs_password: false,
                            message: e.to_string(),
                        });
                    }
                },
                Ok(item) => {
                    if let Some(queue_id) = queue_id {
                        let entry = openlist_descargas::gdrive::resolved_to_entry(item);
                        match expand_drive_selection(&client, &[entry]).await {
                            Ok(files) => {
                                let _ = tx.send(BgMsg::Queued {
                                    queue_id,
                                    files,
                                    password: String::new(),
                                    source: SourceKind::GoogleDrive,
                                    base_url: String::new(),
                                    auth: AuthMode::Guest,
                                    profile_id,
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(BgMsg::QueueError(e.to_string()));
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::GoogleDrive,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn connect_kumo(&mut self) {
        if self.kumo_url_input.trim().is_empty() && !self.kumo_code.trim().is_empty() {
            self.resolve_kumo_code();
            return;
        }
        if self.kumo_url_input.trim().is_empty() {
            self.set_status("Indica la URL o el código del servidor KumoYami.", true);
            self.section = AppSection::Settings;
            return;
        }
        if self.selected_profile.is_none() {
            self.save_profile();
        }
        let stored = persist::load_kumo_tokens(&self.paths)
            .get(&profile_key(self.selected_profile))
            .cloned()
            .unwrap_or_default();
        let token = if !self.kumo_token.trim().is_empty() {
            self.kumo_token.clone()
        } else {
            stored
        };
        let files = self.kumo_url_input.clone();
        let library = if self.kumo_library_url.trim().is_empty() {
            files.clone()
        } else {
            self.kumo_library_url.clone()
        };
        let username = self.kumo_username.clone();
        let password = self.kumo_password.clone();
        let want_password = self.kumo_auth_kind == AuthKind::Password;
        self.connecting = true;
        self.sessions.mark_connecting(SourceKind::KumoYami);
        self.set_status("Conectando con KumoYami…", false);
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = async {
                let client = KumoClient::new(&files, &library, token.clone())?;
                let info = client.info().await?;
                if token.is_empty() && want_password && !username.is_empty() {
                    client.login_password(&username, &password).await?;
                }
                let label = client
                    .me_label()
                    .await
                    .unwrap_or_else(|_| info.name.clone());
                let token = client.token().await;
                Ok::<_, openlist_descargas::kumoyami::KumoError>((client, info, label, token))
            }
            .await;
            match result {
                Ok((client, info, label, token)) => {
                    let _ = tx.send(BgMsg::KumoConnected {
                        user_label: label,
                        client,
                        info,
                        token,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::KumoYami,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn resolve_kumo_code(&mut self) {
        let code = self.kumo_code.clone();
        let tx = self.tx.clone();
        self.set_status("Buscando el servidor por su código…", false);
        self.rt.spawn(async move {
            match lookup_directory(&code, &KumoEndpoints::default()).await {
                Ok(info) => {
                    let _ = tx.send(BgMsg::DirectoryResolved {
                        files_url: info.files_url,
                        library_url: info.library_url,
                        name: info.name,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::KumoYami,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn start_kumo_device_login(&mut self) {
        if self.kumo_url_input.trim().is_empty() {
            self.set_status("Conecta primero el servidor KumoYami.", true);
            return;
        }
        if self.selected_profile.is_none() {
            self.save_profile();
        }
        let files = self.kumo_url_input.clone();
        let library = self.kumo_library_url.clone();
        self.kumo_device_busy = true;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = async {
                let client = KumoClient::new(&files, &library, "")?;
                client.start_device_login().await
            }
            .await;
            match result {
                Ok(start) => {
                    let _ = tx.send(BgMsg::DeviceStarted(start));
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::KumoYami,
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn poll_device_login(&mut self, start: DeviceStart) {
        let files = self.kumo_url_input.clone();
        let library = self.kumo_library_url.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let client = match KumoClient::new(&files, &library, "") {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(BgMsg::ConnectError {
                        source: SourceKind::KumoYami,
                        message: e.to_string(),
                    });
                    return;
                }
            };
            for _ in 0..120 {
                tokio::time::sleep(Duration::from_secs(start.interval.max(1))).await;
                match client.poll_device_login(&start.device_code).await {
                    Ok(DevicePoll::Approved { token }) => {
                        let _ = tx.send(BgMsg::DeviceApproved(token));
                        return;
                    }
                    Ok(DevicePoll::Pending) => {}
                    Ok(DevicePoll::Denied(msg)) => {
                        let _ = tx.send(BgMsg::ConnectError {
                            source: SourceKind::KumoYami,
                            message: msg,
                        });
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(BgMsg::ConnectError {
                            source: SourceKind::KumoYami,
                            message: e.to_string(),
                        });
                        return;
                    }
                }
            }
            let _ = tx.send(BgMsg::ConnectError {
                source: SourceKind::KumoYami,
                message: "Se agotó el tiempo para aprobar el inicio de sesión.".into(),
            });
        });
    }

    fn logout_current(&mut self) {
        match self.source {
            SourceKind::GoogleDrive => {
                let key = profile_key(self.selected_profile);
                let empty = TokenSet::default();
                let _ = persist::save_drive_token(&self.paths, &key, &empty);
                self.drive_client = None;
                self.manager.invalidate_drive_clients();
            }
            SourceKind::KumoYami => {
                if let Some(client) = self.kumo_client.clone() {
                    self.rt.spawn(async move {
                        let _ = client.logout().await;
                    });
                }
                let key = profile_key(self.selected_profile);
                let _ = persist::save_kumo_token(&self.paths, &key, "");
                self.kumo_client = None;
                self.kumo_token.clear();
                self.manager.invalidate_kumo_clients();
            }
            SourceKind::OpenList => {
                self.client = None;
            }
        }
        self.sessions.mark_disconnected(self.source);
        self.connected = false;
        self.connecting = false;
        self.user_label.clear();
        self.entries.clear();
        self.selected.clear();
        self.stash_browse();
        self.set_status("Sesión cerrada.", false);
    }

    fn refresh_kumo_list(&mut self) {
        let Some(client) = self.kumo_client.clone() else {
            self.set_status("Conéctate a KumoYami desde Configuración.", true);
            return;
        };
        let path = self.current_path.clone();
        let password = password_for(&path, &self.folder_passwords);
        let library = self.kumo_mode == KumoMode::Library;
        self.listing = true;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = list_kumo_path(&client, &path, &password, library).await;
            match result {
                Ok((entries, provider)) => {
                    let _ = tx.send(BgMsg::Listed {
                        source: SourceKind::KumoYami,
                        path,
                        entries,
                        provider,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::ListError {
                        source: SourceKind::KumoYami,
                        path,
                        needs_password: e.is_password(),
                        message: e.to_string(),
                    });
                }
            }
        });
    }

    fn open_kumo_link(&mut self) {
        let Some(path) = parse_kumo_link(&self.kumo_share_input) else {
            self.set_status("Pega una ruta o enlace válido de KumoYami.", true);
            return;
        };
        self.navigate(path);
        self.show_share_bar = false;
    }

    fn import_credentials_file(&mut self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if let Some(path) = native_file_dialog() {
                match std::fs::read_to_string(&path) {
                    Ok(text) => match parse_credentials_json(&text) {
                        Ok((client_id, client_secret)) => {
                            let _ = tx.send(BgMsg::CredentialsImported {
                                client_id,
                                client_secret,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMsg::ConnectError {
                                source: SourceKind::GoogleDrive,
                                message: e.to_string(),
                            });
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(BgMsg::ConnectError {
                            source: SourceKind::GoogleDrive,
                            message: format!("No se pudo leer credentials.json: {e}"),
                        });
                    }
                }
            }
        });
    }

    fn pick_native_folder(&mut self) {
        let tx = self.tx.clone();
        let start = PathBuf::from(&self.queue_form.dest);
        std::thread::spawn(move || {
            if let Some(path) = native_folder_dialog(&start) {
                let _ = tx.send(BgMsg::FolderPicked(path));
            }
        });
    }

    fn queue_activity_counts(&self) -> (usize, usize) {
        let queues = self.manager.snapshot();
        let active = queues.iter().map(|queue| queue.active_count()).sum();
        let pending = queues.iter().map(|queue| queue.pending_count()).sum();
        (active, pending)
    }

    fn maybe_refresh_disk(&mut self) {
        if self.disk_refresh_frozen || self.disk_refresh_inflight {
            return;
        }
        let due =
            self.disk_refresh_needed || self.last_mount_refresh.elapsed() >= Duration::from_secs(2);
        if !due {
            return;
        }
        self.disk_refresh_needed = false;
        self.disk_refresh_inflight = true;
        let tx = self.tx.clone();
        let dests: Vec<PathBuf> = self
            .manager
            .snapshot()
            .into_iter()
            .map(|queue| queue.dest_dir)
            .collect();
        std::thread::spawn(move || {
            let mounts = detect_mounts();
            let spaces = dests
                .into_iter()
                .map(|dest| path_disk_for(&dest, &mounts))
                .collect();
            let _ = tx.send(BgMsg::DiskSnapshot { mounts, spaces });
        });
    }

    fn seed_demo_disk_pressure(&mut self) {
        let Some(queue_id) = self.selected_queue else {
            return;
        };
        let Some(queue) = self.manager.queue(queue_id) else {
            return;
        };
        let free = space_for_path(&queue.dest_dir)
            .map(|space| space.2)
            .unwrap_or(40 * 1024 * 1024 * 1024);
        let extra = 18 * 1024 * 1024 * 1024;
        let mut huge = openlist_descargas::models::DownloadTask::new(
            "/respaldo-completo.iso".into(),
            "respaldo-completo.iso".into(),
            free.saturating_add(extra),
            String::new(),
            String::new(),
        );
        huge.status = TaskStatus::Paused;
        huge.source = SourceKind::KumoYami;
        self.manager.update_queue(queue_id, |queue| {
            queue.tasks.push(huge);
        });
        let mounts = detect_mounts();
        let space = path_disk_for(&queue.dest_dir, &mounts);
        self.mounts = mounts;
        self.disk_spaces.insert(queue.dest_dir.clone(), space);
        if let Some(other) = self
            .manager
            .snapshot()
            .into_iter()
            .find(|item| item.id != queue_id)
        {
            let space = path_disk_for(&other.dest_dir, &self.mounts);
            self.disk_spaces.insert(other.dest_dir, space);
        }
    }

    fn volume_for_dest(&self, dest: &Path) -> VolumeRef {
        if let Some(space) = self.disk_spaces.get(dest) {
            return VolumeRef {
                device_id: space.device_id,
                mount_point: space.mount_point.clone(),
                dest: dest.to_path_buf(),
            };
        }
        let mount = mount_for_path(&self.mounts, dest);
        VolumeRef {
            device_id: mount.and_then(|item| item.st_dev),
            mount_point: mount.map(|item| item.mount_point.clone()),
            dest: dest.to_path_buf(),
        }
    }

    fn queue_projection(
        &self,
        queue: &DownloadQueue,
        include_selection: bool,
    ) -> Option<SpaceProjection> {
        let space = self.disk_spaces.get(&queue.dest_dir)?;
        let queues = self.manager.snapshot();
        let target = self.volume_for_dest(&queue.dest_dir);
        let (pending, pending_unknown) = pending_bytes_on_volume(
            &queues,
            |item| self.volume_for_dest(&item.dest_dir),
            &target,
        );
        let selection = if include_selection {
            selection_size(&self.entries, &self.selected)
        } else {
            openlist_descargas::space::SelectionSize::default()
        };
        Some(project_space(
            space.drive_label.clone(),
            space.total_bytes,
            space.available_bytes,
            pending,
            pending_unknown,
            selection,
        ))
    }

    fn explore_projection(&self) -> Option<SpaceProjection> {
        let queue_id = self.selected_queue?;
        let queue = self.manager.queue(queue_id)?;
        self.queue_projection(&queue, true)
    }

    fn any_drive_projects_full(&self) -> bool {
        let queues = self.manager.snapshot();
        let mut seen: Vec<VolumeRef> = Vec::new();
        for queue in &queues {
            let volume = self.volume_for_dest(&queue.dest_dir);
            if seen
                .iter()
                .any(|known| openlist_descargas::space::volumes_match(known, &volume))
            {
                continue;
            }
            seen.push(volume.clone());
            let include_selection = self.section == AppSection::Explore
                && self
                    .selected_queue
                    .and_then(|id| queues.iter().find(|item| item.id == id))
                    .is_some_and(|selected| {
                        openlist_descargas::space::volumes_match(
                            &self.volume_for_dest(&selected.dest_dir),
                            &volume,
                        )
                    });
            if self
                .queue_projection(queue, include_selection)
                .is_some_and(|projection| projection.level == SpaceLevel::Full)
            {
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    fn freeze_disk_for_test(&mut self, dest: PathBuf, total: u64, free: u64, device_id: u64) {
        self.disk_refresh_frozen = true;
        self.disk_refresh_inflight = false;
        self.disk_spaces.insert(
            dest.clone(),
            PathDisk {
                dest: dest.clone(),
                total_bytes: total,
                available_bytes: free,
                device_id: Some(device_id),
                mount_point: Some(dest),
                drive_label: "Disco de prueba".into(),
            },
        );
    }
}

async fn list_kumo_path(
    client: &KumoClient,
    path: &str,
    password: &str,
    library: bool,
) -> Result<(Vec<RemoteEntry>, String), openlist_descargas::kumoyami::KumoError> {
    if path == "library:" || path == "libraries" {
        return Ok((
            client.list_libraries().await?,
            "KumoYami · Biblioteca".into(),
        ));
    }
    if let Some(lib) = path.strip_prefix("library:") {
        match client.browse_library(lib, None).await {
            Ok((items, _)) => Ok((items, format!("KumoYami · {lib}"))),
            Err(err) if err.is_password() => {
                client.unlock_library(lib, password).await?;
                let (items, _) = client.browse_library(lib, None).await?;
                Ok((items, format!("KumoYami · {lib}")))
            }
            Err(_) => {
                let (_title, children) = client.title(lib).await?;
                Ok((children, format!("KumoYami · {lib}")))
            }
        }
    } else if library {
        match client.title(path).await {
            Ok((_title, children)) if !children.is_empty() => {
                Ok((children, format!("KumoYami · {path}")))
            }
            Ok(_) | Err(_) => match client.browse_library(path, None).await {
                Ok((items, _)) => Ok((items, format!("KumoYami · {path}"))),
                Err(err) if err.is_password() => {
                    client.unlock_library(path, password).await?;
                    let (items, _) = client.browse_library(path, None).await?;
                    Ok((items, format!("KumoYami · {path}")))
                }
                Err(e) => Err(e),
            },
        }
    } else {
        match client.list_files(path).await {
            Ok(items) => Ok((items, "KumoYami · Archivos".into())),
            Err(err) if err.is_password() => {
                client.unlock_files(path, password).await?;
                Ok((client.list_files(path).await?, "KumoYami · Archivos".into()))
            }
            Err(e) => Err(e),
        }
    }
}

impl eframe::App for DescargasApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        self.draw_frame(ctx);

        if let Some(path) = self.screenshot_path.clone() {
            if self.frames == 8 && !self.screenshot_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                self.screenshot_requested = true;
            }
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = shot {
                let _ = save_color_image(&path, &image);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.frames > 180 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_config();
    }
}

impl DescargasApp {
    fn draw_frame(&mut self, ctx: &egui::Context) {
        self.poll_messages();
        self.maybe_refresh_disk();
        ctx.request_repaint_after(Duration::from_millis(200));
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.refresh_list(true);
        }

        self.top_bar(ctx);
        self.status_bar(ctx);
        if self.section == AppSection::Explore {
            self.selection_bar(ctx);
        }

        match self.section {
            AppSection::Settings => self.settings_view(ctx),
            AppSection::Queues => self.queues_view(ctx),
            AppSection::Explore => self.explore_view(ctx),
        }
        self.dialogs(ctx);
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top")
            .frame(egui::Frame::none().fill(PANEL).inner_margin(10.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Descargas")
                            .font(FontId::proportional(22.0))
                            .color(ACCENT)
                            .strong(),
                    );
                    ui.add_space(8.0);
                    for source in [
                        SourceKind::OpenList,
                        SourceKind::GoogleDrive,
                        SourceKind::KumoYami,
                    ] {
                        let selected = self.source == source;
                        let btn = egui::Button::new(source.label_es()).fill(if selected {
                            ACCENT_DIM
                        } else {
                            PANEL_ALT
                        });
                        if ui.add(btn).clicked() {
                            self.switch_source(source);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (dot, label) = if self.connecting {
                            (WARN, "Conectando…".into())
                        } else if self.connected {
                            (OK, format!("Conectado · {}", self.user_label))
                        } else {
                            (MUTED, "Sin conexión".into())
                        };
                        ui.label(RichText::new(label).color(MUTED).small());
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                        ui.painter().circle_filled(rect.center(), 5.0, dot);
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let (active, pending) = self.queue_activity_counts();
                    self.section_tab(
                        ui,
                        AppSection::Explore,
                        "Explorar",
                        "section-explorar",
                        false,
                    );
                    let mut queues_label = if active > 0 || pending > 0 {
                        let active_word = if active == 1 { "activa" } else { "activas" };
                        let pending_word = if pending == 1 {
                            "pendiente"
                        } else {
                            "pendientes"
                        };
                        format!("Colas ({active} {active_word} · {pending} {pending_word})")
                    } else {
                        "Colas".into()
                    };
                    let fill_alert = self.any_drive_projects_full();
                    if fill_alert {
                        queues_label.push_str(" !");
                    }
                    self.section_tab(
                        ui,
                        AppSection::Queues,
                        &queues_label,
                        "section-colas",
                        fill_alert,
                    );
                    self.section_tab(
                        ui,
                        AppSection::Settings,
                        "Configuración",
                        "section-config",
                        false,
                    );
                });
            });
    }

    fn section_tab(
        &mut self,
        ui: &mut Ui,
        section: AppSection,
        label: &str,
        hit: &str,
        alert: bool,
    ) {
        let selected = self.section == section;
        let fill = if selected {
            ACCENT_DIM
        } else if alert {
            Color32::from_rgb(92, 42, 42)
        } else {
            PANEL_ALT
        };
        let text = if alert {
            RichText::new(label).strong().color(DANGER)
        } else {
            RichText::new(label).strong()
        };
        let btn = egui::Button::new(text)
            .fill(fill)
            .min_size(Vec2::new(108.0, 28.0));
        let response = ui.add(btn);
        remember_hit(ui, hit, response.rect);
        if response.clicked() {
            self.section = section;
            if section == AppSection::Queues || section == AppSection::Explore {
                self.disk_refresh_needed = true;
            }
        }
    }

    fn explore_view(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(12.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Atrás").clicked() {
                        self.go_back();
                    }
                    if ui.button("Subir").clicked() {
                        self.go_up();
                    }
                    if ui.button("Actualizar").clicked() {
                        self.refresh_list(true);
                    }
                    if self.source == SourceKind::KumoYami {
                        if ui
                            .selectable_label(self.kumo_mode == KumoMode::Files, "Archivos")
                            .clicked()
                        {
                            self.kumo_mode = KumoMode::Files;
                            self.navigate("/".into());
                        }
                        if ui
                            .selectable_label(self.kumo_mode == KumoMode::Library, "Biblioteca")
                            .clicked()
                        {
                            self.kumo_mode = KumoMode::Library;
                            self.navigate("library:".into());
                        }
                    }
                    if matches!(self.source, SourceKind::GoogleDrive | SourceKind::KumoYami) {
                        let abrir = ui.button("Abrir enlace compartido");
                        remember_hit(ui, "drive-open-link", abrir.rect);
                        if abrir.clicked() {
                            self.show_share_bar = !self.show_share_bar;
                        }
                    }
                });
                if self.source == SourceKind::GoogleDrive {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        self.drive_root_switch(ui, "root", "Mi unidad", "drive-root-mine");
                        self.drive_root_switch(
                            ui,
                            "sharedWithMe",
                            "Compartidos conmigo",
                            "drive-root-shared",
                        );
                        self.drive_root_switch(
                            ui,
                            "drives",
                            "Unidades compartidas",
                            "drive-root-drives",
                        );
                    });
                }
                if self.show_share_bar {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let hint = if self.source == SourceKind::GoogleDrive {
                            "Pega un enlace o ID de Drive"
                        } else {
                            "Pega una ruta o enlace de KumoYami"
                        };
                        let field = if self.source == SourceKind::GoogleDrive {
                            &mut self.drive_share_input
                        } else {
                            &mut self.kumo_share_input
                        };
                        let edit = ui.add(
                            TextEdit::singleline(field)
                                .desired_width(ui.available_width().min(420.0).max(160.0))
                                .hint_text(hint),
                        );
                        if ui.button("Abrir").clicked()
                            || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            if self.source == SourceKind::GoogleDrive {
                                self.open_drive_link();
                            } else {
                                self.open_kumo_link();
                            }
                        }
                    });
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    self.breadcrumbs(ui);
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Filtrar");
                    let filter = ui.add(
                        TextEdit::singleline(&mut self.filter)
                            .desired_width(ui.available_width().min(240.0).max(120.0))
                            .hint_text("nombre o búsqueda"),
                    );
                    if filter.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.search_remote();
                    }
                    if ui.button("Buscar").clicked() {
                        self.search_remote();
                    }
                    if ui.button("Seleccionar todo").clicked() {
                        let paths: Vec<String> = self
                            .visible_entries()
                            .into_iter()
                            .map(|e| e.path.clone())
                            .collect();
                        for path in paths {
                            self.selected.insert(path);
                        }
                    }
                });
                if !self.provider.is_empty() {
                    ui.label(RichText::new(&self.provider).small().color(MUTED));
                }
                if !self.connected && !self.demo {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Conéctate desde Configuración para ver tus archivos.")
                            .color(WARN),
                    );
                    if ui.button("Ir a Configuración").clicked() {
                        self.section = AppSection::Settings;
                    }
                }
                if self.listing {
                    ui.label(RichText::new("Cargando contenido…").color(ACCENT));
                }
                ui.add_space(4.0);
                self.file_list(ui);
            });
    }

    fn drive_root_switch(&mut self, ui: &mut Ui, id: &str, label: &str, hit: &str) {
        let selected = self.drive_root_id() == id;
        let response = ui.selectable_label(selected, label);
        remember_hit(ui, hit, response.rect);
        if response.clicked() {
            self.open_drive_root(id, label);
        }
    }

    fn breadcrumbs(&mut self, ui: &mut Ui) {
        if self.source == SourceKind::GoogleDrive {
            let crumbs = self.drive_crumbs.clone();
            for (idx, (id, name)) in crumbs.iter().enumerate() {
                if idx > 0 {
                    ui.label(RichText::new("/").color(MUTED));
                }
                if ui.button(name).clicked() {
                    self.navigate(id.clone());
                }
            }
            return;
        }
        let home = if self.source == SourceKind::KumoYami && self.kumo_mode == KumoMode::Library {
            "library:"
        } else {
            "/"
        };
        if ui.button("Inicio").clicked() {
            self.navigate(home.into());
        }
        if self.current_path.starts_with("library:") {
            let rest = self.current_path.trim_start_matches("library:");
            if !rest.is_empty() {
                ui.label(RichText::new("/").color(MUTED));
                ui.label(rest);
            }
            return;
        }
        let parts: Vec<String> = self
            .current_path
            .split('/')
            .filter(|p| !p.is_empty())
            .map(|s| s.to_string())
            .collect();
        let mut acc = String::new();
        for part in parts {
            ui.label(RichText::new("/").color(MUTED));
            acc.push('/');
            acc.push_str(&part);
            let target = acc.clone();
            if ui.button(&part).clicked() {
                self.navigate(target);
            }
        }
    }

    fn file_list(&mut self, ui: &mut Ui) {
        let entries: Vec<RemoteEntry> = self.visible_entries().into_iter().cloned().collect();
        let compact = ui.available_width() < 640.0;
        ScrollArea::vertical().id_salt("archivos").show(ui, |ui| {
            for entry in entries {
                let selected = self.selected.contains(&entry.path);
                let fill = if selected { ACCENT_DIM } else { PANEL_ALT };
                let row_width = ui.available_width();
                let resp = egui::Frame::none()
                    .fill(fill)
                    .inner_margin(Vec2::new(10.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_min_width((row_width - 20.0).max(120.0));
                        ui.horizontal(|ui| {
                            let mut checked = selected;
                            if ui.checkbox(&mut checked, "").changed() {
                                if checked {
                                    self.selected.insert(entry.path.clone());
                                } else {
                                    self.selected.remove(&entry.path);
                                }
                            }
                            let mark = if entry.is_dir { ">" } else { "-" };
                            let lock = if entry.locked { "  (clave)" } else { "" };
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{mark}  {}{lock}", entry.name))
                                            .strong(),
                                    )
                                    .wrap(),
                                );
                                if compact {
                                    let meta = if entry.is_dir {
                                        entry.type_label_es()
                                    } else {
                                        format!(
                                            "{}  ·  {}",
                                            format_bytes(entry.size),
                                            entry.type_label_es()
                                        )
                                    };
                                    ui.label(RichText::new(meta).small().color(MUTED));
                                }
                            });
                            if !compact {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(entry.type_label_es()).small().color(MUTED),
                                    );
                                    ui.add_space(12.0);
                                    ui.label(
                                        RichText::new(format_datetime(entry.modified))
                                            .small()
                                            .color(MUTED),
                                    );
                                    ui.add_space(12.0);
                                    if entry.is_dir {
                                        ui.label(RichText::new("—").color(MUTED));
                                    } else {
                                        ui.label(format_bytes(entry.size));
                                    }
                                });
                            }
                        });
                    })
                    .response
                    .interact(Sense::click());
                remember_hit(ui, format!("entry-{}", entry.path), resp.rect);
                if resp.clicked() {
                    if self.selected.contains(&entry.path) {
                        self.selected.remove(&entry.path);
                    } else {
                        self.selected.insert(entry.path.clone());
                    }
                }
                if resp.double_clicked() && entry.is_dir {
                    self.navigate(entry.path.clone());
                }
                ui.add_space(4.0);
            }
        });
    }

    fn selection_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("seleccion")
            .frame(egui::Frame::none().fill(PANEL).inner_margin(10.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let count = self.selected.len();
                    let label = if count == 0 {
                        "Nada seleccionado".to_string()
                    } else {
                        format!("{count} seleccionados")
                    };
                    ui.label(RichText::new(label).strong().color(TEXT));
                    let queues = self.manager.snapshot();
                    let current = self
                        .selected_queue
                        .and_then(|id| queues.iter().find(|q| q.id == id).map(|q| q.name.clone()))
                        .unwrap_or_else(|| "Elegir cola".into());
                    let combo = egui::ComboBox::from_id_salt("cola-destino")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for queue in &queues {
                                if ui
                                    .selectable_label(
                                        self.selected_queue == Some(queue.id),
                                        &queue.name,
                                    )
                                    .clicked()
                                {
                                    self.selected_queue = Some(queue.id);
                                    self.disk_refresh_needed = true;
                                }
                            }
                        });
                    remember_hit(ui, "cola-destino", combo.response.rect);
                    let can_enqueue = count > 0 && self.selected_queue.is_some();
                    let download = ui
                        .add_enabled(can_enqueue, egui::Button::new("Descargar").fill(ACCENT_DIM));
                    remember_hit(ui, "descargar", download.rect);
                    if download.clicked() {
                        self.enqueue_selected();
                    }
                    if ui
                        .add_enabled(count > 0, egui::Button::new("Deseleccionar"))
                        .clicked()
                    {
                        self.selected.clear();
                    }
                });
                ui.add_space(6.0);
                if let Some(projection) = self.explore_projection() {
                    self.disk_projection_bar(ui, &projection, "disk-projection");
                } else {
                    ui.label(
                        RichText::new("Calculando espacio de la unidad…")
                            .small()
                            .color(MUTED),
                    );
                }
            });
    }

    fn queues_view(&mut self, ctx: &egui::Context) {
        let wide = ctx.screen_rect().width() >= WIDE;
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(12.0))
            .show(ctx, |ui| {
                remember_hit(ui, "colas-screen", ui.max_rect());
                if wide {
                    ui.columns(2, |columns| {
                        remember_hit(&columns[0], "colas-lista", columns[0].max_rect());
                        ScrollArea::vertical()
                            .id_salt("lista-colas")
                            .show(&mut columns[0], |ui| {
                                self.queues_list_pane(ui);
                            });
                        remember_hit(&columns[1], "colas-detalle", columns[1].max_rect());
                        ScrollArea::vertical().id_salt("detalle-cola").show(
                            &mut columns[1],
                            |ui| {
                                self.queues_detail_pane(ui);
                            },
                        );
                    });
                } else {
                    ScrollArea::vertical()
                        .id_salt("colas-estrecho")
                        .show(ui, |ui| {
                            remember_hit(ui, "colas-lista", ui.max_rect());
                            self.queues_list_pane(ui);
                            ui.separator();
                            remember_hit(ui, "colas-detalle", ui.max_rect());
                            self.queues_detail_pane(ui);
                        });
                }
            });
    }

    fn queues_list_pane(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Colas de descarga").strong().color(TEXT));
            let nueva = ui.button("Nueva cola");
            remember_hit(ui, "nueva-cola", nueva.rect);
            if nueva.clicked() {
                self.queue_form = QueueForm::default();
                self.queue_form.max_parallel = self.default_parallel;
                self.queue_form.policy = self.default_policy;
                self.queue_form.dest = self.default_dir_input.clone();
                self.queue_form.auto_extract = self.default_auto_extract;
                self.queue_form.extract_dir = self.default_extract_dir_input.clone();
                self.queue_form.delete_archive_after_extract =
                    self.default_delete_archive_after_extract;
                self.show_edit_queue = false;
                self.show_new_queue = true;
            }
        });
        ui.add_space(6.0);
        self.volume_summaries(ui);
        ui.add_space(6.0);
        let queues = self.manager.snapshot();
        if queues.is_empty() {
            ui.label(RichText::new("No hay colas todavía.").color(MUTED));
        }
        for queue in &queues {
            self.queue_summary_row(ui, queue);
        }
    }

    fn queues_detail_pane(&mut self, ui: &mut Ui) {
        let queues = self.manager.snapshot();
        let Some(id) = self.selected_queue else {
            ui.label(RichText::new("Elige una cola para ver sus descargas.").color(MUTED));
            return;
        };
        let Some(queue) = queues.iter().find(|queue| queue.id == id).cloned() else {
            ui.label(RichText::new("Elige una cola para ver sus descargas.").color(MUTED));
            return;
        };
        ui.label(
            RichText::new(format!("Detalle · {}", queue.name))
                .strong()
                .color(TEXT),
        );
        ui.add_space(6.0);
        if let Some(projection) = self.queue_projection(&queue, false) {
            self.disk_projection_bar(ui, &projection, "disk-projection-cola");
            ui.add_space(8.0);
        }
        self.queue_card(ui, &queue);
        ui.separator();
        self.task_list(ui, &queue);
    }

    fn volume_summaries(&mut self, ui: &mut Ui) {
        let queues = self.manager.snapshot();
        let mut seen: Vec<VolumeRef> = Vec::new();
        ui.label(RichText::new("Espacio por unidad").small().color(MUTED));
        for queue in &queues {
            let volume = self.volume_for_dest(&queue.dest_dir);
            if seen
                .iter()
                .any(|known| openlist_descargas::space::volumes_match(known, &volume))
            {
                continue;
            }
            seen.push(volume);
            if let Some(projection) = self.queue_projection(queue, false) {
                self.disk_projection_bar(ui, &projection, format!("disk-volume-{}", queue.id));
                ui.add_space(4.0);
            }
        }
    }

    fn queue_summary_row(&mut self, ui: &mut Ui, queue: &DownloadQueue) {
        let selected = self.selected_queue == Some(queue.id);
        let response = egui::Frame::none()
            .fill(if selected { PANEL_ALT } else { PANEL })
            .stroke(Stroke::new(
                1.0_f32,
                if selected {
                    ACCENT
                } else {
                    Color32::from_rgb(48, 58, 70)
                },
            ))
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let title = ui.add(
                    egui::Label::new(RichText::new(&queue.name).strong()).sense(Sense::click()),
                );
                remember_hit(ui, format!("queue-title-{}", queue.id), title.rect);
                ui.label(
                    RichText::new(format!(
                        "{}  ·  {}  ·  {}",
                        if queue.paused { "pausada" } else { "activa" },
                        format_percent(queue.progress_ratio()),
                        format_speed(queue.speed_bps())
                    ))
                    .small()
                    .color(MUTED),
                );
                ui.label(
                    RichText::new(queue.dest_dir.display().to_string())
                        .small()
                        .color(MUTED),
                );
                title.clicked()
            });
        let title_clicked = response.inner;
        let response = response.response.interact(Sense::click());
        remember_hit(ui, format!("queue-card-{}", queue.id), response.rect);
        if title_clicked || response.clicked() {
            self.selected_queue = Some(queue.id);
            self.disk_refresh_needed = true;
            self.save_config();
        }
        ui.add_space(6.0);
    }

    fn disk_projection_bar(
        &self,
        ui: &mut Ui,
        projection: &SpaceProjection,
        hit: impl std::hash::Hash,
    ) {
        let (fill, color) = match projection.level {
            SpaceLevel::Full => (Color32::from_rgb(72, 28, 32), DANGER),
            SpaceLevel::Tight => (Color32::from_rgb(72, 56, 24), WARN),
            SpaceLevel::Ok => (PANEL_ALT, OK),
        };
        let summary = projection_summary_es(projection);
        let frame = egui::Frame::none()
            .fill(fill)
            .inner_margin(Vec2::new(8.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(&summary).small().color(color));
                if projection.total_bytes > 0 {
                    let used = projection
                        .total_bytes
                        .saturating_sub(projection.remaining_bytes());
                    let ratio = (used as f32 / projection.total_bytes as f32).clamp(0.0, 1.0);
                    ui.add(
                        egui::ProgressBar::new(ratio)
                            .desired_width(ui.available_width())
                            .fill(color),
                    );
                }
            });
        remember_hit(ui, hit, frame.response.rect);
        remember_hit(ui, "disk-projection-text", frame.response.rect);
    }

    fn queue_card(&mut self, ui: &mut Ui, queue: &DownloadQueue) {
        let selected = self.selected_queue == Some(queue.id);
        // El fondo de la tarjeta se registra antes que los botones, así el clic
        // en Pausar/Editar/etc. llega al botón y no lo absorbe la tarjeta.
        let card = ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt(("queue-card", queue.id))
                .sense(Sense::click()),
            |ui| {
                let mut select = false;
                egui::Frame::none()
                    .fill(if selected { PANEL_ALT } else { PANEL })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if selected {
                            ACCENT
                        } else {
                            Color32::from_rgb(48, 58, 70)
                        },
                    ))
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let title = ui.add(
                                egui::Label::new(RichText::new(&queue.name).strong())
                                    .sense(Sense::click()),
                            );
                            remember_hit(ui, format!("queue-title-{}", queue.id), title.rect);
                            if title.clicked() {
                                select = true;
                            }
                            let badge = ui.add(
                                egui::Label::new(
                                    RichText::new(if queue.paused { "pausada" } else { "activa" })
                                        .small()
                                        .color(if queue.paused { WARN } else { OK }),
                                )
                                .sense(Sense::click()),
                            );
                            if badge.clicked() {
                                select = true;
                            }
                        });
                        if let Some(space) = self.disk_spaces.get(&queue.dest_dir) {
                            ui.label(
                                RichText::new(format!(
                                    "{}  ·  libre {} de {}",
                                    space.drive_label,
                                    format_bytes(space.available_bytes),
                                    format_bytes(space.total_bytes)
                                ))
                                .small()
                                .color(ACCENT),
                            );
                        } else {
                            ui.label(
                                RichText::new(queue.dest_dir.display().to_string())
                                    .small()
                                    .color(MUTED),
                            );
                        }
                        ui.add(
                            egui::ProgressBar::new(queue.progress_ratio())
                                .text(format!(
                                    "{}  ·  {}",
                                    format_percent(queue.progress_ratio()),
                                    format_speed(queue.speed_bps())
                                ))
                                .desired_width(ui.available_width()),
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Paralelas");
                            let minus = ui.small_button("-");
                            remember_hit(ui, format!("queue-minus-{}", queue.id), minus.rect);
                            if minus.clicked() {
                                self.manager.set_max_parallel(
                                    queue.id,
                                    queue.max_parallel.saturating_sub(1).max(1),
                                );
                            }
                            ui.label(format!("{}", queue.max_parallel));
                            let plus = ui.small_button("+");
                            remember_hit(ui, format!("queue-plus-{}", queue.id), plus.rect);
                            if plus.clicked() {
                                self.manager
                                    .set_max_parallel(queue.id, (queue.max_parallel + 1).min(32));
                            }
                            ui.label(
                                RichText::new(format!(
                                    "activas {}/{}",
                                    queue.active_count(),
                                    queue.max_parallel
                                ))
                                .small()
                                .color(MUTED),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            if queue.paused {
                                let resume = ui.button("Reanudar");
                                remember_hit(ui, format!("queue-toggle-{}", queue.id), resume.rect);
                                if resume.clicked() {
                                    self.manager.resume_queue(queue.id);
                                }
                            } else {
                                let pause = ui.button("Pausar");
                                remember_hit(ui, format!("queue-toggle-{}", queue.id), pause.rect);
                                if pause.clicked() {
                                    self.manager.pause_queue(queue.id);
                                }
                            }
                            let edit = ui.button("Editar");
                            remember_hit(ui, format!("queue-edit-{}", queue.id), edit.rect);
                            if edit.clicked() {
                                self.queue_form.name = queue.name.clone();
                                self.queue_form.dest = queue.dest_dir.display().to_string();
                                self.queue_form.max_parallel = queue.max_parallel;
                                self.queue_form.policy = queue.existing_policy;
                                self.queue_form.auto_extract =
                                    queue.auto_extract.unwrap_or(self.default_auto_extract);
                                self.queue_form.extract_dir = queue
                                    .extract_dir
                                    .as_ref()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| self.default_extract_dir_input.clone());
                                self.queue_form.delete_archive_after_extract = queue
                                    .delete_archive_after_extract
                                    .unwrap_or(self.default_delete_archive_after_extract);
                                self.selected_queue = Some(queue.id);
                                self.show_new_queue = false;
                                self.show_edit_queue = true;
                            }
                            let clear = ui.button("Limpiar");
                            remember_hit(ui, format!("queue-clear-{}", queue.id), clear.rect);
                            if clear.clicked() {
                                self.manager.clear_completed(queue.id);
                            }
                            let retry = ui.button("Reintentar");
                            remember_hit(ui, format!("queue-retry-{}", queue.id), retry.rect);
                            if retry.clicked() {
                                self.manager.retry_failed(queue.id);
                            }
                            let delete = ui.button(RichText::new("Eliminar").color(DANGER));
                            remember_hit(ui, format!("queue-delete-{}", queue.id), delete.rect);
                            if delete.clicked() {
                                self.manager.delete_queue(queue.id);
                                self.selected_queue = self.manager.snapshot().first().map(|q| q.id);
                                self.save_config();
                            }
                        });
                    });
                select
            },
        );
        remember_hit(ui, format!("queue-card-{}", queue.id), card.response.rect);
        if card.inner || card.response.clicked() {
            self.selected_queue = Some(queue.id);
            self.save_config();
        }
        ui.add_space(6.0);
    }

    fn task_list(&mut self, ui: &mut Ui, queue: &DownloadQueue) {
        ui.label(
            RichText::new(format!(
                "{} tareas  ·  {} listas  ·  {} con error",
                queue.tasks.len(),
                queue.completed_count(),
                queue.failed_count()
            ))
            .small()
            .color(MUTED),
        );
        for task in &queue.tasks {
            egui::Frame::none()
                .fill(PANEL_ALT)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(task.file_name()).strong());
                        ui.label(
                            RichText::new(task.status.label_es())
                                .small()
                                .color(status_color(task.status)),
                        );
                    });
                    ui.label(RichText::new(&task.relative_path).small().color(MUTED));
                    let remaining = task.size.saturating_sub(task.downloaded);
                    ui.add(
                        egui::ProgressBar::new(task.progress_ratio())
                            .text(format!(
                                "{} / {}   {}   ETA {}",
                                format_bytes(task.downloaded),
                                format_bytes(task.size),
                                format_speed(task.speed_bps),
                                format_eta(remaining, task.speed_bps)
                            ))
                            .desired_width(ui.available_width()),
                    );
                    if let Some(err) = &task.error {
                        ui.label(RichText::new(err).small().color(DANGER));
                    }
                    let extract_label = task.extract_status.label_es(task.extract_path.as_ref());
                    if !extract_label.is_empty() {
                        ui.label(RichText::new(extract_label).small().color(MUTED));
                    }
                    if let Some(err) = &task.extract_error {
                        if task.extract_status
                            != openlist_descargas::models::ExtractStatus::NeedsPassword
                        {
                            ui.label(RichText::new(err).small().color(DANGER));
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if matches!(
                            task.status,
                            TaskStatus::Downloading | TaskStatus::Pending | TaskStatus::Resolving
                        ) {
                            let pause = ui.small_button("Pausar");
                            remember_hit(ui, format!("task-pause-{}", task.id), pause.rect);
                            if pause.clicked() {
                                self.manager.pause_task(queue.id, task.id);
                            }
                        }
                        if task.status == TaskStatus::Paused {
                            let resume = ui.small_button("Reanudar");
                            remember_hit(ui, format!("task-resume-{}", task.id), resume.rect);
                            if resume.clicked() {
                                self.manager.resume_task(queue.id, task.id);
                            }
                        }
                        if matches!(task.status, TaskStatus::Failed | TaskStatus::Cancelled) {
                            let retry = ui.small_button("Reintentar");
                            remember_hit(ui, format!("task-retry-{}", task.id), retry.rect);
                            if retry.clicked() {
                                self.manager.retry_task(queue.id, task.id);
                            }
                        }
                        if matches!(
                            task.extract_status,
                            openlist_descargas::models::ExtractStatus::NeedsPassword
                                | openlist_descargas::models::ExtractStatus::Failed
                        ) {
                            if ui.small_button("Reintentar descompresión").clicked() {
                                self.manager.retry_extract(queue.id, task.id);
                            }
                        }
                        if !task.status.is_terminal() {
                            let cancel = ui.small_button("Cancelar");
                            remember_hit(ui, format!("task-cancel-{}", task.id), cancel.rect);
                            if cancel.clicked() {
                                self.manager.cancel_task(queue.id, task.id);
                            }
                        }
                    });
                });
            ui.add_space(4.0);
        }
    }

    fn settings_view(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(14.0))
            .show(ctx, |ui| {
                ScrollArea::vertical().id_salt("ajustes").show(ui, |ui| {
                    ui.label(RichText::new("Configuración").size(22.0).strong().color(TEXT));
                    ui.label(
                        RichText::new("Cuentas, perfiles y preferencias. Esta es la única vista con datos de conexión.")
                            .color(MUTED),
                    );
                    ui.add_space(10.0);
                    let wide = ui.available_width() >= 980.0;
                    if wide {
                        let col_w = ((ui.available_width() - 16.0) / 2.0).max(320.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                self.settings_card(ui, "OpenList", |app, ui| app.openlist_settings(ui));
                                self.settings_card(ui, "Google Drive", |app, ui| app.drive_settings(ui));
                            });
                            ui.add_space(12.0);
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                self.settings_card(ui, "KumoYami", |app, ui| app.kumo_settings(ui));
                                self.settings_card(ui, "Preferencias generales", |app, ui| {
                                    app.general_settings(ui)
                                });
                            });
                        });
                    } else {
                        self.settings_card(ui, "OpenList", |app, ui| app.openlist_settings(ui));
                        self.settings_card(ui, "Google Drive", |app, ui| app.drive_settings(ui));
                        self.settings_card(ui, "KumoYami", |app, ui| app.kumo_settings(ui));
                        self.settings_card(ui, "Preferencias generales", |app, ui| {
                            app.general_settings(ui)
                        });
                    }
                });
            });
    }

    fn settings_card<F: FnOnce(&mut Self, &mut Ui)>(&mut self, ui: &mut Ui, title: &str, body: F) {
        let width = ui.available_width();
        egui::Frame::none()
            .fill(PANEL)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(48, 58, 70)))
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_min_width((width - 24.0).max(200.0));
                ui.label(RichText::new(title).strong().size(16.0).color(ACCENT));
                ui.add_space(6.0);
                body(self, ui);
            });
        ui.add_space(10.0);
    }

    fn profile_row(&mut self, ui: &mut Ui, source: SourceKind) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Perfil");
            ui.add(
                TextEdit::singleline(&mut self.profile_name)
                    .desired_width(160.0)
                    .hint_text("nombre"),
            );
            if ui.button("Guardar").clicked() {
                if self.source != source {
                    self.switch_source(source);
                }
                self.save_profile();
            }
            if ui.button("Nuevo").clicked() {
                self.selected_profile = None;
                self.profile_name.clear();
            }
        });
        let profiles: Vec<_> = self
            .config
            .profiles
            .iter()
            .filter(|p| p.source == source)
            .cloned()
            .collect();
        for profile in profiles {
            ui.horizontal_wrapped(|ui| {
                ui.label(&profile.name);
                if ui.small_button("Usar").clicked() {
                    if self.source != profile.source {
                        self.switch_source(profile.source);
                    }
                    self.apply_profile(&profile);
                    self.ensure_provider_ready();
                }
                if ui.small_button("Borrar").clicked() {
                    self.config.profiles.retain(|p| p.id != profile.id);
                    if self.selected_profile == Some(profile.id) {
                        self.selected_profile = None;
                    }
                    self.save_config();
                }
            });
        }
    }

    fn connection_actions(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let label = if self.connecting || self.oauth_busy || self.kumo_device_busy {
                "Conectando…"
            } else if self.connected {
                "Reconectar"
            } else {
                "Conectar"
            };
            if ui
                .add_enabled(!self.connecting, egui::Button::new(label).fill(ACCENT_DIM))
                .clicked()
            {
                self.connect();
            }
            if ui.button("Probar").clicked() {
                self.connect();
            }
            if self.connected && ui.button("Cerrar sesión").clicked() {
                self.logout_current();
            }
            let status = if self.connecting || self.oauth_busy || self.kumo_device_busy {
                "Conectando…".into()
            } else if self.connected {
                format!("Conectado · {}", self.user_label)
            } else {
                "Sin conexión".into()
            };
            ui.label(RichText::new(status).color(if self.connected {
                OK
            } else if self.connecting {
                WARN
            } else {
                MUTED
            }));
        });
    }

    fn openlist_settings(&mut self, ui: &mut Ui) {
        if ui.button("Usar OpenList").clicked() {
            self.switch_source(SourceKind::OpenList);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("URL");
            ui.add(
                TextEdit::singleline(&mut self.url_input)
                    .desired_width(280.0)
                    .hint_text("https://mi-openlist.ejemplo"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.auth_kind, AuthKind::Guest, "Invitado");
            ui.selectable_value(&mut self.auth_kind, AuthKind::Password, "Usuario");
            ui.selectable_value(&mut self.auth_kind, AuthKind::Token, "Token");
        });
        match self.auth_kind {
            AuthKind::Guest => {}
            AuthKind::Password => {
                ui.horizontal_wrapped(|ui| {
                    ui.add(TextEdit::singleline(&mut self.username).hint_text("usuario"));
                    secret_field(
                        ui,
                        &mut self.password,
                        &mut self.show_openlist_secret,
                        "contraseña",
                    );
                    ui.add(
                        TextEdit::singleline(&mut self.otp)
                            .desired_width(70.0)
                            .hint_text("2FA"),
                    );
                });
            }
            AuthKind::Token => {
                secret_field(ui, &mut self.token, &mut self.show_openlist_secret, "token");
            }
        }
        self.profile_row(ui, SourceKind::OpenList);
        if self.source == SourceKind::OpenList {
            self.connection_actions(ui);
        }
    }

    fn drive_settings(&mut self, ui: &mut Ui) {
        if ui.button("Usar Google Drive").clicked() {
            self.switch_source(SourceKind::GoogleDrive);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Client ID");
            ui.add(
                TextEdit::singleline(&mut self.drive_client_id)
                    .desired_width(280.0)
                    .hint_text("xxxx.apps.googleusercontent.com"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Secreto");
            secret_field(
                ui,
                &mut self.drive_client_secret,
                &mut self.show_drive_secret,
                "Client Secret",
            );
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Importar credentials.json").clicked() {
                self.import_credentials_file();
            }
            if ui.button("Ayuda OAuth").clicked() {
                self.show_drive_help = !self.show_drive_help;
            }
            if ui.button("Iniciar sesión").clicked() {
                if self.source != SourceKind::GoogleDrive {
                    self.switch_source(SourceKind::GoogleDrive);
                }
                self.connect_drive();
            }
        });
        if self.show_drive_help {
            ui.label("1. Abre https://console.cloud.google.com e inicia sesión.");
            ui.label("2. Crea un proyecto y habilita Google Drive API.");
            ui.label("3. Configura la pantalla de consentimiento OAuth como Externa.");
            ui.label("4. Crea un ID de cliente OAuth de tipo Aplicación de escritorio.");
            ui.label("5. Copia el Client ID y el secreto, o descarga credentials.json.");
            ui.label("La app pide solo lectura y guarda los tokens con permisos 0600.");
        }
        self.profile_row(ui, SourceKind::GoogleDrive);
        if self.source == SourceKind::GoogleDrive {
            self.connection_actions(ui);
        }
    }

    fn kumo_settings(&mut self, ui: &mut Ui) {
        if ui.button("Usar KumoYami").clicked() {
            self.switch_source(SourceKind::KumoYami);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Código");
            ui.add(
                TextEdit::singleline(&mut self.kumo_code)
                    .desired_width(140.0)
                    .hint_text("BCDF-GHJK"),
            );
            if ui.button("Resolver código").clicked() {
                self.resolve_kumo_code();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Archivos");
            ui.add(
                TextEdit::singleline(&mut self.kumo_url_input)
                    .desired_width(280.0)
                    .hint_text("https://nube.ejemplo.com"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Biblioteca");
            ui.add(
                TextEdit::singleline(&mut self.kumo_library_url)
                    .desired_width(280.0)
                    .hint_text("https://app.ejemplo.com"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.kumo_auth_kind, AuthKind::Guest, "Anónimo");
            ui.selectable_value(&mut self.kumo_auth_kind, AuthKind::Password, "Usuario");
            ui.selectable_value(&mut self.kumo_auth_kind, AuthKind::Token, "Token");
        });
        if self.kumo_auth_kind == AuthKind::Password {
            ui.horizontal_wrapped(|ui| {
                ui.add(TextEdit::singleline(&mut self.kumo_username).hint_text("usuario"));
                secret_field(
                    ui,
                    &mut self.kumo_password,
                    &mut self.show_kumo_secret,
                    "contraseña",
                );
            });
        }
        if self.kumo_auth_kind == AuthKind::Token {
            secret_field(
                ui,
                &mut self.kumo_token,
                &mut self.show_kumo_secret,
                "Bearer token",
            );
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Entrar con Patreon / código").clicked() {
                if self.source != SourceKind::KumoYami {
                    self.switch_source(SourceKind::KumoYami);
                }
                self.start_kumo_device_login();
            }
            if ui.button("Ayuda KumoYami").clicked() {
                self.show_kumo_help = !self.show_kumo_help;
            }
        });
        if !self.kumo_user_code.is_empty() {
            ui.label(
                RichText::new(format!("Código: {}", self.kumo_user_code))
                    .size(22.0)
                    .color(ACCENT)
                    .strong(),
            );
            ui.label("Ábrelo en el navegador, entra con Patreon SSO y aprueba el dispositivo.");
            if !self.kumo_verify_url.is_empty() && ui.button("Abrir página de aprobación").clicked()
            {
                let _ = open_url(&self.kumo_verify_url);
            }
        }
        if let Some(info) = &self.kumo_info {
            ui.label(
                RichText::new(format!(
                    "{} {} · archivos {} · biblioteca {} · dispositivo {} · Patreon {}",
                    info.name,
                    info.version,
                    yes_no(info.files),
                    yes_no(info.library),
                    yes_no(info.device),
                    yes_no(info.patreon)
                ))
                .small()
                .color(MUTED),
            );
        }
        if self.show_kumo_help {
            ui.label("1. Pega la URL del servidor o resuelve su código en el directorio.");
            ui.label("2. Pulsa Entrar con Patreon / código. Se muestra un código y se abre el navegador.");
            ui.label("3. Inicia sesión con Patreon SSO, passkey, 2FA o contraseña y aprueba.");
            ui.label("4. También puedes pegar un token Bearer. El token dura 60 días y se guarda con 0600.");
            ui.label("Las rutas de la API terminan en / y se envía Accept-Language: es.");
        }
        self.profile_row(ui, SourceKind::KumoYami);
        if self.source == SourceKind::KumoYami {
            self.connection_actions(ui);
        }
    }

    fn general_settings(&mut self, ui: &mut Ui) {
        ui.label("Carpeta de descarga predeterminada");
        ui.horizontal_wrapped(|ui| {
            ui.add(TextEdit::singleline(&mut self.default_dir_input).desired_width(320.0));
            if ui.button("Examinar…").clicked() {
                self.queue_form.dest = self.default_dir_input.clone();
                self.pick_native_folder();
            }
            if ui.button("Guardar preferencias").clicked() {
                self.save_config();
                self.set_status("Preferencias guardadas.", false);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Descargas paralelas por cola");
            ui.add(egui::DragValue::new(&mut self.default_parallel).range(1..=32));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Si el archivo ya existe");
            egui::ComboBox::from_id_salt("politica")
                .selected_text(self.default_policy.label_es())
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.default_policy,
                        ExistingFilePolicy::SkipIfComplete,
                        ExistingFilePolicy::SkipIfComplete.label_es(),
                    );
                    ui.selectable_value(
                        &mut self.default_policy,
                        ExistingFilePolicy::Overwrite,
                        ExistingFilePolicy::Overwrite.label_es(),
                    );
                    ui.selectable_value(
                        &mut self.default_policy,
                        ExistingFilePolicy::Rename,
                        ExistingFilePolicy::Rename.label_es(),
                    );
                });
        });
        ui.checkbox(
            &mut self.default_auto_extract,
            "Descomprimir ZIP/RAR al terminar",
        );
        ui.label("Carpeta de descompresión por defecto");
        ui.add(TextEdit::singleline(&mut self.default_extract_dir_input).desired_width(320.0));
        ui.checkbox(
            &mut self.default_delete_archive_after_extract,
            "Borrar el comprimido después de descomprimir",
        );
        ui.label("Bóveda de contraseñas ZIP/RAR");
        let vault = vault::load_vault(&self.paths);
        for entry in &vault.passwords {
            ui.horizontal_wrapped(|ui| {
                let label = if entry.label.is_empty() {
                    "Sin etiqueta"
                } else {
                    entry.label.as_str()
                };
                ui.label(format!("{label}  ·  {}", entry.public().masked));
                if ui.small_button("Eliminar").clicked() {
                    let _ = vault::delete_password(&self.paths, entry.id);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.vault_label)
                    .desired_width(120.0)
                    .hint_text("etiqueta"),
            );
            ui.add(
                TextEdit::singleline(&mut self.vault_password)
                    .desired_width(140.0)
                    .password(true)
                    .hint_text("contraseña"),
            );
            if ui.button("Agregar contraseña").clicked() {
                match vault::add_password(&self.paths, &self.vault_label, &self.vault_password) {
                    Ok(_) => {
                        self.vault_label.clear();
                        self.vault_password.clear();
                        self.set_status("Contraseña guardada en la bóveda.", false);
                    }
                    Err(err) => self.set_status(err.to_string(), true),
                }
            }
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .exact_height(28.0)
            .frame(egui::Frame::none().fill(PANEL).inner_margin(6.0))
            .show(ctx, |ui| {
                let color = if self.status_error { DANGER } else { MUTED };
                ui.label(RichText::new(&self.status).color(color).small());
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(prompt) = self.password_prompt.as_mut() {
            let mut open = true;
            let mut submit = false;
            let mut cancel = false;
            egui::Window::new("Contraseña de carpeta")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(format!("La ruta {} está protegida.", prompt.path));
                    ui.add(
                        TextEdit::singleline(&mut prompt.password)
                            .password(true)
                            .hint_text("contraseña"),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Abrir").clicked() {
                            submit = true;
                        }
                        if ui.button("Cancelar").clicked() {
                            cancel = true;
                        }
                    });
                });
            if submit {
                if let Some(prompt) = self.password_prompt.take() {
                    self.folder_passwords
                        .insert(prompt.path.clone(), prompt.password);
                    if prompt.retry_list {
                        if prompt.path != self.current_path {
                            self.navigate(prompt.path);
                        } else {
                            self.refresh_list(false);
                        }
                    }
                }
            } else if cancel || !open {
                self.password_prompt = None;
            }
        }

        if self.show_new_queue || self.show_edit_queue {
            let editing = self.show_edit_queue;
            let mut open = true;
            let mut save = false;
            let mut cancel = false;
            egui::Window::new(if editing {
                "Editar cola"
            } else {
                "Nueva cola de descarga"
            })
            .collapsible(false)
            .anchor(egui::Align2::RIGHT_CENTER, [-16.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Nombre");
                ui.text_edit_singleline(&mut self.queue_form.name);
                ui.label("Unidad / punto de montaje");
                if !self.mounts.is_empty() {
                    let labels: Vec<String> = self
                        .mounts
                        .iter()
                        .map(|m| {
                            format!(
                                "{}  ·  libre {}",
                                m.display_name(),
                                format_bytes(m.available_bytes)
                            )
                        })
                        .collect();
                    let selected = labels
                        .get(self.queue_form.mount_index)
                        .cloned()
                        .unwrap_or_else(|| "Elegir unidad".into());
                    egui::ComboBox::from_id_salt("mounts")
                        .width(360.0)
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for (i, label) in labels.iter().enumerate() {
                                ui.selectable_value(&mut self.queue_form.mount_index, i, label);
                            }
                        });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Subcarpeta");
                        ui.text_edit_singleline(&mut self.queue_form.subfolder);
                        if ui.button("Usar unidad").clicked() {
                            if let Some(mount) = self.mounts.get(self.queue_form.mount_index) {
                                let sub = sanitize_relative(&self.queue_form.subfolder);
                                let dest = if sub.is_empty() {
                                    mount.mount_point.clone()
                                } else {
                                    mount.mount_point.join(sub)
                                };
                                self.queue_form.dest = dest.display().to_string();
                            }
                        }
                    });
                }
                ui.label("Carpeta de destino");
                ui.horizontal_wrapped(|ui| {
                    ui.add(TextEdit::singleline(&mut self.queue_form.dest).desired_width(280.0));
                    if ui.button("Examinar…").clicked() {
                        self.pick_native_folder();
                    }
                    if ui.button("Explorar").clicked() {
                        let start = PathBuf::from(&self.queue_form.dest);
                        self.picker = FolderPicker::open(if start.exists() {
                            start
                        } else {
                            PathBuf::from("/")
                        });
                        self.show_folder_picker = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Descargas paralelas");
                    ui.add(egui::DragValue::new(&mut self.queue_form.max_parallel).range(1..=32));
                });
                ui.checkbox(
                    &mut self.queue_form.auto_extract,
                    "Descomprimir ZIP/RAR al terminar",
                );
                ui.label("Carpeta de descompresión");
                ui.add(TextEdit::singleline(&mut self.queue_form.extract_dir).desired_width(280.0));
                ui.checkbox(
                    &mut self.queue_form.delete_archive_after_extract,
                    "Borrar el comprimido después de descomprimir",
                );
                ui.horizontal_wrapped(|ui| {
                    let guardar = ui.button("Guardar");
                    remember_hit(ui, "queue-save", guardar.rect);
                    if guardar.clicked() {
                        save = true;
                    }
                    let cancelar = ui.button("Cancelar");
                    remember_hit(ui, "queue-cancel", cancelar.rect);
                    if cancelar.clicked() {
                        cancel = true;
                    }
                });
            });
            if save {
                let dest = PathBuf::from(self.queue_form.dest.trim());
                if editing {
                    if let Some(id) = self.selected_queue {
                        let name = self.queue_form.name.clone();
                        let parallel = self.queue_form.max_parallel;
                        let policy = self.queue_form.policy;
                        self.manager.rename_queue(id, name);
                        let auto_extract = self.queue_form.auto_extract;
                        let extract_dir = self.queue_form.extract_dir.clone();
                        let delete_after = self.queue_form.delete_archive_after_extract;
                        self.manager.update_queue(id, |q| {
                            q.dest_dir = dest;
                            q.max_parallel = parallel;
                            q.existing_policy = policy;
                            q.auto_extract = Some(auto_extract);
                            q.extract_dir = if extract_dir.trim().is_empty() {
                                None
                            } else {
                                Some(PathBuf::from(extract_dir.trim()))
                            };
                            q.delete_archive_after_extract = Some(delete_after);
                        });
                    }
                } else {
                    let mut queue = DownloadQueue::new(self.queue_form.name.clone(), dest);
                    queue.max_parallel = self.queue_form.max_parallel;
                    queue.existing_policy = self.queue_form.policy;
                    queue.auto_extract = Some(self.queue_form.auto_extract);
                    queue.extract_dir = if self.queue_form.extract_dir.trim().is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(self.queue_form.extract_dir.trim()))
                    };
                    queue.delete_archive_after_extract =
                        Some(self.queue_form.delete_archive_after_extract);
                    let id = self.manager.create_queue(queue);
                    self.selected_queue = Some(id);
                }
                self.show_new_queue = false;
                self.show_edit_queue = false;
                self.disk_refresh_needed = true;
            } else if cancel || !open {
                self.show_new_queue = false;
                self.show_edit_queue = false;
            }
        }

        if self.show_folder_picker {
            let mut open = true;
            let mut choose = false;
            egui::Window::new("Elegir carpeta")
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(self.picker.current.display().to_string());
                    if ui.button("Subir").clicked() {
                        if let Some(parent) = self.picker.current.parent() {
                            self.picker.current = parent.to_path_buf();
                            self.picker.refresh();
                        }
                    }
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        let entries = self.picker.entries.clone();
                        for path in entries {
                            let name = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("carpeta");
                            if ui.button(name).clicked() {
                                self.picker.current = path;
                                self.picker.refresh();
                            }
                        }
                    });
                    if ui.button("Usar esta carpeta").clicked() {
                        choose = true;
                    }
                });
            if choose {
                self.queue_form.dest = self.picker.current.display().to_string();
                self.show_folder_picker = false;
            } else if !open {
                self.show_folder_picker = false;
            }
        }
    }
}

fn path_disk_for(dest: &Path, mounts: &[MountInfo]) -> PathDisk {
    let space = space_for_path(dest).unwrap_or((0, 0, 0));
    let mount = mount_for_path(mounts, dest);
    let drive_label = mount
        .map(short_drive_name)
        .unwrap_or_else(|| "unidad local".into());
    PathDisk {
        dest: dest.to_path_buf(),
        total_bytes: space.0,
        available_bytes: space.2,
        device_id: mount
            .and_then(|item| item.st_dev)
            .or_else(|| device_id_for_path(dest)),
        mount_point: mount.map(|item| item.mount_point.clone()),
        drive_label,
    }
}

fn short_drive_name(mount: &MountInfo) -> String {
    let name = if !mount.label.is_empty() {
        mount.label.clone()
    } else if !mount.model.is_empty() {
        mount.model.clone()
    } else if !mount.device.is_empty() {
        mount.device.clone()
    } else {
        "unidad".into()
    };
    if mount.total_bytes > 0 {
        format!("{name} {}", format_bytes(mount.total_bytes))
    } else {
        name
    }
}

fn remember_hit(ui: &Ui, key: impl std::hash::Hash, rect: egui::Rect) {
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::new(key), rect));
}

fn secret_field(ui: &mut Ui, value: &mut String, show: &mut bool, hint: &str) {
    ui.add(
        TextEdit::singleline(value)
            .password(!*show)
            .desired_width(220.0)
            .hint_text(hint),
    );
    if ui
        .small_button(if *show { "Ocultar" } else { "Mostrar" })
        .clicked()
    {
        *show = !*show;
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "sí"
    } else {
        "no"
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = PANEL;
    style.visuals.panel_fill = BG;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.widgets.inactive.bg_fill = PANEL_ALT;
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 54, 66);
    style.visuals.selection.bg_fill = ACCENT_DIM;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    ctx.set_style(style);
}

fn status_color(status: TaskStatus) -> Color32 {
    match status {
        TaskStatus::Completed | TaskStatus::Skipped => OK,
        TaskStatus::Failed | TaskStatus::Cancelled => DANGER,
        TaskStatus::Paused => WARN,
        TaskStatus::Downloading | TaskStatus::Resolving => ACCENT,
        TaskStatus::Pending => MUTED,
    }
}

fn default_download_dir() -> PathBuf {
    if let Some(dirs) = directories::UserDirs::new() {
        if let Some(d) = dirs.download_dir() {
            return d.join("OpenList");
        }
        return dirs.home_dir().join("Descargas").join("OpenList");
    }
    PathBuf::from("./descargas-openlist")
}

fn demo_entry(name: &str, is_dir: bool, size: u64) -> RemoteEntry {
    demo_entry_at(name, &format!("/{name}"), is_dir, size)
}

fn demo_entry_at(name: &str, path: &str, is_dir: bool, size: u64) -> RemoteEntry {
    RemoteEntry {
        name: name.into(),
        path: path.into(),
        size,
        is_dir,
        modified: chrono::Utc::now().into(),
        created: None,
        sign: String::new(),
        obj_type: 0,
        resource_key: String::new(),
        mime_type: if is_dir {
            "application/vnd.google-apps.folder".into()
        } else {
            String::new()
        },
        export_ext: String::new(),
        locked: false,
    }
}

fn demo_kumo_entries() -> Vec<RemoteEntry> {
    vec![
        demo_entry("Anime", true, 0),
        demo_entry("Contabilidad", true, 0),
        demo_entry("DTE Octubre 2026", true, 0),
        demo_entry("Google Fotos", true, 0),
        demo_entry("TESIS 2019", true, 0),
        demo_entry("Ejercicio Cargado.docx", false, 82_200),
        demo_entry("clase.mp4", false, 84_200_000),
        demo_entry("notas.pdf", false, 1_240_112),
    ]
}

fn demo_drive_entries(path: &str) -> Vec<RemoteEntry> {
    match path {
        "sharedWithMe" => vec![
            demo_entry_at("Carpeta compartida", "shared-root", true, 0),
            demo_entry_at("Anidada", "nested", true, 0),
            demo_entry_at("guia.txt", "f-guia", false, 15),
        ],
        "drives" => vec![
            demo_entry_at("Unidad del equipo", "drive:demo-equipo", true, 0),
            demo_entry_at("Unidad de diseño", "drive:demo-diseno", true, 0),
        ],
        "drive:demo-equipo" => vec![
            demo_entry_at("Planos", "drive-planos", true, 0),
            demo_entry_at("equipo.txt", "drive-file", false, 18),
        ],
        "drive:demo-diseno" => vec![demo_entry_at("brief.txt", "drive-brief", false, 12)],
        "shared-root" => vec![
            demo_entry_at("Anidada", "nested", true, 0),
            demo_entry_at("guia.txt", "f-guia", false, 15),
            demo_entry_at("extra.txt", "f-extra", false, 10),
        ],
        "nested" | "drive-planos" => vec![demo_entry_at("nota.txt", "f-nota", false, 12)],
        _ => vec![
            demo_entry_at("Documentos", "demo-docs", true, 0),
            demo_entry_at("mio.txt", "root-file", false, 9),
        ],
    }
}

fn native_file_dialog() -> Option<PathBuf> {
    if command_exists("zenity") {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Importar credentials.json",
                "--file-filter=JSON | *.json",
            ])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(PathBuf::from(text));
                }
            }
            return None;
        }
    }
    None
}

fn native_folder_dialog(start: &Path) -> Option<PathBuf> {
    let start = if start.exists() {
        start.to_path_buf()
    } else {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
    };
    let start_s = start.to_string_lossy().to_string();
    if command_exists("zenity") {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Elegir carpeta de destino",
                &format!("--filename={start_s}/"),
            ])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(PathBuf::from(text));
                }
            }
            return None;
        }
    }
    if command_exists("kdialog") {
        if let Ok(out) = std::process::Command::new("kdialog")
            .args([
                "--getexistingdirectory",
                &start_s,
                "--title",
                "Elegir carpeta de destino",
            ])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(PathBuf::from(text));
                }
            }
            return None;
        }
    }
    None
}

fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

fn open_url(url: &str) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn save_color_image(path: &Path, image: &egui::ColorImage) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for px in &image.pixels {
        rgba.extend_from_slice(&px.to_array());
    }
    image::save_buffer(
        path,
        &rgba,
        image.size[0] as u32,
        image.size[1] as u32,
        image::ColorType::Rgba8,
    )?;
    Ok(())
}

#[cfg(test)]
mod queue_ui_tests {
    use super::*;
    use openlist_descargas::models::{DownloadTask, TaskStatus};
    use openlist_descargas::persist::StorePaths;
    use std::sync::OnceLock;

    fn runtime() -> tokio::runtime::Handle {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("runtime")
        })
        .handle()
        .clone()
    }

    struct Harness {
        app: DescargasApp,
        ctx: egui::Context,
        width: f32,
        height: f32,
        _dir: tempfile::TempDir,
        queue_id: Uuid,
        other_id: Uuid,
        task_id: Uuid,
        failed_id: Uuid,
    }

    impl Harness {
        fn new(width: f32) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths = StorePaths::from_root(dir.path());
            paths.ensure_dirs().unwrap();
            let dest = dir.path().join("hdd");
            std::fs::create_dir_all(&dest).unwrap();
            let mut app = DescargasApp::bootstrap(runtime(), paths, false, None, None);
            app.section = AppSection::Queues;
            app.selected.clear();
            for queue in app.manager.snapshot() {
                app.manager.delete_queue(queue.id);
            }

            let mut queue = DownloadQueue::new("HDD Archivo", dest.clone());
            queue.max_parallel = 2;
            queue.paused = true;
            let mut running = DownloadTask::new(
                "/clase.mp4".into(),
                "clase.mp4".into(),
                100,
                String::new(),
                String::new(),
            );
            running.status = TaskStatus::Downloading;
            running.downloaded = 40;
            let mut done = DownloadTask::new(
                "/notas.pdf".into(),
                "notas.pdf".into(),
                20,
                String::new(),
                String::new(),
            );
            done.status = TaskStatus::Completed;
            done.downloaded = 20;
            let mut failed = DownloadTask::new(
                "/roto.bin".into(),
                "roto.bin".into(),
                10,
                String::new(),
                String::new(),
            );
            failed.status = TaskStatus::Failed;
            failed.error = Some("red".into());
            let task_id = running.id;
            let failed_id = failed.id;
            queue.tasks = vec![running, done, failed];
            let queue_id = app.manager.create_queue(queue);

            let mut other = DownloadQueue::new("USB Respaldo", dest.join("usb"));
            other.max_parallel = 1;
            other.paused = true;
            let other_id = app.manager.create_queue(other);
            app.selected_queue = Some(queue_id);
            app.freeze_disk_for_test(
                dest.clone(),
                80 * 1024 * 1024 * 1024,
                40 * 1024 * 1024 * 1024,
                3,
            );
            app.freeze_disk_for_test(
                dest.join("usb"),
                32 * 1024 * 1024 * 1024,
                20 * 1024 * 1024 * 1024,
                4,
            );

            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut harness = Self {
                app,
                ctx,
                width,
                height: 1200.0,
                _dir: dir,
                queue_id,
                other_id,
                task_id,
                failed_id,
            };
            harness.frame(Vec::new());
            harness.frame(Vec::new());
            harness
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(self.width, self.height),
                )),
                events,
                focused: true,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = ctx.run(input, |ctx| self.app.draw_frame(ctx));
        }

        fn hit(&self, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Rect {
            let id = egui::Id::new(&key);
            self.ctx
                .data(|data| data.get_temp::<egui::Rect>(id))
                .unwrap_or_else(|| panic!("no apareció el control {key:?}"))
        }

        fn click_key(&mut self, key: impl std::hash::Hash + std::fmt::Debug) {
            self.frame(Vec::new());
            let pos = self.hit(&key).center();
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }]);
            self.frame(Vec::new());
        }

        fn queue(&self, id: Uuid) -> DownloadQueue {
            self.app.manager.queue(id).expect("cola")
        }
    }

    fn exercise_queue_crud(width: f32) {
        let mut ui = Harness::new(width);
        let qid = ui.queue_id;

        ui.click_key(format!("queue-title-{}", ui.other_id));
        assert_eq!(ui.app.selected_queue, Some(ui.other_id));
        ui.click_key(format!("queue-title-{}", qid));
        assert_eq!(ui.app.selected_queue, Some(qid));

        ui.click_key(format!("queue-plus-{qid}"));
        assert_eq!(ui.queue(qid).max_parallel, 3);
        ui.click_key(format!("queue-minus-{qid}"));
        assert_eq!(ui.queue(qid).max_parallel, 2);

        assert!(ui.queue(qid).paused);
        ui.click_key(format!("queue-toggle-{qid}"));
        assert!(!ui.queue(qid).paused, "Reanudar debía activar la cola");
        ui.click_key(format!("queue-toggle-{qid}"));
        assert!(ui.queue(qid).paused, "Pausar debía pausar la cola");

        ui.click_key(format!("queue-edit-{qid}"));
        assert!(ui.app.show_edit_queue);
        assert_eq!(ui.app.queue_form.name, "HDD Archivo");
        assert_eq!(ui.app.queue_form.max_parallel, 2);
        assert!(
            ui.app.queue_form.dest.contains("hdd"),
            "Editar debía precargar la carpeta de destino, quedó {}",
            ui.app.queue_form.dest
        );
        if width >= WIDE {
            ui.click_key("nueva-cola");
            assert!(
                ui.app.show_new_queue,
                "Nueva cola debía abrir el formulario"
            );
            assert!(
                !ui.app.show_edit_queue,
                "Nueva cola debía cerrar el formulario de edición"
            );
            assert_eq!(ui.app.queue_form.name, "Cola principal");
            ui.click_key("queue-cancel");
            assert!(!ui.app.show_new_queue);
            ui.click_key(format!("queue-edit-{qid}"));
            assert!(ui.app.show_edit_queue);
            assert_eq!(ui.app.queue_form.name, "HDD Archivo");
        }
        ui.app.queue_form.name = "HDD Editada".into();
        ui.app.queue_form.max_parallel = 6;
        ui.click_key("queue-save");
        assert!(!ui.app.show_edit_queue);
        let edited = ui.queue(qid);
        assert_eq!(edited.name, "HDD Editada");
        assert_eq!(edited.max_parallel, 6);

        ui.click_key(format!("queue-clear-{qid}"));
        assert!(ui
            .queue(qid)
            .tasks
            .iter()
            .all(|task| task.status != TaskStatus::Completed));

        ui.click_key(format!("queue-retry-{qid}"));
        let retried = ui
            .queue(qid)
            .tasks
            .into_iter()
            .find(|task| task.id == ui.failed_id)
            .expect("tarea fallida");
        assert_eq!(retried.status, TaskStatus::Pending);
        assert!(retried.error.is_none());

        ui.click_key("nueva-cola");
        assert!(ui.app.show_new_queue);
        ui.app.queue_form.name = "Cola nueva".into();
        ui.app.queue_form.max_parallel = 3;
        let dest = ui.app.queue_form.dest.clone();
        ui.click_key("queue-save");
        assert!(!ui.app.show_new_queue);
        let created = ui
            .app
            .manager
            .snapshot()
            .into_iter()
            .find(|queue| queue.name == "Cola nueva")
            .expect("Nueva cola debía crear la cola");
        assert_eq!(created.max_parallel, 3);
        assert_eq!(created.dest_dir.display().to_string(), dest);
        assert_eq!(ui.app.selected_queue, Some(created.id));

        ui.click_key(format!("queue-title-{}", qid));
        ui.click_key(format!("task-pause-{}", ui.task_id));
        assert_eq!(
            ui.queue(qid)
                .tasks
                .iter()
                .find(|task| task.id == ui.task_id)
                .unwrap()
                .status,
            TaskStatus::Paused
        );
        ui.click_key(format!("task-resume-{}", ui.task_id));
        let resumed = ui
            .queue(qid)
            .tasks
            .iter()
            .find(|task| task.id == ui.task_id)
            .unwrap()
            .status;
        assert!(
            matches!(
                resumed,
                TaskStatus::Pending | TaskStatus::Resolving | TaskStatus::Downloading
            ),
            "Reanudar debía sacar la tarea de pausa, quedó {resumed:?}"
        );
        ui.app.manager.pause_queue(qid);
        ui.click_key(format!("task-cancel-{}", ui.task_id));
        assert_eq!(
            ui.queue(qid)
                .tasks
                .iter()
                .find(|task| task.id == ui.task_id)
                .unwrap()
                .status,
            TaskStatus::Cancelled
        );
        ui.click_key(format!("task-retry-{}", ui.task_id));
        let retried_task = ui
            .queue(qid)
            .tasks
            .iter()
            .find(|task| task.id == ui.task_id)
            .unwrap()
            .status;
        assert!(
            matches!(
                retried_task,
                TaskStatus::Pending
                    | TaskStatus::Resolving
                    | TaskStatus::Downloading
                    | TaskStatus::Failed
            ),
            "Reintentar debía reactivar la tarea, quedó {retried_task:?}"
        );
        assert_ne!(retried_task, TaskStatus::Cancelled);

        let before = ui.app.manager.snapshot().len();
        ui.click_key(format!("queue-delete-{qid}"));
        assert!(ui.app.manager.queue(qid).is_none());
        assert_eq!(ui.app.manager.snapshot().len(), before - 1);
        assert_ne!(ui.app.selected_queue, Some(qid));
        assert!(ui.app.selected_queue.is_some());

        let stored = openlist_descargas::persist::load_queues(&ui.app.paths);
        assert!(stored.queues.iter().all(|queue| queue.id != qid));
        assert!(stored.queues.iter().any(|queue| queue.name == "HDD Editada"
            || queue.name == "USB Respaldo"
            || queue.name == "Cola nueva"));
    }

    #[test]
    fn clics_de_cola_funcionan_en_escritorio_ancho() {
        exercise_queue_crud(1280.0);
    }

    #[test]
    fn clics_de_cola_funcionan_en_ventana_estrecha() {
        exercise_queue_crud(900.0);
    }
}

#[cfg(test)]
mod drive_ui_tests {
    use super::*;
    use axum::extract::{Path, Query};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Json, Router};
    use openlist_descargas::gdrive::{DriveClient, DriveEndpoints};
    use openlist_descargas::gdrive_oauth::TokenSet;
    use openlist_descargas::persist::StorePaths;
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::sync::OnceLock;

    fn runtime() -> tokio::runtime::Handle {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("runtime")
        })
        .handle()
        .clone()
    }

    #[derive(Clone)]
    struct DriveFile {
        id: &'static str,
        name: &'static str,
        mime: &'static str,
        parents: &'static [&'static str],
        shared: bool,
        shortcut: Option<&'static str>,
    }

    fn files() -> Vec<DriveFile> {
        vec![
            DriveFile {
                id: "root-file",
                name: "mio.txt",
                mime: "text/plain",
                parents: &["root"],
                shared: false,
                shortcut: None,
            },
            DriveFile {
                id: "shared-root",
                name: "Carpeta compartida",
                mime: "application/vnd.google-apps.folder",
                parents: &[],
                shared: true,
                shortcut: None,
            },
            DriveFile {
                id: "nested",
                name: "Anidada",
                mime: "application/vnd.google-apps.folder",
                parents: &["shared-root"],
                shared: false,
                shortcut: None,
            },
            DriveFile {
                id: "f-guia",
                name: "guia.txt",
                mime: "text/plain",
                parents: &["shared-root"],
                shared: true,
                shortcut: None,
            },
            DriveFile {
                id: "sc-shared",
                name: "Acceso compartido",
                mime: "application/vnd.google-apps.shortcut",
                parents: &[],
                shared: true,
                shortcut: Some("nested"),
            },
            DriveFile {
                id: "drive-file",
                name: "equipo.txt",
                mime: "text/plain",
                parents: &["drive-equipo"],
                shared: false,
                shortcut: None,
            },
            DriveFile {
                id: "drive-planos",
                name: "Planos",
                mime: "application/vnd.google-apps.folder",
                parents: &["drive-equipo"],
                shared: false,
                shortcut: None,
            },
            DriveFile {
                id: "sc-drive",
                name: "Acceso a Planos",
                mime: "application/vnd.google-apps.shortcut",
                parents: &["drive-equipo"],
                shared: false,
                shortcut: Some("drive-planos"),
            },
            DriveFile {
                id: "f-plano",
                name: "plano.txt",
                mime: "text/plain",
                parents: &["drive-planos"],
                shared: false,
                shortcut: None,
            },
        ]
    }

    fn file_json(file: &DriveFile) -> Value {
        let mut value = json!({
            "id": file.id,
            "name": file.name,
            "mimeType": file.mime,
        });
        if let Some(target) = file.shortcut {
            value["shortcutDetails"] = json!({
                "targetId": target,
                "targetMimeType": "application/vnd.google-apps.folder",
            });
        }
        value
    }

    #[derive(Deserialize)]
    struct ListQuery {
        q: Option<String>,
        #[serde(rename = "supportsAllDrives")]
        supports_all_drives: Option<String>,
        #[serde(rename = "includeItemsFromAllDrives")]
        include_items: Option<String>,
        corpora: Option<String>,
        #[serde(rename = "driveId")]
        drive_id: Option<String>,
    }

    async fn list_files(Query(query): Query<ListQuery>, headers: HeaderMap) -> impl IntoResponse {
        if headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some("Bearer drive-access")
        {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        if query.supports_all_drives.as_deref() != Some("true")
            || query.include_items.as_deref() != Some("true")
        {
            return (StatusCode::BAD_REQUEST, "faltan flags de Drive").into_response();
        }
        let q = query.q.unwrap_or_default();
        let matched: Vec<Value> = files()
            .into_iter()
            .filter(|file| {
                if q.contains("sharedWithMe = true") {
                    file.shared
                } else if q.contains("'root' in parents") {
                    file.parents.contains(&"root")
                } else if let Some(drive_id) = query.drive_id.as_deref() {
                    query.corpora.as_deref() == Some("drive") && file.parents.contains(&drive_id)
                } else if let Some(parent) = q.split('\'').nth(1) {
                    file.parents.contains(&parent)
                } else {
                    false
                }
            })
            .map(|file| file_json(&file))
            .collect();
        Json(json!({ "files": matched })).into_response()
    }

    async fn get_file(Path(id): Path<String>, headers: HeaderMap) -> impl IntoResponse {
        if headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some("Bearer drive-access")
        {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        match files().into_iter().find(|file| file.id == id) {
            Some(file) => Json(file_json(&file)).into_response(),
            None => (StatusCode::NOT_FOUND, "missing").into_response(),
        }
    }

    async fn list_drives(headers: HeaderMap) -> impl IntoResponse {
        if headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some("Bearer drive-access")
        {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        Json(json!({
            "drives": [
                {"id": "drive-equipo", "name": "Unidad del equipo"}
            ]
        }))
        .into_response()
    }

    async fn spawn_mock() -> String {
        let app = Router::new()
            .route("/drive/v3/files", get(list_files))
            .route("/drive/v3/files/:id", get(get_file))
            .route("/drive/v3/drives", get(list_drives));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}/drive/v3")
    }

    struct Harness {
        app: DescargasApp,
        ctx: egui::Context,
        width: f32,
        height: f32,
        time: f64,
        _dir: tempfile::TempDir,
    }

    impl Harness {
        fn new(width: f32) -> Self {
            let api_base = runtime().block_on(spawn_mock());
            let dir = tempfile::tempdir().unwrap();
            let paths = StorePaths::from_root(dir.path());
            paths.ensure_dirs().unwrap();
            let mut app = DescargasApp::bootstrap(runtime(), paths, false, None, None);
            app.section = AppSection::Explore;
            app.source = SourceKind::GoogleDrive;
            app.connected = true;
            app.user_label = "cuenta drive".into();
            app.current_path = "root".into();
            app.history = vec!["root".into()];
            app.history_index = 0;
            app.drive_crumbs = vec![("root".into(), "Mi unidad".into())];
            app.drive_client = Some(
                DriveClient::new(
                    "cliente.apps.googleusercontent.com",
                    "secreto",
                    TokenSet {
                        access_token: "drive-access".into(),
                        refresh_token: "drive-refresh".into(),
                        expires_at: 9_999_999_999,
                        token_type: "Bearer".into(),
                    },
                    "perfil-drive",
                    DriveEndpoints {
                        api_base,
                        token_url: "http://127.0.0.1:9/token".into(),
                        auth_url: "http://127.0.0.1:9/auth".into(),
                    },
                    None,
                )
                .unwrap(),
            );
            app.refresh_list(false);
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut harness = Self {
                app,
                ctx,
                width,
                height: 800.0,
                time: 0.0,
                _dir: dir,
            };
            harness.wait_for("Mi unidad", |app| {
                app.entries.iter().any(|entry| entry.name == "mio.txt")
            });
            harness
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(self.width, self.height),
                )),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = ctx.run(input, |ctx| self.app.draw_frame(ctx));
        }

        fn hit(&self, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Rect {
            let id = egui::Id::new(&key);
            self.ctx
                .data(|data| data.get_temp::<egui::Rect>(id))
                .unwrap_or_else(|| panic!("no apareció el control {key:?}"))
        }

        fn click_key(&mut self, key: impl std::hash::Hash + std::fmt::Debug) {
            // egui marca triple clic si hubo otro clic en los últimos 0.6 s,
            // y entonces double_clicked() queda en falso.
            self.time += 0.7;
            self.frame(Vec::new());
            let pos = self.hit(&key).center();
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }]);
            self.frame(Vec::new());
        }

        fn double_click_key(&mut self, key: impl std::hash::Hash + std::fmt::Debug) {
            self.time += 0.7;
            self.frame(Vec::new());
            let pos = self.hit(&key).center();
            for _ in 0..2 {
                self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    },
                ]);
                self.frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                }]);
            }
            self.frame(Vec::new());
        }

        fn wait_for(&mut self, label: &str, pred: impl Fn(&DescargasApp) -> bool) {
            for _ in 0..80 {
                self.frame(Vec::new());
                if pred(&self.app) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let names: Vec<_> = self
                .app
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            panic!(
                "no cargó {label}: path={} status={} entries={names:?}",
                self.app.current_path, self.app.status
            );
        }

        fn assert_visible(&self, key: &str) {
            let rect = self.hit(key);
            assert!(
                rect.width() > 8.0 && rect.height() > 8.0,
                "{key} quedó recortado"
            );
            assert!(
                rect.left() >= 0.0 && rect.right() <= self.width + 1.0,
                "{key} se sale del ancho: {rect:?}"
            );
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= self.height + 1.0,
                "{key} se sale del alto: {rect:?}"
            );
        }
    }

    fn exercise_drive_roots(width: f32) {
        let mut ui = Harness::new(width);
        ui.assert_visible("drive-root-mine");
        ui.assert_visible("drive-root-shared");
        ui.assert_visible("drive-root-drives");
        ui.assert_visible("drive-open-link");
        assert!(ui.app.drive_client_secret.is_empty());
        assert!(ui.app.section == AppSection::Explore);

        ui.click_key("drive-root-shared");
        ui.wait_for("Compartidos conmigo", |app| {
            app.current_path == "sharedWithMe"
                && app
                    .entries
                    .iter()
                    .any(|entry| entry.name == "Carpeta compartida")
                && app.entries.iter().any(|entry| entry.path == "nested")
        });
        assert_eq!(ui.app.drive_root_id(), "sharedWithMe");

        ui.double_click_key("entry-shared-root");
        ui.wait_for("carpeta compartida", |app| {
            app.current_path == "shared-root"
                && app.entries.iter().any(|entry| entry.name == "guia.txt")
                && app.entries.iter().any(|entry| entry.path == "nested")
        });

        ui.click_key("drive-root-drives");
        ui.wait_for("Unidades compartidas", |app| {
            app.current_path == "drives"
                && app
                    .entries
                    .iter()
                    .any(|entry| entry.path == "drive:drive-equipo")
        });

        ui.double_click_key("entry-drive:drive-equipo");
        ui.wait_for("unidad compartida", |app| {
            app.current_path == "drive:drive-equipo"
                && app.entries.iter().any(|entry| entry.name == "equipo.txt")
                && app
                    .entries
                    .iter()
                    .any(|entry| entry.is_dir && entry.path == "drive-planos")
        });

        ui.double_click_key("entry-drive-planos");
        ui.wait_for("atajo de unidad compartida", |app| {
            app.current_path == "drive-planos"
                && app.entries.iter().any(|entry| entry.name == "plano.txt")
        });

        ui.click_key("drive-root-mine");
        ui.wait_for("Mi unidad", |app| {
            app.current_path == "root" && app.entries.iter().any(|entry| entry.name == "mio.txt")
        });

        ui.click_key("drive-open-link");
        assert!(
            ui.app.show_share_bar,
            "Abrir enlace compartido debía mostrar el campo"
        );
        ui.frame(Vec::new());
        ui.assert_visible("drive-root-mine");
        ui.assert_visible("drive-root-shared");
        ui.assert_visible("drive-root-drives");
    }

    #[test]
    fn raices_demo_de_drive_cubren_compartidos_y_unidades() {
        let shared = demo_drive_entries("sharedWithMe");
        assert!(shared
            .iter()
            .any(|entry| entry.name == "Carpeta compartida"));
        let drives = demo_drive_entries("drives");
        assert!(drives.iter().any(|entry| entry.path == "drive:demo-equipo"));
        let team = demo_drive_entries("drive:demo-equipo");
        assert!(team.iter().any(|entry| entry.name == "equipo.txt"));
        assert!(demo_drive_entries("root")
            .iter()
            .any(|entry| entry.name == "mio.txt"));
    }

    #[test]
    fn clics_de_drive_funcionan_en_escritorio_ancho() {
        exercise_drive_roots(1280.0);
    }

    #[test]
    fn clics_de_drive_funcionan_en_ventana_estrecha() {
        exercise_drive_roots(900.0);
    }
}

#[cfg(test)]
mod layout_space_ui_tests {
    use super::*;
    use openlist_descargas::models::{DownloadTask, TaskStatus};
    use openlist_descargas::persist::StorePaths;
    use openlist_descargas::space::SpaceLevel;
    use std::sync::OnceLock;

    fn runtime() -> tokio::runtime::Handle {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("runtime")
        })
        .handle()
        .clone()
    }

    struct Harness {
        app: DescargasApp,
        ctx: egui::Context,
        width: f32,
        height: f32,
        time: f64,
        _dir: tempfile::TempDir,
        queue_id: Uuid,
        dest: PathBuf,
    }

    impl Harness {
        fn new(width: f32) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths = StorePaths::from_root(dir.path());
            paths.ensure_dirs().unwrap();
            let dest = dir.path().join("hdd");
            std::fs::create_dir_all(&dest).unwrap();
            let mut app = DescargasApp::bootstrap(runtime(), paths, false, None, None);
            app.section = AppSection::Explore;
            app.connected = true;
            app.user_label = "cuenta".into();
            app.source = SourceKind::KumoYami;
            app.entries = demo_kumo_entries();
            app.selected.clear();
            for queue in app.manager.snapshot() {
                app.manager.delete_queue(queue.id);
            }
            let mut queue = DownloadQueue::new("HDD Archivo", dest.clone());
            queue.paused = true;
            let mut pending = DownloadTask::new(
                "/pendiente.bin".into(),
                "pendiente.bin".into(),
                2 * 1024 * 1024 * 1024,
                String::new(),
                String::new(),
            );
            pending.status = TaskStatus::Paused;
            queue.tasks = vec![pending];
            let queue_id = app.manager.create_queue(queue);
            app.selected_queue = Some(queue_id);
            let total = 20 * 1024 * 1024 * 1024;
            let free = 6 * 1024 * 1024 * 1024;
            app.freeze_disk_for_test(dest.clone(), total, free, 7);

            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut harness = Self {
                app,
                ctx,
                width,
                height: 1200.0,
                time: 0.0,
                _dir: dir,
                queue_id,
                dest,
            };
            harness.frame(Vec::new());
            harness.frame(Vec::new());
            harness
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(self.width, self.height),
                )),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = ctx.run(input, |ctx| self.app.draw_frame(ctx));
        }

        fn hit(&self, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Rect {
            let id = egui::Id::new(&key);
            self.ctx
                .data(|data| data.get_temp::<egui::Rect>(id))
                .unwrap_or_else(|| panic!("no apareció el control {key:?}"))
        }

        fn missing(&self, key: impl std::hash::Hash) -> bool {
            let id = egui::Id::new(&key);
            self.ctx
                .data(|data| data.get_temp::<egui::Rect>(id))
                .is_none()
        }

        fn click_key(&mut self, key: impl std::hash::Hash + std::fmt::Debug) {
            self.time += 0.7;
            self.frame(Vec::new());
            let pos = self.hit(&key).center();
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }]);
            self.frame(Vec::new());
        }

        fn assert_visible(&self, key: &str) {
            let rect = self.hit(key);
            assert!(
                rect.width() > 8.0 && rect.height() > 8.0,
                "{key} quedó recortado"
            );
            assert!(
                rect.left() >= -1.0 && rect.right() <= self.width + 1.0,
                "{key} se sale del ancho: {rect:?}"
            );
            assert!(
                rect.top() >= -1.0 && rect.bottom() <= self.height + 1.0,
                "{key} se sale del alto: {rect:?}"
            );
        }
    }

    fn exercise_layout_and_space(width: f32) {
        let mut ui = Harness::new(width);
        ui.assert_visible("section-colas");
        ui.assert_visible("disk-projection");
        ui.assert_visible("descargar");
        ui.assert_visible("cola-destino");
        assert!(
            ui.missing(format!("queue-plus-{}", ui.queue_id)),
            "Explorar no debe mostrar los controles de Colas"
        );

        ui.click_key("entry-/clase.mp4");
        assert!(ui.app.selected.contains("/clase.mp4"));
        ui.frame(Vec::new());
        let projection = ui.app.explore_projection().expect("proyección");
        assert_eq!(projection.pending_bytes, 2 * 1024 * 1024 * 1024);
        assert!(projection.selection.known_bytes > 0);
        assert_ne!(projection.level, SpaceLevel::Full);

        ui.click_key("entry-/Anime");
        ui.app.entries.iter_mut().for_each(|entry| {
            if entry.path == "/clase.mp4" {
                entry.size = 8 * 1024 * 1024 * 1024;
            }
        });
        ui.frame(Vec::new());
        let full = ui.app.explore_projection().expect("proyección llena");
        assert_eq!(full.level, SpaceLevel::Full);
        assert!(full.deficit_bytes() > 0);
        assert!(full.selection.unknown_folders >= 1);
        let text = openlist_descargas::space::projection_summary_es(&full);
        assert!(text.contains("Topará la unidad: faltan"), "{text}");
        assert!(text.contains("+ carpetas"), "{text}");
        ui.assert_visible("disk-projection");
        ui.assert_visible("descargar");

        ui.click_key("section-colas");
        assert!(ui.app.section == AppSection::Queues);
        ui.frame(Vec::new());
        ui.assert_visible("colas-screen");
        ui.assert_visible("colas-lista");
        ui.assert_visible("colas-detalle");
        ui.assert_visible("nueva-cola");
        ui.assert_visible(&format!("queue-plus-{}", ui.queue_id));
        ui.assert_visible(&format!("queue-toggle-{}", ui.queue_id));
        ui.assert_visible(&format!("queue-edit-{}", ui.queue_id));
        ui.assert_visible(&format!("queue-clear-{}", ui.queue_id));
        ui.assert_visible(&format!("queue-retry-{}", ui.queue_id));
        ui.assert_visible(&format!("queue-delete-{}", ui.queue_id));
        ui.assert_visible("disk-projection-cola");
        if width >= WIDE {
            let list = ui.hit("colas-lista");
            let detail = ui.hit("colas-detalle");
            assert!(
                detail.left() >= list.right() - 8.0,
                "en ancho, el detalle debe quedar a la derecha de la lista"
            );
        }

        ui.click_key(format!("queue-plus-{}", ui.queue_id));
        assert_eq!(ui.app.manager.queue(ui.queue_id).unwrap().max_parallel, 4);
        ui.click_key(format!("queue-minus-{}", ui.queue_id));
        assert_eq!(ui.app.manager.queue(ui.queue_id).unwrap().max_parallel, 3);

        ui.click_key("section-explorar");
        assert!(ui.app.section == AppSection::Explore);
        ui.app.source = SourceKind::GoogleDrive;
        ui.app.drive_crumbs = vec![("root".into(), "Mi unidad".into())];
        ui.app.current_path = "root".into();
        ui.app.entries = demo_drive_entries("root");
        ui.frame(Vec::new());
        ui.assert_visible("drive-root-mine");
        ui.assert_visible("drive-root-shared");
        ui.assert_visible("drive-root-drives");
        ui.click_key("drive-root-shared");
        assert_eq!(ui.app.drive_root_id(), "sharedWithMe");
        ui.click_key("drive-root-drives");
        assert_eq!(ui.app.drive_root_id(), "drives");
        ui.click_key("drive-root-mine");
        assert_eq!(ui.app.drive_root_id(), "root");
        let _ = &ui.dest;
    }

    #[test]
    fn pantalla_colas_y_espacio_en_escritorio_ancho() {
        exercise_layout_and_space(1280.0);
    }

    #[test]
    fn pantalla_colas_y_espacio_en_ventana_estrecha() {
        exercise_layout_and_space(900.0);
    }
}
