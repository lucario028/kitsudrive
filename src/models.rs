use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

/// Origen de archivos que puede explorar y descargar la aplicación.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    #[default]
    OpenList,
    GoogleDrive,
    KumoYami,
}

impl SourceKind {
    pub fn label_es(self) -> &'static str {
        match self {
            Self::OpenList => "OpenList",
            Self::GoogleDrive => "Google Drive",
            Self::KumoYami => "KumoYami",
        }
    }
}

/// Modo de autenticación contra una instancia OpenList.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthMode {
    /// Acceso de invitado: sin encabezado Authorization.
    Guest,
    /// Usuario y contraseña; el cliente obtiene un JWT con `/api/auth/login`.
    Password {
        username: String,
        password: String,
        #[serde(default)]
        otp_code: String,
    },
    /// Token JWT o token permanente de administrador, enviado tal cual.
    Token { token: String },
}

impl Default for AuthMode {
    fn default() -> Self {
        Self::Guest
    }
}

impl AuthMode {
    pub fn label_es(&self) -> &'static str {
        match self {
            Self::Guest => "Invitado",
            Self::Password { .. } => "Usuario y contraseña",
            Self::Token { .. } => "Token",
        }
    }
}

/// Perfil de conexión guardado.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: Uuid,
    pub name: String,
    pub base_url: String,
    pub auth: AuthMode,
    #[serde(default)]
    pub source: SourceKind,
    #[serde(default)]
    pub drive_client_id: String,
    #[serde(default)]
    pub drive_client_secret: String,
    #[serde(default)]
    pub drive_redirect_uris: Vec<String>,
    #[serde(default)]
    pub drive_folder: String,
    #[serde(default)]
    pub kumo_server_code: String,
    #[serde(default)]
    pub kumo_library_url: String,
}

impl ConnectionProfile {
    pub fn new(name: impl Into<String>, base_url: impl Into<String>, auth: AuthMode) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            base_url: normalize_base_url(&base_url.into()),
            auth,
            source: SourceKind::OpenList,
            drive_client_id: String::new(),
            drive_client_secret: String::new(),
            drive_redirect_uris: Vec::new(),
            drive_folder: String::new(),
            kumo_server_code: String::new(),
            kumo_library_url: String::new(),
        }
    }

    pub fn new_drive(
        name: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            base_url: String::new(),
            auth: AuthMode::Guest,
            source: SourceKind::GoogleDrive,
            drive_client_id: client_id.into(),
            drive_client_secret: client_secret.into(),
            drive_redirect_uris: Vec::new(),
            drive_folder: String::new(),
            kumo_server_code: String::new(),
            kumo_library_url: String::new(),
        }
    }

    pub fn new_kumo(
        name: impl Into<String>,
        base_url: impl Into<String>,
        library_url: impl Into<String>,
        server_code: impl Into<String>,
        auth: AuthMode,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            base_url: normalize_base_url(&base_url.into()),
            auth,
            source: SourceKind::KumoYami,
            drive_client_id: String::new(),
            drive_client_secret: String::new(),
            drive_redirect_uris: Vec::new(),
            drive_folder: String::new(),
            kumo_server_code: server_code.into(),
            kumo_library_url: normalize_base_url(&library_url.into()),
        }
    }
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

/// Elemento remoto (archivo o carpeta) listado por OpenList.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub modified: Option<DateTime<Utc>>,
    pub created: Option<DateTime<Utc>>,
    pub sign: String,
    pub obj_type: i32,
    #[serde(default)]
    pub resource_key: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub export_ext: String,
    #[serde(default)]
    pub locked: bool,
}

impl RemoteEntry {
    pub fn type_label_es(&self) -> String {
        if self.is_dir {
            return "Carpeta".to_string();
        }
        if !self.export_ext.is_empty() {
            return format!("Google (exporta .{})", self.export_ext);
        }
        match self.obj_type {
            1 => "Video".into(),
            2 => "Audio".into(),
            3 => "Texto".into(),
            4 => "Documento".into(),
            5 => "Imagen".into(),
            _ => extension_label(&self.name),
        }
    }
}

fn extension_label(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_uppercase())
        .unwrap_or_else(|| "Archivo".to_string())
}

/// Resultado de `/api/fs/list`.
#[derive(Debug, Clone, Default)]
pub struct ListResult {
    pub entries: Vec<RemoteEntry>,
    pub total: i64,
    pub provider: String,
    pub write: bool,
}

/// Resultado de `/api/fs/get`.
#[derive(Debug, Clone)]
pub struct FileInfo {
    pub entry: RemoteEntry,
    pub raw_url: String,
    pub sign: String,
    pub provider: String,
}

/// Usuario actual (`/api/me`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CurrentUser {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub base_path: String,
    #[serde(default)]
    pub role: i32,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub otp: bool,
}

impl CurrentUser {
    pub fn is_guest(&self) -> bool {
        self.username.eq_ignore_ascii_case("guest") || self.role == 0 && self.id == 0
    }
}

/// Política cuando el archivo de destino ya existe.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExistingFilePolicy {
    /// Omitir si el tamaño coincide; si no, reanudar o sobrescribir.
    #[default]
    SkipIfComplete,
    Overwrite,
    Rename,
}

impl ExistingFilePolicy {
    pub fn label_es(self) -> &'static str {
        match self {
            Self::SkipIfComplete => "Omitir si ya está completo",
            Self::Overwrite => "Sobrescribir",
            Self::Rename => "Guardar con otro nombre",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Resolving,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
    Skipped,
}

impl TaskStatus {
    pub fn label_es(self) -> &'static str {
        match self {
            Self::Pending => "Pendiente",
            Self::Resolving => "Resolviendo",
            Self::Downloading => "Descargando",
            Self::Paused => "Pausada",
            Self::Completed => "Completada",
            Self::Failed => "Error",
            Self::Cancelled => "Cancelada",
            Self::Skipped => "Omitida",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Skipped
        )
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Resolving | Self::Downloading)
    }
}

/// Tarea de descarga persistente.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: Uuid,
    pub remote_path: String,
    pub relative_path: String,
    pub size: u64,
    pub downloaded: u64,
    pub status: TaskStatus,
    pub error: Option<String>,
    pub sign: String,
    pub password: String,
    #[serde(default)]
    pub speed_bps: f64,
    #[serde(default)]
    pub retries: u32,
    #[serde(default)]
    pub source: SourceKind,
    #[serde(default)]
    pub resource_key: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub extract_status: ExtractStatus,
    #[serde(default)]
    pub extract_path: Option<PathBuf>,
    #[serde(default)]
    pub extract_error: Option<String>,
}

/// Estado de la descompresión automática de un archivo descargado.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractStatus {
    #[default]
    None,
    Pending,
    WaitingParts,
    Queued,
    Extracting,
    Done,
    NeedsPassword,
    Failed,
}

impl ExtractStatus {
    pub fn label_es(self, path: Option<&PathBuf>) -> String {
        match self {
            Self::None => String::new(),
            Self::Pending => "Pendiente".into(),
            Self::WaitingParts => "Pendiente: esperando las demás partes".into(),
            Self::Queued => "En cola de descompresión".into(),
            Self::Extracting => "Descomprimiendo".into(),
            Self::Done => match path {
                Some(path) => format!("Descomprimido en {}", path.display()),
                None => "Descomprimido".into(),
            },
            Self::NeedsPassword => "Error / Requiere contraseña".into(),
            Self::Failed => "Error".into(),
        }
    }
}

impl DownloadTask {
    pub fn new(
        remote_path: String,
        relative_path: String,
        size: u64,
        sign: String,
        password: String,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            remote_path,
            relative_path,
            size,
            downloaded: 0,
            status: TaskStatus::Pending,
            error: None,
            sign,
            password,
            speed_bps: 0.0,
            retries: 0,
            source: SourceKind::OpenList,
            resource_key: String::new(),
            mime_type: String::new(),
            extract_status: ExtractStatus::None,
            extract_path: None,
            extract_error: None,
        }
    }

    pub fn file_name(&self) -> &str {
        std::path::Path::new(&self.relative_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.relative_path)
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.size == 0 {
            if self.status == TaskStatus::Completed {
                1.0
            } else {
                0.0
            }
        } else {
            (self.downloaded as f32 / self.size as f32).clamp(0.0, 1.0)
        }
    }
}

/// Cuándo arranca una cola al recibir archivos.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum QueueStartMode {
    #[default]
    Auto,
    Manual,
    Scheduled,
}

impl QueueStartMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" | "al_recibir" | "receive" => Some(Self::Auto),
            "manual" => Some(Self::Manual),
            "scheduled" | "horario" | "schedule" => Some(Self::Scheduled),
            _ => None,
        }
    }
}

/// Cola de descargas independiente.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadQueue {
    pub id: Uuid,
    pub name: String,
    pub dest_dir: PathBuf,
    pub max_parallel: usize,
    pub paused: bool,
    pub existing_policy: ExistingFilePolicy,
    pub profile_id: Option<Uuid>,
    pub base_url: String,
    pub auth: AuthMode,
    pub tasks: Vec<DownloadTask>,
    #[serde(default)]
    pub drive_profile_id: Option<Uuid>,
    #[serde(default)]
    pub kumo_profile_id: Option<Uuid>,
    /// `None` usa el valor global de Configuración.
    #[serde(default)]
    pub auto_extract: Option<bool>,
    #[serde(default)]
    pub extract_dir: Option<PathBuf>,
    #[serde(default)]
    pub delete_archive_after_extract: Option<bool>,
    #[serde(default)]
    pub start_mode: QueueStartMode,
    #[serde(default = "crate::queue_schedule::default_schedule_start")]
    pub schedule_start: String,
    #[serde(default = "crate::queue_schedule::default_schedule_end")]
    pub schedule_end: String,
    #[serde(default = "crate::queue_schedule::default_schedule_days")]
    pub schedule_days: Vec<u8>,
    /// El usuario pulsó Pausar durante la ventana activa.
    #[serde(default)]
    pub schedule_user_hold: bool,
    /// El usuario pulsó Continuar fuera de la ventana.
    #[serde(default)]
    pub schedule_override: bool,
    /// Última evaluación del horario: la ventana está abierta.
    #[serde(default)]
    pub schedule_window_open: bool,
    /// Tope de la cola en kbps. `0` = sin límite. 1000 kbps = 1 MB/s.
    #[serde(default)]
    pub speed_limit_kbps: u64,
}

impl DownloadQueue {
    pub fn new(name: impl Into<String>, dest_dir: PathBuf) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            dest_dir,
            max_parallel: 3,
            paused: false,
            existing_policy: ExistingFilePolicy::SkipIfComplete,
            profile_id: None,
            base_url: String::new(),
            auth: AuthMode::Guest,
            tasks: Vec::new(),
            drive_profile_id: None,
            kumo_profile_id: None,
            auto_extract: None,
            extract_dir: None,
            delete_archive_after_extract: None,
            start_mode: QueueStartMode::Auto,
            schedule_start: crate::queue_schedule::default_schedule_start(),
            schedule_end: crate::queue_schedule::default_schedule_end(),
            schedule_days: crate::queue_schedule::default_schedule_days(),
            schedule_user_hold: false,
            schedule_override: false,
            schedule_window_open: false,
            speed_limit_kbps: 0,
        }
    }

    pub fn normalize_schedule(&mut self) {
        self.schedule_start =
            crate::queue_schedule::normalize_hhmm(&self.schedule_start, "00:00");
        self.schedule_end = crate::queue_schedule::normalize_hhmm(&self.schedule_end, "07:00");
        self.schedule_days = crate::queue_schedule::normalize_days(&self.schedule_days);
        self.speed_limit_kbps = crate::rate_limit::clamp_kbps(self.speed_limit_kbps);
    }

    pub fn has_unfinished_tasks(&self) -> bool {
        self.tasks.iter().any(|task| {
            matches!(
                task.status,
                TaskStatus::Pending
                    | TaskStatus::Resolving
                    | TaskStatus::Downloading
                    | TaskStatus::Paused
            )
        })
    }

    pub fn clamp_parallel(value: usize) -> usize {
        value.clamp(1, 32)
    }

    pub fn active_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.status.is_active()).count()
    }

    pub fn pending_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Paused))
            .count()
    }

    pub fn completed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped))
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .count()
    }

    pub fn total_bytes(&self) -> u64 {
        self.tasks.iter().map(|t| t.size).sum()
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.tasks
            .iter()
            .map(|t| {
                if matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped) {
                    t.size.max(t.downloaded)
                } else {
                    t.downloaded
                }
            })
            .sum()
    }

    pub fn speed_bps(&self) -> f64 {
        self.tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Downloading)
            .map(|t| t.speed_bps)
            .sum()
    }

    pub fn progress_ratio(&self) -> f32 {
        let total = self.total_bytes();
        if total == 0 {
            if self.tasks.is_empty() {
                0.0
            } else if self.tasks.iter().all(|t| t.status.is_terminal()) {
                1.0
            } else {
                0.0
            }
        } else {
            (self.downloaded_bytes() as f32 / total as f32).clamp(0.0, 1.0)
        }
    }
}

/// Instantánea de una unidad montada.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountInfo {
    pub device: String,
    pub mount_point: PathBuf,
    pub label: String,
    pub fstype: String,
    pub model: String,
    pub removable: bool,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub available_bytes: u64,
    /// Identificador `st_dev` del sistema de archivos, si `stat` pudo leerlo.
    #[serde(default)]
    pub st_dev: Option<u64>,
}

impl MountInfo {
    pub fn display_name(&self) -> String {
        if !self.label.is_empty() {
            format!("{} ({})", self.label, self.mount_point.display())
        } else if !self.model.is_empty() {
            format!("{} ({})", self.model, self.mount_point.display())
        } else {
            format!("{} ({})", self.device, self.mount_point.display())
        }
    }
}

/// Configuración persistente de la aplicación.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub profiles: Vec<ConnectionProfile>,
    #[serde(default)]
    pub last_profile_id: Option<Uuid>,
    #[serde(default)]
    pub last_queue_id: Option<Uuid>,
    #[serde(default)]
    pub window_width: Option<f32>,
    #[serde(default)]
    pub window_height: Option<f32>,
    #[serde(default)]
    pub last_source: SourceKind,
    #[serde(default)]
    pub last_drive_profile_id: Option<Uuid>,
    #[serde(default)]
    pub last_kumo_profile_id: Option<Uuid>,
    #[serde(default)]
    pub default_download_dir: Option<PathBuf>,
    #[serde(default)]
    pub default_parallel: Option<usize>,
    #[serde(default)]
    pub default_policy: Option<ExistingFilePolicy>,
    #[serde(default)]
    pub default_auto_extract: bool,
    #[serde(default)]
    pub default_extract_dir: Option<PathBuf>,
    #[serde(default)]
    pub default_delete_archive_after_extract: bool,
}

/// Estado persistente de las colas.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QueuesState {
    #[serde(default)]
    pub queues: Vec<DownloadQueue>,
}

pub fn join_remote(parent: &str, name: &str) -> String {
    let parent = if parent.is_empty() { "/" } else { parent };
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), name)
    }
}

pub fn parent_remote(path: &str) -> String {
    let path = path.trim_end_matches('/');
    if path.is_empty() || path == "/" {
        return "/".to_string();
    }
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => path[..idx].to_string(),
    }
}

pub fn sanitize_relative(path: &str) -> String {
    path.split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect::<Vec<_>>()
        .join("/")
}
