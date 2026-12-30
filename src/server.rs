//! Servidor headless: API REST, NAS con Range y la PWA embebida.

use crate::cast::{self, CastHub};
use crate::engine::DownloadManager;
use crate::extract::{archive_folder_name, is_primary_archive};
use crate::extract_queue::{ExtractEnqueue, ExtractQueue, ExtractSource, QueuePasswordMode};
use crate::gdrive::{DriveClient, DriveEndpoints};
use crate::gdrive_oauth::{
    authorization_url, exchange_code, extract_oauth_code, parse_drive_import_json, pkce_pair,
    random_state, ImportedDriveAuth, OAuthClientConfig, TokenSet,
};
use crate::gdrive_url::parse_drive_ref;
use crate::kumoyami::{
    lookup_directory, parse_kumo_link, DevicePoll, KumoClient, KumoEndpoints,
};
use crate::media::{self, StreamMode};
use crate::pair::{PairHub, PollResult};
use crate::presence::{PresenceBeat, PresenceHub};
use crate::users::UserStore;
use crate::models::{
    AppConfig, AuthMode, ConnectionProfile, DownloadQueue, RemoteEntry, SourceKind,
};
use crate::fonts;
use crate::mounts::{detect_mounts, device_id_for_path, mount_for_path, space_for_path};
use crate::nas_fs::{self, ConflictPolicy};
use crate::nas_jobs::{FsJobRegistry, FsJobRequest};
use crate::catalog::DriveCatalog;
use crate::disk;
use crate::hls::HlsRegistry;
use crate::pretranscode::PretranscodeRegistry;
use crate::openlist::OpenListClient;
use crate::persist::{self, StorePaths};
use crate::recursive::{expand_drive_selection, expand_kumo_selection, expand_selection};
use crate::sessions::{connect_and_load_drive, connect_and_load_kumo, connect_and_load_openlist};
use crate::space::{
    pending_bytes_on_volume, project_space, projection_summary_es, selection_size, SpaceLevel,
    VolumeRef,
};
use crate::vault;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use futures_util::{stream, StreamExt};
use parking_lot::Mutex;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs;
use std::io::{self, SeekFrom};
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLES_CSS: &str = include_str!("../web/styles.css");
const APP_JS: &str = include_str!("../web/app.js");
const SW_JS: &str = include_str!("../web/sw.js");
const MANIFEST: &str = include_str!("../web/manifest.webmanifest");
const ICON_SVG: &str = include_str!("../web/icon.svg");
const OPENAPI: &str = include_str!("../web/openapi.json");
const ICON_192: &[u8] = include_bytes!("../web/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../web/icon-512.png");

#[derive(Clone)]
pub struct ServeOpts {
    pub bind: String,
    pub nas_root: PathBuf,
    pub paths: StorePaths,
}

#[derive(Clone)]
pub struct ServerState {
    pub paths: StorePaths,
    pub manager: DownloadManager,
    pub nas_root: PathBuf,
    pub token: String,
    live: Arc<Mutex<LiveProviders>>,
    extract_queue: ExtractQueue,
    fs_jobs: FsJobRegistry,
    pretranscode: PretranscodeRegistry,
    hls: HlsRegistry,
    pair: Arc<Mutex<PairHub>>,
    drive_endpoints: Arc<Mutex<DriveEndpoints>>,
    drive_oauth: Arc<Mutex<Option<PendingDriveOAuth>>>,
    kumo_endpoints: Arc<Mutex<KumoEndpoints>>,
    kumo_patreon: Arc<Mutex<Option<PendingKumoPatreon>>>,
    kumo_poll_gen: Arc<AtomicU64>,
    pub cast: Arc<CastHub>,
    pub catalog: Arc<DriveCatalog>,
    pub users: Arc<UserStore>,
    pub presence: Arc<PresenceHub>,
}

#[derive(Clone)]
struct PendingDriveOAuth {
    state: String,
    verifier: String,
    redirect_uri: String,
}

#[derive(Clone)]
struct PendingKumoPatreon {
    state: String,
    device_code: String,
    user_code: String,
    auth_url: String,
    verification_uri: String,
    interval: u64,
    files_url: String,
    library_url: String,
}

impl ServerState {
    pub fn new(
        paths: StorePaths,
        manager: DownloadManager,
        nas_root: PathBuf,
        token: String,
    ) -> Arc<Self> {
        let extract_queue = manager.extract_queue();
        let pretranscode_dir = paths.data_dir.join("pretranscode");
        let catalog = DriveCatalog::open(&paths.config_dir, nas_root.clone());
        catalog.start();
        let users = Arc::new(UserStore::open(&paths.config_dir));
        Arc::new(Self {
            paths,
            manager,
            nas_root,
            token,
            live: Arc::new(Mutex::new(LiveProviders::default())),
            extract_queue,
            fs_jobs: FsJobRegistry::new(),
            pretranscode: PretranscodeRegistry::new(pretranscode_dir),
            hls: HlsRegistry::new(crate::hls::default_root()),
            pair: Arc::new(Mutex::new(PairHub::default())),
            drive_endpoints: Arc::new(Mutex::new(drive_endpoints_from_env())),
            drive_oauth: Arc::new(Mutex::new(None)),
            kumo_endpoints: Arc::new(Mutex::new(kumo_endpoints_from_env())),
            kumo_patreon: Arc::new(Mutex::new(None)),
            kumo_poll_gen: Arc::new(AtomicU64::new(0)),
            cast: CastHub::new(),
            catalog,
            users,
            presence: Arc::new(PresenceHub::new()),
        })
    }

    pub fn set_listen_port(&self, port: u16) {
        self.cast.set_listen_port(port);
    }

    pub fn set_drive_endpoints(&self, endpoints: DriveEndpoints) {
        *self.drive_endpoints.lock() = endpoints;
    }

    fn drive_endpoints(&self) -> DriveEndpoints {
        self.drive_endpoints.lock().clone()
    }

    pub fn set_kumo_endpoints(&self, endpoints: KumoEndpoints) {
        *self.kumo_endpoints.lock() = endpoints;
    }

    fn kumo_endpoints(&self) -> KumoEndpoints {
        self.kumo_endpoints.lock().clone()
    }
}

fn drive_endpoints_from_env() -> DriveEndpoints {
    let mut endpoints = DriveEndpoints::default();
    if let Ok(value) = std::env::var("OPENLIST_DRIVE_API_BASE") {
        if !value.trim().is_empty() {
            endpoints.api_base = value;
        }
    }
    if let Ok(value) = std::env::var("OPENLIST_DRIVE_TOKEN_URL") {
        if !value.trim().is_empty() {
            endpoints.token_url = value;
        }
    }
    if let Ok(value) = std::env::var("OPENLIST_DRIVE_AUTH_URL") {
        if !value.trim().is_empty() {
            endpoints.auth_url = value;
        }
    }
    endpoints
}

fn kumo_endpoints_from_env() -> KumoEndpoints {
    let mut endpoints = KumoEndpoints::default();
    if let Ok(value) = std::env::var("OPENLIST_KUMO_DIRECTORY") {
        if !value.trim().is_empty() {
            endpoints.directory_base = value;
        }
    }
    endpoints
}

#[derive(Default)]
struct LiveProviders {
    openlist: Option<OpenListClient>,
    openlist_user: String,
    openlist_profile: Option<Uuid>,
    drive: Option<DriveClient>,
    drive_user: String,
    drive_profile: Option<Uuid>,
    kumo: Option<KumoClient>,
    kumo_user: String,
    kumo_profile: Option<Uuid>,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
    fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }
    fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "Falta el token de acceso")
    }
    fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

pub fn load_or_create_token(paths: &StorePaths) -> io::Result<String> {
    if let Ok(value) = std::env::var("OPENLIST_DESCARGAS_API_TOKEN") {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    paths.ensure_dirs()?;
    let path = paths.api_token_file();
    if let Ok(existing) = fs::read_to_string(&path) {
        let trimmed = existing.trim().to_string();
        if !trimmed.is_empty() {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            return Ok(trimmed);
        }
    }
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    fs::write(&path, format!("{token}\n"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(token)
}

pub async fn run(opts: ServeOpts) -> anyhow::Result<()> {
    let token = load_or_create_token(&opts.paths)?;
    fs::create_dir_all(&opts.nas_root)?;
    let manager = DownloadManager::new(opts.paths.clone(), true, tokio::runtime::Handle::current());
    let config = persist::load_config(&opts.paths);
    manager.set_profiles(config.profiles.clone());
    manager.set_active_drive_profile(config.last_drive_profile_id);
    manager.set_active_kumo_profile(config.last_kumo_profile_id);
    let state = ServerState::new(
        opts.paths.clone(),
        manager,
        opts.nas_root.clone(),
        token.clone(),
    );
    let boot = state.clone();
    tokio::spawn(async move {
        auto_connect(&boot).await;
    });
    let hls_cleaner = state.hls.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            let registry = hls_cleaner.clone();
            let _ = tokio::task::spawn_blocking(move || registry.cleanup_idle()).await;
        }
    });
    let addr: SocketAddr = opts.bind.parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    state.set_listen_port(bound.port());
    let app = router(state);
    println!("kitsuDrive en http://{bound}");
    println!("Token de acceso: {token}");
    println!("La PWA está en / y la API en /api/v1/openapi.json");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

pub fn router(state: Arc<ServerState>) -> Router {
    let api = Router::new()
        .route("/api/v1/nas/drives", get(nas_drives))
        .route("/api/v1/nas/drives/:name/smart", get(nas_drive_smart))
        .route("/api/v1/nas/drives/:name/standby", post(nas_drive_standby))
        .route("/api/v1/nas/drives/:name/wake", post(nas_drive_wake))
        .route("/api/v1/nas/drives/:name/unmount", post(nas_drive_unmount))
        .route("/api/v1/nas/list", get(nas_list))
        .route("/api/v1/nas/catalog", get(nas_catalog))
        .route("/api/v1/nas/catalog/:serial/list", get(nas_catalog_list))
        .route("/api/v1/nas/catalog/:serial/search", get(nas_catalog_search))
        .route("/api/v1/nas/catalog/:serial/reindex", post(nas_catalog_reindex))
        .route("/api/v1/nas/catalog/:serial", delete(nas_catalog_forget))
        .route("/api/v1/nas/info", get(nas_info))
        .route("/api/v1/system/status", get(system_status))
        .route("/api/v1/system/update/check", get(system_update_check))
        .route("/api/v1/system/update/apply", post(system_update_apply))
        .route("/api/v1/stream/pretranscode", post(pretranscode_start))
        .route("/api/v1/stream/pretranscode/:id", get(pretranscode_status))
        .route(
            "/api/v1/stream/pretranscode/:id/cancel",
            post(pretranscode_cancel),
        )
        .route("/api/v1/stream/hls/start", post(hls_start))
        .route("/api/v1/stream/hls/:id/stop", post(hls_stop))
        .route(
            "/api/v1/nas/upload",
            post(nas_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/v1/nas/mkdir", post(nas_mkdir))
        .route("/api/v1/nas/rename", post(nas_rename))
        .route("/api/v1/nas/copy", post(nas_copy))
        .route("/api/v1/nas/move", post(nas_move))
        .route("/api/v1/nas/jobs", get(nas_fs_jobs))
        .route("/api/v1/nas/jobs/clear", post(nas_fs_jobs_clear))
        .route("/api/v1/nas/jobs/:id", get(nas_fs_job))
        .route("/api/v1/nas/jobs/:id/cancel", post(nas_fs_job_cancel))
        .route("/api/v1/nas/entry", delete(nas_delete))
        .route("/api/v1/nas/extract", post(nas_extract))
        .route("/api/v1/nas/extract/jobs", get(nas_extract_jobs))
        .route("/api/v1/nas/extract/jobs/clear", post(nas_extract_jobs_clear))
        .route("/api/v1/extractions", get(extractions_list).post(nas_extract))
        .route("/api/v1/extractions/clear", post(extractions_clear))
        .route("/api/v1/extractions/:id/cancel", post(extractions_cancel))
        .route("/api/v1/nas/media/tracks", get(nas_media_tracks))
        .route("/api/v1/auth/pair/pending", get(pair_pending))
        .route("/api/v1/auth/pair/approve", post(pair_approve))
        .route("/api/v1/auth/pair/reject", post(pair_reject))
        .route("/api/v1/cast/devices", get(cast_devices))
        .route("/api/v1/cast/play", post(cast_play))
        .route("/api/v1/cast/control", post(cast_control))
        .route("/api/v1/cast/status", get(cast_status))
        .route("/api/v1/providers", get(providers_status))
        .route("/api/v1/gdrive/import-json", post(gdrive_import_json))
        .route("/api/v1/gdrive/oauth/start", post(gdrive_oauth_start))
        .route("/api/v1/gdrive/oauth/exchange", post(gdrive_oauth_exchange))
        .route("/api/v1/gdrive/test", post(gdrive_test))
        .route("/api/v1/gdrive/disconnect", post(gdrive_disconnect))
        .route("/api/v1/gdrive/status", get(gdrive_status))
        .route("/api/v1/kumoyami/patreon/start", post(kumo_patreon_start))
        .route("/api/v1/kumoyami/patreon/exchange", post(kumo_patreon_exchange))
        .route("/api/v1/kumoyami/resolve", post(kumo_resolve))
        .route("/api/v1/kumoyami/test", post(kumo_test))
        .route("/api/v1/kumoyami/disconnect", post(kumo_disconnect))
        .route("/api/v1/kumoyami/status", get(kumo_status))
        .route("/api/v1/providers/:source/connect", post(provider_connect))
        .route(
            "/api/v1/providers/:source/accounts/:id/activate",
            post(provider_account_activate),
        )
        .route(
            "/api/v1/providers/:source/accounts/:id",
            delete(provider_account_delete),
        )
        .route("/api/v1/providers/:source/browse", get(provider_browse))
        .route("/api/v1/providers/:source/search", get(provider_search))
        .route("/api/v1/cloud/search", get(cloud_search))
        .route(
            "/api/v1/providers/:source/open-link",
            post(provider_open_link),
        )
        .route("/api/v1/queues", get(queues_list).post(queues_create))
        .route(
            "/api/v1/queues/:id",
            patch(queues_patch).delete(queues_delete),
        )
        .route("/api/v1/queues/:id/pause", post(queues_pause))
        .route("/api/v1/queues/:id/resume", post(queues_resume))
        .route("/api/v1/queues/:id/clear", post(queues_clear))
        .route("/api/v1/queues/:id/retry", post(queues_retry))
        .route("/api/v1/queues/:id/enqueue", post(queues_enqueue))
        .route(
            "/api/v1/queues/:id/tasks/:task_id",
            delete(queues_delete_task),
        )
        .route(
            "/api/v1/queues/:id/tasks/:task_id/retry-extract",
            post(queues_retry_extract),
        )
        .route("/api/v1/events", get(events))
        .route("/api/v1/space", get(space_projection))
        .route("/api/v1/users", get(users_list).post(users_create))
        .route("/api/v1/users/:id", patch(users_patch).delete(users_delete))
        .route("/api/v1/users/:id/history", get(users_history).delete(users_history_clear))
        .route("/api/v1/users/:id/history/folder", post(users_history_folder).delete(users_history_folder_delete))
        .route("/api/v1/users/:id/history/playback", post(users_history_playback))
        .route("/api/v1/presence/heartbeat", post(presence_heartbeat))
        .route("/api/v1/presence/live", get(presence_live))
        .route("/api/v1/settings", get(settings_get).patch(settings_patch))
        .route(
            "/api/v1/archive-passwords",
            get(passwords_list).post(passwords_add),
        )
        .route("/api/v1/archive-passwords/:id", delete(passwords_delete))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer,
        ));

    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/styles.css", get(styles))
        .route("/app.js", get(app_js))
        .route("/sw.js", get(sw_js))
        .route("/manifest.webmanifest", get(manifest))
        .route("/icon.svg", get(icon_svg))
        .route("/icon-192.png", get(icon_192))
        .route("/icon-512.png", get(icon_512))
        .route("/fonts/:name", get(font_file))
        .route("/api/v1/health", get(health))
        .route("/api/v1/openapi.json", get(openapi))
        .route("/api/v1/nas/file", get(nas_file))
        .route("/api/users", get(users_list).post(users_create))
        .route("/api/users/:id", patch(users_patch).delete(users_delete))
        .route("/api/users/:id/history", get(users_history).delete(users_history_clear))
        .route("/api/users/:id/history/folder", post(users_history_folder).delete(users_history_folder_delete))
        .route("/api/users/:id/history/playback", post(users_history_playback))
        .route("/api/presence/heartbeat", post(presence_heartbeat))
        .route("/api/presence/live", get(presence_live))
        .route("/api/system/status", get(system_status_alias))
        .route("/api/v1/nas/media/subtitle", get(nas_media_subtitle))
        .route("/api/v1/nas/media/stream", get(nas_media_stream))
        .route("/api/v1/nas/media/keyframe", get(nas_media_keyframe))
        .route(
            "/api/v1/stream/pretranscode/:id/file",
            get(pretranscode_file),
        )
        .route("/api/v1/stream/hls/:id/:file", get(hls_file))
        .route("/api/v1/auth/pair/start", post(pair_start))
        .route("/api/v1/auth/pair/poll", get(pair_poll))
        .route("/api/v1/gdrive/oauth/callback", get(gdrive_oauth_callback))
        .route(
            "/api/v1/kumoyami/patreon/callback",
            get(kumo_patreon_callback),
        )
        .route(
            "/api/v1/cast/stream/:cast_id/:filename",
            get(cast_stream),
        )
        .merge(api)
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn(cors))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            observe_media_streams,
        ))
        .with_state(state)
}

async fn observe_media_streams(
    State(state): State<Arc<ServerState>>,
    connect: Option<ConnectInfo<SocketAddr>>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let range = req.headers().contains_key(header::RANGE);
    if let Some(kind) = stream_request_kind(&path, &query, range) {
        let ip = connect
            .map(|ConnectInfo(addr)| addr.ip().to_string())
            .unwrap_or_default();
        let media = query_value(&query, "path").unwrap_or_default();
        state.presence.note_stream(&ip, &media, kind);
    }
    next.run(req).await
}

fn stream_request_kind(path: &str, query: &str, range: bool) -> Option<&'static str> {
    if path.starts_with("/api/v1/stream/hls/") {
        return Some("HLS");
    }
    if path.starts_with("/api/v1/cast/stream/") {
        return Some("Cast");
    }
    if path == "/api/v1/nas/media/stream" || path.starts_with("/api/v1/stream/pretranscode/") {
        let mode = query_value(query, "mode").unwrap_or_default();
        return Some(if mode == "direct" || mode == "directo" {
            "Directo"
        } else {
            "Remux"
        });
    }
    if path == "/api/v1/nas/file" && range {
        let media = query_value(query, "path").unwrap_or_default().to_ascii_lowercase();
        if media.ends_with(".mp4")
            || media.ends_with(".mkv")
            || media.ends_with(".webm")
            || media.ends_with(".mov")
            || media.ends_with(".m4v")
            || media.ends_with(".avi")
            || media.ends_with(".ts")
        {
            return Some("Directo");
        }
    }
    None
}

fn query_value(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        if parts.next() == Some(key) {
            let raw = parts.next().unwrap_or("");
            return Some(urlencoding::decode(raw).unwrap_or_else(|_| raw.into()).into_owned());
        }
    }
    None
}

async fn cors(req: Request<Body>, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        let mut res = StatusCode::NO_CONTENT.into_response();
        add_cors(res.headers_mut());
        return res;
    }
    let mut res = next.run(req).await;
    add_cors(res.headers_mut());
    res
}

fn add_cors(headers: &mut HeaderMap) {
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, Range"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static(
            "Content-Range, Accept-Ranges, Content-Length, Content-Disposition, X-Media-Mode, X-Kitsu-Actual-Start",
        ),
    );
}

async fn require_bearer(
    State(state): State<Arc<ServerState>>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let query_token = req.uri().query().and_then(|query| {
        query.split('&').find_map(|pair| {
            let mut parts = pair.splitn(2, '=');
            if parts.next() == Some("token") {
                parts.next().map(|value| {
                    urlencoding::decode(value)
                        .unwrap_or_else(|_| value.into())
                        .into_owned()
                })
            } else {
                None
            }
        })
    });
    if bearer_ok(&state.token, req.headers(), query_token.as_deref()) {
        next.run(req).await
    } else {
        ApiError::unauthorized().into_response()
    }
}

fn bearer_ok(expected: &str, headers: &HeaderMap, query_token: Option<&str>) -> bool {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(token) = value.strip_prefix("Bearer ") {
            if constant_eq(token.trim(), expected) {
                return true;
            }
        }
    }
    if let Some(token) = query_token {
        return constant_eq(token, expected);
    }
    false
}

fn constant_eq(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.bytes()
        .zip(right.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

async fn index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        INDEX_HTML,
    )
}
async fn styles() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
}
async fn app_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        APP_JS,
    )
}
async fn sw_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        SW_JS,
    )
}
async fn manifest() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/manifest+json")],
        MANIFEST,
    )
}
async fn icon_svg() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/svg+xml")], ICON_SVG)
}
async fn icon_192() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], ICON_192)
}
async fn icon_512() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], ICON_512)
}
async fn font_file(Path(name): Path<String>) -> impl IntoResponse {
    match fonts::font_bytes(&name) {
        Some(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "font/woff2"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn openapi() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json")], OPENAPI)
}

async fn health() -> Json<Value> {
    Json(json!({
        "ok": true,
        "name": "openlist-descargas",
        "mode": "serve"
    }))
}

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
    token: Option<String>,
    download: Option<String>,
}

fn nas_resolve(root: &FsPath, rel: &str, must_exist: bool) -> ApiResult<PathBuf> {
    let rel = rel.trim().trim_start_matches('/');
    if rel.contains('\0') {
        return Err(ApiError::bad("Ruta inválida"));
    }
    let mut joined = root.to_path_buf();
    if !rel.is_empty() {
        for component in FsPath::new(rel).components() {
            match component {
                Component::Normal(part) => joined.push(part),
                Component::CurDir => {}
                _ => return Err(ApiError::bad("La ruta sale de la raíz del NAS")),
            }
        }
    }
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if must_exist {
        let canon = joined
            .canonicalize()
            .map_err(|_| ApiError::not_found("No existe esa ruta"))?;
        if !canon.starts_with(&root_canon) {
            return Err(ApiError::bad("La ruta sale de la raíz del NAS"));
        }
        return Ok(canon);
    }
    if joined.exists() {
        let canon = joined
            .canonicalize()
            .map_err(|e| ApiError::bad(e.to_string()))?;
        if !canon.starts_with(&root_canon) {
            return Err(ApiError::bad("La ruta sale de la raíz del NAS"));
        }
        return Ok(canon);
    }
    let parent = joined.parent().unwrap_or(root);
    let parent_canon = parent
        .canonicalize()
        .map_err(|_| ApiError::not_found("La carpeta padre no existe"))?;
    if !parent_canon.starts_with(&root_canon) {
        return Err(ApiError::bad("La ruta sale de la raíz del NAS"));
    }
    Ok(parent_canon.join(joined.file_name().unwrap_or_default()))
}

fn rel_of(root: &FsPath, path: &FsPath) -> String {
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    path.strip_prefix(&root_canon)
        .or_else(|_| path.strip_prefix(root))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

fn nas_drives_json_with_catalog(root: &FsPath, catalog: Option<&DriveCatalog>) -> Vec<Value> {
    let mut drives = Vec::new();
    let mut saw_skipped_dir = false;
    let mounts = detect_mounts();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            if !disk::is_listable_nas_drive(root, &path) {
                saw_skipped_dir = true;
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let mount = mount_for_path(&mounts, &path);
            let folder = rel_of(root, &path.canonicalize().unwrap_or(path.clone()));
            let (power_state, temperature_c) = disk::drive_listing_telemetry(root, &folder);
            let sleeping = disk::drive_listing_sleeping(root, &folder, &power_state);
            let (total, free, avail) = if sleeping {
                disk::remembered_drive_space(&folder).unwrap_or((0, 0, 0))
            } else {
                let space = space_for_path(&path).unwrap_or((0, 0, 0));
                disk::remember_drive_space(&folder, space.0, space.1, space.2);
                space
            };
            let catalog_status = catalog.and_then(|item| item.status_for_mount(&folder));
            drives.push(json!({
                "name": mount.map(|m| if m.label.is_empty() { name.clone() } else { m.label.clone() }).unwrap_or(name),
                "path": folder,
                "mount_point": path.display().to_string(),
                "total_bytes": total,
                "free_bytes": avail.max(free),
                "used_bytes": total.saturating_sub(avail.max(free)),
                "power_state": power_state,
                "temperature_c": temperature_c,
                "sleeping": sleeping,
                "serial": catalog_status.as_ref().map(|item| item.0.clone()).unwrap_or_default(),
                "model": catalog_status.as_ref().map(|item| item.1.clone()).unwrap_or_default(),
                "indexing": catalog_status.as_ref().map(|item| item.2).unwrap_or(false),
                "indexed_at": catalog_status.as_ref().map(|item| item.3).unwrap_or(0),
            }));
        }
    }
    if drives.is_empty() && !saw_skipped_dir {
        let (total, free, avail) = space_for_path(root).unwrap_or((0, 0, 0));
        drives.push(json!({
            "name": "NAS",
            "path": "",
            "mount_point": root.display().to_string(),
            "total_bytes": total,
            "free_bytes": avail.max(free),
            "used_bytes": total.saturating_sub(avail.max(free)),
            "power_state": "unknown",
            "temperature_c": null,
        }));
    }
    drives
}

async fn nas_drives(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let root = state.nas_root.clone();
    let catalog = state.catalog.clone();
    let drives = tokio::task::spawn_blocking(move || nas_drives_json_with_catalog(&root, Some(&catalog)))
        .await
        .unwrap_or_default();
    Json(json!({ "drives": drives }))
}

async fn nas_drive_smart(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    let root = state.nas_root.clone();
    let report = tokio::task::spawn_blocking(move || disk::smart_report(&root, &name))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!(report)))
}

async fn nas_drive_standby(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    let root = state.nas_root.clone();
    let (power_state, message) = tokio::task::spawn_blocking(move || disk::standby_drive(&root, &name))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "power_state": power_state, "message": message })))
}

async fn nas_drive_wake(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    let root = state.nas_root.clone();
    let (power_state, message) = tokio::task::spawn_blocking(move || disk::wake_drive(&root, &name))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "power_state": power_state, "message": message })))
}

async fn nas_drive_unmount(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    if let Some(reason) = drive_busy_reason(&state, &name) {
        return Err(ApiError::bad(reason));
    }
    let root = state.nas_root.clone();
    let drive = name.clone();
    let (spun_down, message) = tokio::task::spawn_blocking(move || disk::unmount_drive(&root, &drive))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!({
        "ok": true,
        "unmounted": true,
        "spun_down": spun_down,
        "message": message,
    })))
}

fn drive_busy_reason(state: &ServerState, name: &str) -> Option<String> {
    let prefix = name.trim_matches('/');
    let touches = |path: &str| {
        let path = path.trim_start_matches('/');
        path == prefix || path.starts_with(&format!("{prefix}/"))
    };
    for job in state.fs_jobs.snapshot().jobs {
        if job.status != "running" && job.status != "queued" {
            continue;
        }
        if touches(&job.destination) || job.sources.iter().any(|source| touches(source)) {
            return Some("El disco está ocupado con una copia o un movimiento.".into());
        }
    }
    for job in state.extract_queue.snapshot().jobs {
        if job.status != "running" && job.status != "queued" {
            continue;
        }
        if touches(&job.path) || touches(&job.archive_path) {
            return Some("El disco está ocupado con una extracción.".into());
        }
    }
    None
}

async fn nas_catalog(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let catalog = state.catalog.clone();
    let drives = tokio::task::spawn_blocking(move || catalog.drives_json())
        .await
        .unwrap_or_default();
    Json(json!({ "drives": drives }))
}

async fn nas_catalog_list(
    State(state): State<Arc<ServerState>>,
    Path(serial): Path<String>,
    Query(query): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let catalog = state.catalog.clone();
    let path = query.path.unwrap_or_default();
    let listed_path = path.clone();
    let listed = tokio::task::spawn_blocking(move || catalog.list(&serial, &path))
        .await
        .map_err(|err| ApiError::bad(err.to_string()))?
        .map_err(ApiError::bad)?;
    let (drive, entries) = listed;
    Ok(Json(json!({
        "serial": drive.serial,
        "model": drive.model,
        "label": drive.last_label,
        "path": listed_path.trim_matches('/'),
        "drive": drive,
        "entries": entries,
    })))
}

async fn nas_catalog_search(
    State(state): State<Arc<ServerState>>,
    Path(serial): Path<String>,
    Query(query): Query<CatalogSearchQuery>,
) -> ApiResult<Json<Value>> {
    let catalog = state.catalog.clone();
    let needle = query.q.unwrap_or_default();
    let hits = tokio::task::spawn_blocking(move || catalog.search(&serial, &needle))
        .await
        .map_err(|err| ApiError::bad(err.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!({ "entries": hits })))
}

async fn nas_catalog_reindex(
    State(state): State<Arc<ServerState>>,
    Path(serial): Path<String>,
) -> ApiResult<Json<Value>> {
    state.catalog.poll_once();
    state
        .catalog
        .queue_reindex(&serial)
        .map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "indexing": true })))
}

async fn nas_catalog_forget(
    State(state): State<Arc<ServerState>>,
    Path(serial): Path<String>,
) -> ApiResult<Json<Value>> {
    let catalog = state.catalog.clone();
    tokio::task::spawn_blocking(move || catalog.forget(&serial))
        .await
        .map_err(|err| ApiError::bad(err.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CatalogSearchQuery {
    q: Option<String>,
}

async fn nas_list(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let rel = query.path.unwrap_or_default();
    let dir = nas_resolve(&state.nas_root, &rel, true)?;
    if !dir.is_dir() {
        return Err(ApiError::bad("Esa ruta no es una carpeta"));
    }
    let mut entries = Vec::new();
    let read = fs::read_dir(&dir).map_err(|e| ApiError::bad(e.to_string()))?;
    for entry in read.flatten() {
        let path = entry.path();
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|value| value.as_secs())
            .unwrap_or(0);
        entries.push(json!({
            "name": entry.file_name().to_string_lossy(),
            "path": rel_of(&state.nas_root, &path.canonicalize().unwrap_or(path)),
            "is_dir": is_dir,
            "size": if is_dir { 0 } else { size },
            "modified": modified,
        }));
    }
    entries.sort_by(|a, b| {
        let ad = a["is_dir"].as_bool().unwrap_or(false);
        let bd = b["is_dir"].as_bool().unwrap_or(false);
        bd.cmp(&ad).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
        })
    });
    Ok(Json(json!({
        "path": rel.trim_start_matches('/'),
        "drives": nas_drives_json_with_catalog(&state.nas_root, Some(&state.catalog)),
        "entries": entries,
    })))
}

fn request_authorized(state: &ServerState, headers: &HeaderMap, token: Option<&str>) -> bool {
    bearer_ok(&state.token, headers, token)
}

#[derive(Deserialize)]
struct UsersQuery {
    client_id: Option<String>,
    token: Option<String>,
}

#[derive(Deserialize)]
struct UserWriteBody {
    name: Option<String>,
    client_id: Option<String>,
    avatar_color: Option<String>,
    avatar_icon: Option<String>,
}

#[derive(Deserialize)]
struct FolderHistoryBody {
    drive_id: Option<String>,
    drive_label: Option<String>,
    path: String,
    folder_name: Option<String>,
}

#[derive(Deserialize)]
struct PlaybackHistoryBody {
    drive_id: Option<String>,
    path: String,
    file_name: Option<String>,
    position_sec: Option<f64>,
    duration_sec: Option<f64>,
}

#[derive(Deserialize)]
struct HistoryDeleteQuery {
    path: Option<String>,
    token: Option<String>,
}

fn user_json(user: &crate::users::UserProfile) -> Value {
    let mut playback: Vec<_> = user.playback.values().cloned().collect();
    playback.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    json!({
        "id": user.id,
        "name": user.name,
        "avatar_color": user.avatar_color,
        "avatar_icon": user.avatar_icon,
        "client_ids": user.client_ids,
        "created_at": user.created_at,
        "updated_at": user.updated_at,
        "last_location": user.last_location,
        "folders": user.folders,
        "playback": playback,
    })
}

async fn users_list(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let users = state.users.list();
    let current = query
        .client_id
        .as_deref()
        .and_then(|client| state.users.find_by_client(client));
    Ok(Json(json!({
        "users": users.iter().map(user_json).collect::<Vec<_>>(),
        "current": current.as_ref().map(user_json),
    })))
}

async fn users_create(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
    Json(body): Json<UserWriteBody>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let name = body.name.as_deref().unwrap_or("Invitado");
    let client = body
        .client_id
        .as_deref()
        .or(query.client_id.as_deref())
        .unwrap_or("");
    let user = state
        .users
        .create_profile(
            name,
            client,
            body.avatar_color.as_deref(),
            body.avatar_icon.as_deref(),
        )
        .map_err(ApiError::bad)?;
    Ok(Json(user_json(&user)))
}

async fn users_patch(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
    Json(body): Json<UserWriteBody>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let user = state
        .users
        .update_profile(
            &id,
            body.name.as_deref(),
            body.client_id.as_deref(),
            body.avatar_color.as_deref(),
            body.avatar_icon.as_deref(),
        )
        .map_err(ApiError::bad)?;
    Ok(Json(user_json(&user)))
}

async fn users_delete(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    state.users.delete(&id).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn users_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let user = state
        .users
        .get(&id)
        .ok_or_else(|| ApiError::not_found("No existe ese perfil"))?;
    Ok(Json(user_json(&user)))
}

async fn users_history_folder(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
    Json(body): Json<FolderHistoryBody>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let user = state
        .users
        .record_folder(
            &id,
            body.drive_id.as_deref().unwrap_or(""),
            body.drive_label.as_deref().unwrap_or(""),
            &body.path,
            body.folder_name.as_deref().unwrap_or(""),
        )
        .map_err(ApiError::bad)?;
    Ok(Json(user_json(&user)))
}

async fn users_history_folder_delete(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HistoryDeleteQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let path = query.path.as_deref().unwrap_or("");
    let user = state.users.remove_folder(&id, path).map_err(ApiError::bad)?;
    Ok(Json(user_json(&user)))
}

async fn users_history_playback(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
    Json(body): Json<PlaybackHistoryBody>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let mark = state
        .users
        .record_playback(
            &id,
            body.drive_id.as_deref().unwrap_or(""),
            &body.path,
            body.file_name.as_deref().unwrap_or(""),
            body.position_sec.unwrap_or(0.0),
            body.duration_sec.unwrap_or(0.0),
        )
        .map_err(ApiError::bad)?;
    Ok(Json(json!(mark)))
}

async fn users_history_clear(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let user = state.users.clear_history(&id).map_err(ApiError::bad)?;
    Ok(Json(user_json(&user)))
}

async fn presence_heartbeat(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    connect: Option<ConnectInfo<SocketAddr>>,
    Query(query): Query<UsersQuery>,
    Json(body): Json<PresenceBeat>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let ip = connect
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_default();
    state.presence.heartbeat(body, &ip);
    Ok(Json(json!({ "ok": true })))
}

async fn presence_live(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    Ok(Json(state.presence.snapshot()))
}

async fn system_status_alias(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
) -> ApiResult<Json<Value>> {
    if !request_authorized(&state, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    Ok(system_status(State(state)).await)
}

async fn system_status(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let root = state.nas_root.clone();
    let status = tokio::task::spawn_blocking({
        let root = root.clone();
        move || crate::system_status::read_status_for(&root)
    })
    .await
    .unwrap_or_else(|_| crate::system_status::read_status_for(&root));
    Json(json!(status))
}

fn update_busy_reason(state: &ServerState) -> Option<String> {
    let extracting = state
        .extract_queue
        .snapshot()
        .jobs
        .iter()
        .any(|job| job.status == "running" || job.status == "queued")
        || state.manager.snapshot().iter().any(|queue| {
            queue.tasks.iter().any(|task| {
                matches!(
                    task.extract_status,
                    crate::models::ExtractStatus::Queued | crate::models::ExtractStatus::Extracting
                )
            })
        });
    let transferring = state.manager.snapshot().iter().any(|queue| {
        queue
            .tasks
            .iter()
            .any(|task| task.status.is_active())
    }) || state
        .fs_jobs
        .snapshot()
        .jobs
        .iter()
        .any(|job| job.status == "running" || job.status == "queued");
    crate::updater::busy_reason(extracting, transferring)
}

async fn system_update_check(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let busy = update_busy_reason(&state);
    Json(json!(crate::updater::check_for_update(busy).await))
}

async fn system_update_apply(State(state): State<Arc<ServerState>>) -> ApiResult<Json<Value>> {
    if let Some(reason) = update_busy_reason(&state) {
        return Err(ApiError::conflict(reason));
    }
    match crate::updater::apply_update().await {
        Ok(tag) => Ok(Json(json!({
            "ok": true,
            "restarting": crate::updater::should_restart(),
            "target_tag": tag,
        }))),
        Err(err) => Err(ApiError::bad(err)),
    }
}

async fn nas_info(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let rel = query.path.unwrap_or_default();
    let path = nas_resolve(&state.nas_root, &rel, true)?;
    let meta = fs::symlink_metadata(&path).map_err(|e| ApiError::bad(e.to_string()))?;
    let is_dir = meta.is_dir();
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_secs())
        .unwrap_or(0);
    let stats = tokio::task::spawn_blocking({
        let path = path.clone();
        move || nas_fs::measure_tree_stats(&path)
    })
    .await
    .map_err(|e| ApiError::bad(e.to_string()))?
    .map_err(|e| ApiError::bad(e.to_string()))?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_string();
    Ok(Json(json!({
        "path": rel.trim_start_matches('/'),
        "name": name,
        "is_dir": is_dir,
        "size": stats.bytes,
        "files": stats.files,
        "folders": if is_dir { stats.folders.saturating_sub(1) } else { 0 },
        "modified": modified,
    })))
}

fn mime_for(path: &FsPath) -> &'static str {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".mp4") || name.ends_with(".m4v") {
        "video/mp4"
    } else if name.ends_with(".mkv") {
        "video/x-matroska"
    } else if name.ends_with(".webm") {
        "video/webm"
    } else if name.ends_with(".avi") {
        "video/x-msvideo"
    } else if name.ends_with(".mov") {
        "video/quicktime"
    } else if name.ends_with(".ts") || name.ends_with(".m2ts") {
        "video/mp2t"
    } else if name.ends_with(".mpg") || name.ends_with(".mpeg") {
        "video/mpeg"
    } else if name.ends_with(".ogg") || name.ends_with(".oga") {
        "audio/ogg"
    } else if name.ends_with(".mp3") {
        "audio/mpeg"
    } else if name.ends_with(".wav") {
        "audio/wav"
    } else if name.ends_with(".flac") {
        "audio/flac"
    } else if name.ends_with(".m4a") || name.ends_with(".aac") {
        "audio/mp4"
    } else if name.ends_with(".png") {
        "image/png"
    } else if name.ends_with(".jpg") || name.ends_with(".jpeg") {
        "image/jpeg"
    } else if name.ends_with(".gif") {
        "image/gif"
    } else if name.ends_with(".webp") {
        "image/webp"
    } else if name.ends_with(".bmp") {
        "image/bmp"
    } else if name.ends_with(".svg") {
        "image/svg+xml"
    } else if name.ends_with(".pdf") {
        "application/pdf"
    } else if name.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let header = header.trim();
    let spec = header.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 || size == 0 {
            return None;
        }
        let start = size.saturating_sub(suffix);
        return Some((start, size - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= size {
        return None;
    }
    let end = if end_s.is_empty() {
        size - 1
    } else {
        end_s.parse::<u64>().ok()?.min(size - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

async fn nas_file(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<FileQuery>,
) -> ApiResult<Response> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let path = nas_resolve(&state.nas_root, &query.path, true)?;
    if !path.is_file() {
        return Err(ApiError::bad("Esa ruta no es un archivo"));
    }
    let meta = fs::metadata(&path).map_err(|e| ApiError::bad(e.to_string()))?;
    let size = meta.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, size));
    if headers.get(header::RANGE).is_some() && range.is_none() && size > 0 {
        let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes */{size}")).unwrap(),
        );
        return Ok(res);
    }
    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None if size == 0 => (0, 0, StatusCode::OK),
        None => (0, size - 1, StatusCode::OK),
    };
    let mut file = tokio::fs::File::open(&path)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    let length = if size == 0 { 0 } else { end - start + 1 };
    let stream = stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, io::Error>(bytes::Bytes::from(buf)),
                    (file, remaining - n as u64),
                ))
            }
            Err(err) => Some((Err(err), (file, 0))),
        }
    });
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime_for(&path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length.to_string())
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if status == StatusCode::PARTIAL_CONTENT {
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).unwrap(),
        );
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archivo");
    let disposition = if query.download.as_deref() == Some("1") {
        format!("attachment; filename=\"{filename}\"")
    } else {
        format!("inline; filename=\"{filename}\"")
    };
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(res)
}

#[derive(Deserialize)]
struct MediaPathQuery {
    path: String,
}

#[derive(Deserialize)]
struct SubtitleQuery {
    path: String,
    source: Option<String>,
    index: Option<usize>,
    file: Option<String>,
    start: Option<f64>,
    audio: Option<usize>,
    token: Option<String>,
}

#[derive(Deserialize)]
struct StreamQuery {
    path: String,
    audio: Option<usize>,
    mode: Option<String>,
    start: Option<f64>,
    token: Option<String>,
    client: Option<String>,
    remux_resume: Option<String>,
}

#[derive(Deserialize)]
struct KeyframeQuery {
    path: String,
    at: Option<f64>,
    token: Option<String>,
}

fn client_is_webos(client: Option<&str>) -> bool {
    client
        .map(|value| value.trim().eq_ignore_ascii_case("webos"))
        .unwrap_or(false)
}

fn query_flag(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let value = value.trim().to_ascii_lowercase();
    matches!(value.as_str(), "1" | "true" | "yes")
}

#[derive(Deserialize)]
struct PairPollQuery {
    device_id: String,
}

#[derive(Deserialize)]
struct PairCodeBody {
    code: String,
}

async fn nas_media_tracks(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<MediaPathQuery>,
) -> ApiResult<Json<Value>> {
    let path = media_file(&state, &query.path)?;
    let tracks = tokio::task::spawn_blocking(move || media::probe_tracks(&path))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    Ok(Json(serde_json::to_value(tracks).unwrap_or_else(|_| json!({}))))
}

async fn nas_media_subtitle(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<SubtitleQuery>,
) -> ApiResult<Response> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let video = media_file(&state, &query.path)?;
    let source = query.source.clone().unwrap_or_else(|| "embedded".into());
    let index = query.index.unwrap_or(0);
    let audio = query.audio.unwrap_or(0);
    let file = query.file.clone();
    let body = tokio::task::spawn_blocking(move || {
        let tracks = media::probe_tracks(&video)?;
        let offset = media::subtitle_sync_offset(&tracks, audio, &source, index);
        let body = media::load_subtitle_vtt(&video, &source, index, file.as_deref())?;
        Ok::<Vec<u8>, String>(media::align_webvtt(&body, offset))
    })
    .await
    .map_err(|e| ApiError::bad(e.to_string()))?
    .map_err(ApiError::bad)?;
    let body = media::shift_webvtt(&body, query.start.unwrap_or(0.0).max(0.0));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .map_err(|e| ApiError::bad(e.to_string()))
}

async fn nas_media_keyframe(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<KeyframeQuery>,
) -> ApiResult<Json<Value>> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let path = media_file(&state, &query.path)?;
    let at = query.at.unwrap_or(0.0).max(0.0);
    let start = tokio::task::spawn_blocking(move || media::keyframe_at_or_before(&path, at))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(Json(json!({ "start": start })))
}

async fn nas_media_stream(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<StreamQuery>,
) -> ApiResult<Response> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let path = media_file(&state, &query.path)?;
    let audio_index = query.audio.unwrap_or(0);
    let mut start = query.start.unwrap_or(0.0).max(0.0);
    let webos = client_is_webos(query.client.as_deref());
    let remux_resume = webos && query_flag(query.remux_resume.as_deref());
    let mode = StreamMode::parse(query.mode.as_deref());
    let probe_path = path.clone();
    let tracks = tokio::task::spawn_blocking(move || media::probe_tracks(&probe_path))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    let (audio_codec, audio_profile) = if tracks.audio_tracks.is_empty() {
        (None, String::new())
    } else {
        let (codec, profile) =
            media::audio_codec_profile_for(&tracks, audio_index).map_err(ApiError::bad)?;
        (Some(codec), profile)
    };

    // Remux con -c:v copy solo puede cortar en un fotograma clave. Un salto
    // a un segundo concreto recodifica para empezar exactamente en ese punto.
    // En webOS, remux_resume=1 vuelve a abrir el remux en el fotograma clave.
    let mut actual_start = start;
    let mode = if remux_resume && mode == StreamMode::Remux && start > 0.4 {
        let key_path = path.clone();
        let key_at = start;
        actual_start = tokio::task::spawn_blocking(move || media::keyframe_at_or_before(&key_path, key_at))
            .await
            .unwrap_or(start);
        start = actual_start;
        StreamMode::Remux
    } else if mode == StreamMode::Remux && start > 0.4 {
        StreamMode::Vaapi
    } else {
        mode
    };
    let (child, stdout, first, used, webos_log) = match mode {
        StreamMode::Remux => {
            let args = if webos {
                media::remux_args_webos(
                    &path,
                    audio_index,
                    audio_codec.as_deref().unwrap_or("aac"),
                    &audio_profile,
                    start,
                )
            } else {
                media::remux_args(
                    &path,
                    audio_index,
                    audio_codec.as_deref().unwrap_or("aac"),
                    &audio_profile,
                    start,
                )
            };
            let args = without_missing_audio(args, audio_codec.is_some());
            if webos {
                let started = start_ffmpeg_webos(&args, &query.path).await.map_err(ApiError::bad)?;
                (started.0, started.1, started.2, StreamMode::Remux, Some(started.3))
            } else {
                let started = start_ffmpeg(&args).await.map_err(ApiError::bad)?;
                (started.0, started.1, started.2, StreamMode::Remux, None)
            }
        }
        StreamMode::Software => {
            let args = if webos {
                media::software_args_webos(&path, audio_index, start)
            } else {
                media::software_args(&path, audio_index, start)
            };
            let args = without_missing_audio(args, audio_codec.is_some());
            if webos {
                let started = start_ffmpeg_webos(&args, &query.path).await.map_err(ApiError::bad)?;
                (started.0, started.1, started.2, StreamMode::Software, Some(started.3))
            } else {
                let started = start_ffmpeg(&args).await.map_err(ApiError::bad)?;
                (started.0, started.1, started.2, StreamMode::Software, None)
            }
        }
        StreamMode::Vaapi => {
            let mut started = None;
            if media::vaapi_available() {
                let args = if webos {
                    media::vaapi_args_webos(&path, audio_index, start)
                } else {
                    media::vaapi_args(&path, audio_index, start)
                };
                let args = without_missing_audio(args, audio_codec.is_some());
                if webos {
                    if let Ok(ok) = start_ffmpeg_webos(&args, &query.path).await {
                        started = Some((ok.0, ok.1, ok.2, StreamMode::Vaapi, Some(ok.3)));
                    }
                } else if let Ok(ok) = start_ffmpeg(&args).await {
                    started = Some((ok.0, ok.1, ok.2, StreamMode::Vaapi, None));
                }
            }
            if let Some(ok) = started {
                ok
            } else {
                let args = if webos {
                    media::software_args_webos(&path, audio_index, start)
                } else {
                    media::software_args(&path, audio_index, start)
                };
                let args = without_missing_audio(args, audio_codec.is_some());
                if webos {
                    let ok = start_ffmpeg_webos(&args, &query.path).await.map_err(ApiError::bad)?;
                    (ok.0, ok.1, ok.2, StreamMode::Software, Some(ok.3))
                } else {
                    let ok = start_ffmpeg(&args).await.map_err(ApiError::bad)?;
                    (ok.0, ok.1, ok.2, StreamMode::Software, None)
                }
            }
        }
    };

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Media-Mode", used.as_str());
    if webos {
        response = response.header("X-Kitsu-Actual-Start", format!("{actual_start:.3}"));
        let stream = ffmpeg_stream_webos(child, stdout, first, webos_log);
        response
            .body(Body::from_stream(stream))
            .map_err(|e| ApiError::bad(e.to_string()))
    } else {
        let stream = ffmpeg_stream(child, stdout, first);
        response
            .header(header::ACCEPT_RANGES, "none")
            .body(Body::from_stream(stream))
            .map_err(|e| ApiError::bad(e.to_string()))
    }
}

#[derive(Deserialize)]
struct PretranscodeBody {
    path: String,
    audio: Option<usize>,
}

async fn pretranscode_start(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PretranscodeBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let path = media_file(&state, &body.path).map_err(|_| ApiError::bad("No existe ese video"))?;
    let audio = body.audio.unwrap_or(0);
    let rel = body.path.clone();
    let job = tokio::task::spawn_blocking({
        let registry = state.pretranscode.clone();
        move || registry.start(path, rel, audio)
    })
    .await
    .map_err(|e| ApiError::bad(e.to_string()))?
    .map_err(ApiError::bad)?;
    Ok((StatusCode::ACCEPTED, Json(json!(job))))
}

async fn pretranscode_status(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let job = state
        .pretranscode
        .get(&id)
        .ok_or_else(|| ApiError::not_found("No existe ese trabajo"))?;
    Ok(Json(json!(job)))
}

async fn pretranscode_cancel(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    match state.pretranscode.cancel(&id) {
        Ok(job) => Ok(Json(json!(job))),
        Err(err) => Err(ApiError::not_found(&err)),
    }
}

#[derive(Deserialize)]
struct PretranscodeFileQuery {
    token: Option<String>,
}

async fn pretranscode_file(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PretranscodeFileQuery>,
) -> ApiResult<Response> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    let path = state
        .pretranscode
        .output_path(&id)
        .ok_or_else(|| ApiError::bad("El video pre-transcodificado todavía no está listo"))?;
    serve_local_file(&path, &headers, false).await
}

#[derive(Deserialize)]
struct HlsStartBody {
    path: String,
    audio: Option<usize>,
    mode: Option<String>,
    start: Option<f64>,
}

#[derive(Deserialize)]
struct HlsFileQuery {
    token: Option<String>,
}

async fn hls_start(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<HlsStartBody>,
) -> ApiResult<Json<Value>> {
    let path = media_file(&state, &body.path)?;
    let audio = body.audio.unwrap_or(0);
    let start = body.start.unwrap_or(0.0).max(0.0);
    let mode = StreamMode::parse(body.mode.as_deref());
    let transcode = mode != StreamMode::Remux || start > 0.4;
    let probe_path = path.clone();
    let tracks = tokio::task::spawn_blocking(move || media::probe_tracks(&probe_path))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .map_err(ApiError::bad)?;
    if !tracks.audio_tracks.is_empty() {
        media::audio_codec_for(&tracks, audio).map_err(ApiError::bad)?;
    }
    let video_codec = tracks
        .video
        .as_ref()
        .map(|video| video.codec.clone())
        .unwrap_or_default();
    let registry = state.hls.clone();
    let session = tokio::task::spawn_blocking(move || {
        let id = registry.start(&path, audio, start, &video_codec, transcode)?;
        if let Err(err) = registry.wait_ready(&id, Duration::from_secs(12)) {
            registry.stop(&id);
            return Err(err);
        }
        Ok(id)
    })
    .await
    .map_err(|e| ApiError::bad(e.to_string()))?
    .map_err(ApiError::bad)?;
    let token = urlencoding_token(&state.token);
    Ok(Json(json!({
        "session_id": session,
        "playlist": format!("/api/v1/stream/hls/{session}/index.m3u8?token={token}"),
    })))
}

async fn hls_stop(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Json<Value> {
    state.hls.stop(&id);
    Json(json!({ "ok": true }))
}

async fn hls_file(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path((id, file)): Path<(String, String)>,
    Query(query): Query<HlsFileQuery>,
) -> ApiResult<Response> {
    if !bearer_ok(&state.token, &headers, query.token.as_deref()) {
        return Err(ApiError::unauthorized());
    }
    if file == "index.m3u8" {
        let registry = state.hls.clone();
        let session = id.clone();
        let path = tokio::task::spawn_blocking(move || registry.playlist_path(&session))
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?
            .ok_or_else(|| ApiError::not_found("La lista HLS todavía no está lista"))?;
        let text = fs::read_to_string(&path).map_err(|e| ApiError::bad(e.to_string()))?;
        let token = query
            .token
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or(state.token.as_str());
        let body = media::rewrite_hls_playlist(&text, &urlencoding_token(token));
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
            .header(header::CACHE_CONTROL, "no-cache")
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .body(Body::from(body))
            .map_err(|e| ApiError::bad(e.to_string()));
    }
    let registry = state.hls.clone();
    let session = id.clone();
    let name = file.clone();
    let path = tokio::task::spawn_blocking(move || registry.segment_path(&session, &name))
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("No existe ese segmento HLS"))?;
    serve_hls_segment(&path, &headers).await
}

fn urlencoding_token(token: &str) -> String {
    token
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn serve_hls_segment(path: &FsPath, headers: &HeaderMap) -> ApiResult<Response> {
    let meta = fs::metadata(path).map_err(|e| ApiError::bad(e.to_string()))?;
    let size = meta.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, size));
    if headers.get(header::RANGE).is_some() && range.is_none() && size > 0 {
        let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes */{size}")).unwrap(),
        );
        return Ok(res);
    }
    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None if size == 0 => (0, 0, StatusCode::OK),
        None => (0, size - 1, StatusCode::OK),
    };
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    let length = if size == 0 { 0 } else { end - start + 1 };
    let stream = stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, io::Error>(bytes::Bytes::from(buf)),
                    (file, remaining - n as u64),
                ))
            }
            Err(err) => Some((Err(err), (file, 0))),
        }
    });
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "video/mp2t")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if status == StatusCode::PARTIAL_CONTENT {
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).unwrap(),
        );
    }
    Ok(res)
}

async fn serve_local_file(path: &FsPath, headers: &HeaderMap, download: bool) -> ApiResult<Response> {
    let meta = fs::metadata(path).map_err(|e| ApiError::bad(e.to_string()))?;
    let size = meta.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, size));
    if headers.get(header::RANGE).is_some() && range.is_none() && size > 0 {
        let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes */{size}")).unwrap(),
        );
        return Ok(res);
    }
    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None if size == 0 => (0, 0, StatusCode::OK),
        None => (0, size - 1, StatusCode::OK),
    };
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    let length = if size == 0 { 0 } else { end - start + 1 };
    let stream = stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, io::Error>(bytes::Bytes::from(buf)),
                    (file, remaining - n as u64),
                ))
            }
            Err(err) => Some((Err(err), (file, 0))),
        }
    });
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length.to_string())
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if status == StatusCode::PARTIAL_CONTENT {
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).unwrap(),
        );
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video.mp4");
    let disposition = if download {
        format!("attachment; filename=\"{filename}\"")
    } else {
        format!("inline; filename=\"{filename}\"")
    };
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(res)
}

fn media_file(state: &ServerState, rel: &str) -> ApiResult<PathBuf> {
    let path = nas_resolve(&state.nas_root, rel, true)?;
    if !path.is_file() {
        return Err(ApiError::bad("Esa ruta no es un archivo"));
    }
    Ok(path)
}

fn without_missing_audio(mut args: Vec<String>, has_audio: bool) -> Vec<String> {
    if has_audio {
        return args;
    }
    if let Some(pos) = args.windows(2).position(|pair| pair[0] == "-map" && pair[1].starts_with("0:a:")) {
        args.drain(pos..pos + 2);
    }
    args
}

async fn start_ffmpeg(
    args: &[String],
) -> Result<(tokio::process::Child, tokio::process::ChildStdout, Vec<u8>), String> {
    let mut child = tokio::process::Command::new(media::ffmpeg_bin())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        // Un MKV con decenas de adjuntos puede llenar el pipe de stderr (64 KiB)
        // y dejar ffmpeg bloqueado. Se descarta stderr para que nunca se llene.
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg no abrió la salida".to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    // El disco USB puede frenarse un momento si hay otra lectura pesada.
    // El primer fragmento espera hasta 90 s antes de abortar el arranque.
    let read = tokio::time::timeout(Duration::from_secs(90), stdout.read(&mut buf)).await;
    match read {
        Ok(Ok(0)) => {
            let status = child.wait().await.ok();
            Err(format!(
                "ffmpeg terminó sin datos{}",
                status
                    .and_then(|s| s.code())
                    .map(|code| format!(" (código {code})"))
                    .unwrap_or_default()
            ))
        }
        Ok(Ok(n)) => {
            buf.truncate(n);
            Ok((child, stdout, buf))
        }
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => {
            let _ = child.kill().await;
            Err("ffmpeg tardó demasiado en arrancar".into())
        }
    }
}

struct FfmpegStreamChild(Option<tokio::process::Child>);

impl Drop for FfmpegStreamChild {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let _ = child.start_kill();
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
    }
}

struct WebOsStreamLog {
    path: String,
    stderr: std::sync::Arc<parking_lot::Mutex<Vec<u8>>>,
    bytes: u64,
    logged: bool,
}

impl WebOsStreamLog {
    fn finish(&mut self, status: Option<std::process::ExitStatus>) {
        if self.logged {
            return;
        }
        self.logged = true;
        let tail = self.stderr.lock().clone();
        let tail = String::from_utf8_lossy(&tail);
        let code = status
            .and_then(|item| item.code())
            .map(|code| code.to_string())
            .unwrap_or_else(|| "desconocido".into());
        tracing::warn!(
            "webos stream path={} bytes={} ffmpeg_exit={} stderr_tail={}",
            self.path,
            self.bytes,
            code,
            tail.trim()
        );
    }
}

impl Drop for WebOsStreamLog {
    fn drop(&mut self) {
        self.finish(None);
    }
}

fn drain_ffmpeg_stderr(stderr: tokio::process::ChildStderr) -> std::sync::Arc<parking_lot::Mutex<Vec<u8>>> {
    let tail = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let sink = tail.clone();
    tokio::spawn(async move {
        let mut stderr = stderr;
        let mut buf = [0u8; 1024];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let mut guard = sink.lock();
                    guard.extend_from_slice(&buf[..n]);
                    if guard.len() > 2048 {
                        let extra = guard.len() - 2048;
                        guard.drain(..extra);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    tail
}

async fn start_ffmpeg_webos(
    args: &[String],
    path: &str,
) -> Result<
    (
        tokio::process::Child,
        tokio::process::ChildStdout,
        Vec<u8>,
        WebOsStreamLog,
    ),
    String,
> {
    let mut child = tokio::process::Command::new(media::ffmpeg_bin())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "ffmpeg no abrió stderr".to_string())?;
    let log = WebOsStreamLog {
        path: path.to_string(),
        stderr: drain_ffmpeg_stderr(stderr),
        bytes: 0,
        logged: false,
    };
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg no abrió la salida".to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let read = tokio::time::timeout(Duration::from_secs(90), stdout.read(&mut buf)).await;
    match read {
        Ok(Ok(0)) => {
            let status = child.wait().await.ok();
            let mut log = log;
            log.finish(status);
            Err(format!(
                "ffmpeg terminó sin datos{}",
                status
                    .and_then(|s| s.code())
                    .map(|code| format!(" (código {code})"))
                    .unwrap_or_default()
            ))
        }
        Ok(Ok(n)) => {
            buf.truncate(n);
            Ok((child, stdout, buf, log))
        }
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => {
            let _ = child.kill().await;
            Err("ffmpeg tardó demasiado en arrancar".into())
        }
    }
}

fn ffmpeg_stream_webos(
    child: tokio::process::Child,
    stdout: tokio::process::ChildStdout,
    first: Vec<u8>,
    log: Option<WebOsStreamLog>,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, io::Error>> {
    let mut log = log.unwrap_or(WebOsStreamLog {
        path: String::new(),
        stderr: std::sync::Arc::new(parking_lot::Mutex::new(Vec::new())),
        bytes: 0,
        logged: true,
    });
    log.bytes = first.len() as u64;
    stream::unfold(
        (FfmpegStreamChild(Some(child)), stdout, Some(first), log),
        |(mut child, mut stdout, first, mut log)| async move {
            if let Some(first) = first {
                return Some((Ok(bytes::Bytes::from(first)), (child, stdout, None, log)));
            }
            let mut buf = vec![0u8; 64 * 1024];
            match stdout.read(&mut buf).await {
                Ok(0) => {
                    let status = if let Some(inner) = child.0.as_mut() {
                        inner.wait().await.ok()
                    } else {
                        None
                    };
                    child.0.take();
                    log.finish(status);
                    None
                }
                Ok(n) => {
                    log.bytes += n as u64;
                    buf.truncate(n);
                    Some((Ok(bytes::Bytes::from(buf)), (child, stdout, None, log)))
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                    Some((Ok(bytes::Bytes::new()), (child, stdout, None, log)))
                }
                Err(err) => Some((Err(err), (child, stdout, None, log))),
            }
        },
    )
}

fn ffmpeg_stream(
    child: tokio::process::Child,
    stdout: tokio::process::ChildStdout,
    first: Vec<u8>,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, io::Error>> {
    stream::unfold(
        (FfmpegStreamChild(Some(child)), stdout, Some(first)),
        |(mut child, mut stdout, first)| async move {
            if let Some(first) = first {
                return Some((Ok(bytes::Bytes::from(first)), (child, stdout, None)));
            }
            let mut buf = vec![0u8; 256 * 1024];
            match stdout.read(&mut buf).await {
                Ok(0) => {
                    if let Some(inner) = child.0.as_mut() {
                        let _ = inner.wait().await;
                    }
                    child.0.take();
                    None
                }
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok(bytes::Bytes::from(buf)), (child, stdout, None)))
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                    Some((Ok(bytes::Bytes::new()), (child, stdout, None)))
                }
                Err(err) => Some((Err(err), (child, stdout, None))),
            }
        },
    )
}

async fn pair_start(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    connect: Option<ConnectInfo<SocketAddr>>,
) -> ApiResult<Json<Value>> {
    let ip = connect
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "desconocida".into());
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let started = state
        .pair
        .lock()
        .start(&ip, agent)
        .map_err(|message| ApiError::new(StatusCode::TOO_MANY_REQUESTS, message))?;
    Ok(Json(json!(started)))
}

async fn pair_poll(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<PairPollQuery>,
) -> Json<Value> {
    match state.pair.lock().poll(&query.device_id, &state.token) {
        PollResult::Pending { expires_in } => Json(json!({
            "status": "pending",
            "expires_in": expires_in
        })),
        PollResult::Approved { token } => Json(json!({
            "status": "approved",
            "token": token
        })),
        PollResult::Expired => Json(json!({
            "status": "expired",
            "expires_in": 0
        })),
    }
}

async fn pair_pending(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!({ "pending": state.pair.lock().pending() }))
}

async fn pair_approve(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PairCodeBody>,
) -> ApiResult<Json<Value>> {
    state.pair.lock().approve(&body.code).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn pair_reject(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PairCodeBody>,
) -> ApiResult<Json<Value>> {
    state.pair.lock().reject(&body.code).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn nas_upload(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<UploadQuery>,
    req: Request<Body>,
) -> ApiResult<Json<Value>> {
    let dir = nas_resolve(&state.nas_root, query.path.as_deref().unwrap_or(""), true)?;
    if !dir.is_dir() {
        return Err(ApiError::bad("El destino no es una carpeta"));
    }
    let dest_rel = query.path.clone().unwrap_or_default();
    let content_length = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut saved = Vec::new();
    let mut jobs = Vec::new();
    if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(req, &state)
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
        while let Some(mut field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?
        {
            let Some(filename) = field
                .file_name()
                .map(|s| s.to_string())
                .or_else(|| query.name.clone())
            else {
                continue;
            };
            let dest = upload_dest(&state.nas_root, &dir, &filename)?;
            let total = query.size.unwrap_or(0);
            let job = state.fs_jobs.begin_upload(&filename, &dest_rel, total);
            let job_id = job.id.clone();
            jobs.push(job_id.clone());
            match stream_field_to_disk(&state, &job_id, &dest, total, &mut field).await {
                Ok(()) => {
                    state.fs_jobs.finish_upload(&job_id, Ok(()));
                    saved.push(rel_of(&state.nas_root, &dest));
                }
                Err(err) => {
                    let _ = tokio::fs::remove_file(&dest).await;
                    state.fs_jobs.finish_upload(&job_id, Err(err.clone()));
                    return Err(ApiError::bad(err));
                }
            }
        }
    } else {
        let name = query
            .name
            .clone()
            .ok_or_else(|| ApiError::bad("Falta el nombre del archivo"))?;
        let dest = upload_dest(&state.nas_root, &dir, &name)?;
        let total = query.size.unwrap_or(content_length);
        let job = state.fs_jobs.begin_upload(&name, &dest_rel, total);
        let job_id = job.id.clone();
        jobs.push(job_id.clone());
        match stream_body_to_disk(&state, &job_id, &dest, total, req.into_body()).await {
            Ok(()) => {
                state.fs_jobs.finish_upload(&job_id, Ok(()));
                saved.push(rel_of(&state.nas_root, &dest));
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&dest).await;
                state.fs_jobs.finish_upload(&job_id, Err(err.clone()));
                return Err(ApiError::bad(err));
            }
        }
    }
    if saved.is_empty() {
        return Err(ApiError::bad("No se recibió ningún archivo"));
    }
    Ok(Json(json!({ "saved": saved, "jobs": jobs })))
}

async fn stream_field_to_disk(
    state: &ServerState,
    job_id: &str,
    dest: &FsPath,
    bytes_total: u64,
    field: &mut axum::extract::multipart::Field<'_>,
) -> Result<(), String> {
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|e| e.to_string())?;
    let mut written = 0u64;
    loop {
        if state.fs_jobs.upload_canceled(job_id) {
            return Err("Cancelado".into());
        }
        let Some(chunk) = field.chunk().await.map_err(|e| e.to_string())? else {
            break;
        };
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        written = written.saturating_add(chunk.len() as u64);
        state
            .fs_jobs
            .update_upload(job_id, written, bytes_total.max(written));
    }
    file.flush().await.map_err(|e| e.to_string())?;
    state
        .fs_jobs
        .update_upload(job_id, written, bytes_total.max(written));
    Ok(())
}

async fn stream_body_to_disk(
    state: &ServerState,
    job_id: &str,
    dest: &FsPath,
    bytes_total: u64,
    body: Body,
) -> Result<(), String> {
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|e| e.to_string())?;
    let mut written = 0u64;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        if state.fs_jobs.upload_canceled(job_id) {
            return Err("Cancelado".into());
        }
        let chunk = chunk.map_err(|e| e.to_string())?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        written = written.saturating_add(chunk.len() as u64);
        state
            .fs_jobs
            .update_upload(job_id, written, bytes_total.max(written));
    }
    file.flush().await.map_err(|e| e.to_string())?;
    state
        .fs_jobs
        .update_upload(job_id, written, bytes_total.max(written));
    Ok(())
}

fn upload_dest(root: &FsPath, dir: &FsPath, filename: &str) -> ApiResult<PathBuf> {
    let safe = FsPath::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archivo");
    if safe.is_empty() || safe == "." || safe == ".." {
        return Err(ApiError::bad("Nombre de archivo inválido"));
    }
    let dest = dir.join(safe);
    nas_resolve(root, &rel_of(root, &dest), false)
}

#[derive(Deserialize)]
struct UploadQuery {
    path: Option<String>,
    name: Option<String>,
    size: Option<u64>,
}

#[derive(Deserialize)]
struct MkdirBody {
    path: String,
}

async fn nas_mkdir(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<MkdirBody>,
) -> ApiResult<Json<Value>> {
    let path = nas_resolve(&state.nas_root, &body.path, false)?;
    fs::create_dir_all(&path).map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(Json(
        json!({ "ok": true, "path": rel_of(&state.nas_root, &path) }),
    ))
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
}

async fn nas_rename(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<RenameBody>,
) -> ApiResult<Json<Value>> {
    let from = nas_resolve(&state.nas_root, &body.from, true)?;
    let to = nas_resolve(&state.nas_root, &body.to, false)?;
    fs::rename(&from, &to).map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

async fn nas_delete(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let rel = query.path.unwrap_or_default();
    if rel.trim().is_empty() {
        return Err(ApiError::bad("No se puede borrar la raíz del NAS"));
    }
    let path = nas_resolve(&state.nas_root, &rel, true)?;
    let root = state
        .nas_root
        .canonicalize()
        .unwrap_or_else(|_| state.nas_root.clone());
    if path == root {
        return Err(ApiError::bad("No se puede borrar la raíz del NAS"));
    }
    if path.is_dir() {
        fs::remove_dir_all(&path).map_err(|e| ApiError::bad(e.to_string()))?;
    } else {
        fs::remove_file(&path).map_err(|e| ApiError::bad(e.to_string()))?;
    }
    Ok(Json(json!({ "ok": true })))
}

fn nas_root_canon(root: &FsPath) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

fn path_inside_root(root: &FsPath, path: &FsPath) -> bool {
    let root_canon = nas_root_canon(root);
    path.starts_with(&root_canon) || path.starts_with(root)
}

fn lexical_nas_path(root: &FsPath, input: &str) -> ApiResult<PathBuf> {
    let raw = input.trim();
    if raw.is_empty() || raw.contains('\0') {
        return Err(ApiError::bad("Ruta inválida"));
    }
    let candidate = if FsPath::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        nas_root_canon(root).join(raw.trim_start_matches('/'))
    };
    let mut normalized = PathBuf::new();
    for component in candidate.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(ApiError::bad("La ruta sale de la raíz del NAS"));
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if !path_inside_root(root, &normalized) {
        return Err(ApiError::bad("La ruta sale de la raíz del NAS"));
    }
    Ok(normalized)
}

fn resolve_extract_dest(
    state: &ServerState,
    archive: &FsPath,
    dest_dir: Option<&str>,
    create_subfolder: bool,
) -> ApiResult<PathBuf> {
    let requested = dest_dir.map(str::trim).filter(|value| !value.is_empty());
    let base = if let Some(dest) = requested {
        lexical_nas_path(&state.nas_root, dest)?
    } else if let Some(configured) = persist::load_config(&state.paths).default_extract_dir {
        if path_inside_root(&state.nas_root, &configured) {
            lexical_nas_path(&state.nas_root, &configured.to_string_lossy())?
        } else {
            archive
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| state.nas_root.clone())
        }
    } else {
        archive
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| state.nas_root.clone())
    };
    let dest = if create_subfolder {
        base.join(archive_folder_name(archive))
    } else {
        base
    };
    if !path_inside_root(&state.nas_root, &dest) {
        return Err(ApiError::bad("La carpeta destino sale de la raíz del NAS"));
    }
    Ok(dest)
}

#[derive(Deserialize)]
struct ExtractBody {
    path: Option<String>,
    paths: Option<Vec<String>>,
    dest_dir: Option<String>,
    password: Option<String>,
    #[serde(default)]
    save_password: bool,
    save_password_label: Option<String>,
    #[serde(default)]
    delete_after: bool,
    create_subfolder: Option<bool>,
}

async fn nas_extract(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<ExtractBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let mut paths = body.paths.clone().unwrap_or_default();
    if let Some(path) = body.path.clone().filter(|value| !value.trim().is_empty()) {
        if !paths.iter().any(|item| item == &path) {
            paths.insert(0, path);
        }
    }
    if paths.is_empty() {
        return Err(ApiError::bad("Falta el archivo a descomprimir"));
    }
    if body.save_password {
        if let Some(password) = body
            .password
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let label = body
                .save_password_label
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("Archivo");
            vault::add_password(&state.paths, label, password)
                .map_err(|e| ApiError::bad(e.to_string()))?;
        }
    }
    let mut jobs = Vec::new();
    for path in paths {
        jobs.push(enqueue_manual_extract(&state, &path, &body)?);
    }
    let first = jobs[0].clone();
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "job_id": first.job_id,
            "id": first.id,
            "path": first.path,
            "dest_dir": first.dest_dir,
            "status": first.status,
            "jobs": jobs,
        })),
    ))
}

fn enqueue_manual_extract(
    state: &ServerState,
    path: &str,
    body: &ExtractBody,
) -> ApiResult<crate::extract_queue::ExtractJobView> {
    let archive = nas_resolve(&state.nas_root, path, true)?;
    if !archive.is_file() {
        return Err(ApiError::bad("Esa ruta no es un archivo"));
    }
    let name = archive
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if !is_primary_archive(name) {
        return Err(ApiError::bad(
            "Solo se pueden descomprimir ZIP, RAR, 7z o la primera parte de un RAR",
        ));
    }
    let create_subfolder = body.create_subfolder.unwrap_or(true);
    let dest = resolve_extract_dest(state, &archive, body.dest_dir.as_deref(), create_subfolder)?;
    let rel_path = rel_of(&state.nas_root, &archive);
    let rel_dest = rel_of(&state.nas_root, &dest);
    Ok(state.extract_queue.enqueue(ExtractEnqueue {
        archive,
        dest,
        archive_path: rel_path,
        destination: rel_dest,
        source: ExtractSource::Manual,
        password: body.password.clone(),
        vault: vault::password_list(&state.paths),
        password_mode: QueuePasswordMode::Preferred,
        delete_after: body.delete_after,
        nas_root: Some(state.nas_root.clone()),
        create_subfolder,
    }))
}

#[derive(Deserialize)]
struct TransferBody {
    sources: Vec<String>,
    dest_dir: String,
    conflict: Option<String>,
}

async fn nas_copy(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<TransferBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    start_fs_job(state, "copy", body)
}

async fn nas_move(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<TransferBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    start_fs_job(state, "move", body)
}

fn start_fs_job(
    state: Arc<ServerState>,
    kind: &str,
    body: TransferBody,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if body.sources.is_empty() {
        return Err(ApiError::bad("No hay elementos para copiar o mover"));
    }
    let policy = ConflictPolicy::parse(body.conflict.as_deref()).map_err(ApiError::bad)?;
    let dest_dir = nas_resolve(&state.nas_root, &body.dest_dir, true)?;
    if !dest_dir.is_dir() {
        return Err(ApiError::bad("El destino tiene que ser una carpeta"));
    }
    let mut resolved = Vec::new();
    for source in &body.sources {
        let path = nas_resolve(&state.nas_root, source, true)?;
        if path == dest_dir || nas_fs::is_inside(&path, &dest_dir) {
            return Err(ApiError::bad(
                "No se puede copiar o mover una carpeta dentro de sí misma",
            ));
        }
        resolved.push(path);
    }
    let rel_sources: Vec<String> = resolved
        .iter()
        .map(|path| rel_of(&state.nas_root, path))
        .collect();
    let rel_dest = rel_of(&state.nas_root, &dest_dir);
    let job = state.fs_jobs.enqueue(FsJobRequest {
        operation: kind.to_string(),
        sources: resolved,
        dest_dir,
        rel_sources: rel_sources.clone(),
        destination: rel_dest.clone(),
        conflict: body.conflict.clone().unwrap_or_else(|| "rename".into()),
        policy,
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "job_id": job.job_id,
            "id": job.id,
            "kind": kind,
            "operation": kind,
            "sources": rel_sources,
            "dest_dir": rel_dest,
            "destination": rel_dest,
            "status": job.status,
        })),
    ))
}

async fn nas_fs_jobs(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.fs_jobs.snapshot()))
}

async fn nas_fs_jobs_clear(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.fs_jobs.clear_finished()))
}

async fn nas_fs_job(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let job = state
        .fs_jobs
        .get(&id)
        .ok_or_else(|| ApiError::not_found("No existe ese trabajo"))?;
    Ok(Json(json!(job)))
}

async fn nas_fs_job_cancel(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    match state.fs_jobs.cancel(&id) {
        Ok(job) => Ok(Json(json!(job))),
        Err(err) if err.contains("No existe") => Err(ApiError::not_found(&err)),
        Err(_) => {
            let job = state
                .fs_jobs
                .get(&id)
                .ok_or_else(|| ApiError::not_found("No existe ese trabajo"))?;
            Ok(Json(json!(job)))
        }
    }
}

async fn nas_extract_jobs(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.extract_queue.snapshot()))
}

async fn nas_extract_jobs_clear(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.extract_queue.clear_finished()))
}

async fn extractions_list(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.extract_queue.snapshot()))
}

async fn extractions_clear(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(json!(state.extract_queue.clear_finished()))
}

async fn extractions_cancel(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let job = state
        .extract_queue
        .cancel(&id)
        .map_err(|err| {
            if err.contains("No existe") {
                ApiError::not_found(&err)
            } else {
                ApiError::bad(&err)
            }
        })?;
    Ok(Json(json!(job)))
}

async fn cast_devices() -> Json<Value> {
    let devices = cast::discover_devices().await;
    Json(json!({ "devices": devices }))
}

#[derive(Deserialize)]
struct CastPlayBody {
    path: String,
    device_type: String,
    device_id: Option<String>,
    control_url: Option<String>,
    rendering_url: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    title: Option<String>,
    device_name: Option<String>,
}

async fn cast_play(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<CastPlayBody>,
) -> ApiResult<Json<Value>> {
    let path = nas_resolve(&state.nas_root, &body.path, true)?;
    if !path.is_file() {
        return Err(ApiError::bad("Esa ruta no es un archivo"));
    }
    let filename = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("archivo")
        .to_string();
    if !cast::is_castable_name(&filename) {
        return Err(ApiError::bad("Ese archivo no es video, audio ni imagen"));
    }
    let mime = mime_for(&path);
    let status = state
        .cast
        .play(
            rel_of(&state.nas_root, &path),
            path,
            filename,
            body.device_type.trim(),
            body.device_id,
            body.device_name,
            body.control_url,
            body.rendering_url,
            body.host,
            body.port,
            body.title,
            mime,
        )
        .await
        .map_err(ApiError::bad)?;
    Ok(Json(json!(status)))
}

#[derive(Deserialize)]
struct CastControlBody {
    action: String,
    seek: Option<f64>,
    volume: Option<u8>,
}

async fn cast_control(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<CastControlBody>,
) -> ApiResult<Json<Value>> {
    let status = state
        .cast
        .control(body.action.trim(), body.seek, body.volume)
        .await
        .map_err(ApiError::bad)?;
    Ok(Json(json!(status)))
}

async fn cast_status(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let status = state
        .cast
        .refresh_status()
        .await
        .unwrap_or_else(|_| state.cast.status_snapshot());
    Json(json!(status))
}

async fn cast_stream(
    State(state): State<Arc<ServerState>>,
    Path((cast_id, filename)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let decoded = urlencoding::decode(&filename)
        .map(|value| value.into_owned())
        .unwrap_or(filename);
    let Some(session) = state.cast.lookup_stream(&cast_id, &decoded) else {
        return Err(ApiError::not_found("La emisión ya no está disponible"));
    };
    if !session.path.is_file() {
        return Err(ApiError::not_found("El archivo ya no está en el NAS"));
    }
    serve_nas_bytes(&session.path, &headers, false, true).await
}

async fn serve_nas_bytes(
    path: &FsPath,
    headers: &HeaderMap,
    download: bool,
    dlna: bool,
) -> ApiResult<Response> {
    let meta = fs::metadata(path).map_err(|e| ApiError::bad(e.to_string()))?;
    let size = meta.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, size));
    if headers.get(header::RANGE).is_some() && range.is_none() && size > 0 {
        let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes */{size}")).unwrap(),
        );
        return Ok(res);
    }
    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None if size == 0 => (0, 0, StatusCode::OK),
        None => (0, size - 1, StatusCode::OK),
    };
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    let length = if size == 0 { 0 } else { end - start + 1 };
    let stream = stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, io::Error>(bytes::Bytes::from(buf)),
                    (file, remaining - n as u64),
                ))
            }
            Err(err) => Some((Err(err), (file, 0))),
        }
    });
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime_for(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length.to_string())
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if status == StatusCode::PARTIAL_CONTENT {
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).unwrap(),
        );
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archivo");
    let disposition = if download {
        format!("attachment; filename=\"{filename}\"")
    } else {
        format!("inline; filename=\"{filename}\"")
    };
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    if dlna {
        res.headers_mut().insert(
            "transferMode.dlna.org",
            HeaderValue::from_static("Streaming"),
        );
        res.headers_mut().insert(
            "contentFeatures.dlna.org",
            HeaderValue::from_static(
                "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000",
            ),
        );
    }
    Ok(res)
}

fn gdrive_public(paths: &StorePaths, config: &AppConfig, connected: bool, user: &str) -> Value {
    let profile = find_source_profile(config, SourceKind::GoogleDrive, None, false);
    let tokens = profile
        .as_ref()
        .and_then(|p| persist::load_drive_tokens(paths).get(&p.id.to_string()).cloned())
        .unwrap_or_default();
    json!({
        "connected": connected,
        "user": user,
        "client_id": profile.as_ref().map(|p| p.drive_client_id.as_str()).unwrap_or(""),
        "folder": profile.as_ref().map(|p| p.drive_folder.as_str()).unwrap_or(""),
        "has_client_secret": profile.as_ref().map(|p| !p.drive_client_secret.is_empty()).unwrap_or(false),
        "has_access_token": !tokens.access_token.is_empty(),
        "has_refresh_token": !tokens.refresh_token.is_empty(),
        "profile": profile.as_ref().map(profile_public),
    })
}

fn gdrive_status_value(state: &ServerState) -> Value {
    let config = persist::load_config(&state.paths);
    let live = state.live.lock();
    gdrive_public(
        &state.paths,
        &config,
        live.drive.is_some(),
        &live.drive_user,
    )
}

fn profile_public(profile: &ConnectionProfile) -> Value {
    json!({
        "id": profile.id,
        "name": profile.name,
        "source": profile.source,
        "base_url": profile.base_url,
        "auth": profile.auth.label_es(),
        "has_secret": match &profile.auth {
            AuthMode::Guest => false,
            AuthMode::Password { password, .. } => !password.is_empty(),
            AuthMode::Token { token } => !token.is_empty(),
        } || !profile.drive_client_secret.is_empty(),
        "drive_client_id": profile.drive_client_id,
        "drive_folder": profile.drive_folder,
        "has_client_secret": !profile.drive_client_secret.is_empty(),
        "kumo_library_url": profile.kumo_library_url,
        "kumo_server_code": profile.kumo_server_code,
    })
}

fn parse_provider_source(source: &str) -> Option<SourceKind> {
    match source {
        "openlist" => Some(SourceKind::OpenList),
        "google_drive" | "gdrive" => Some(SourceKind::GoogleDrive),
        "kumoyami" | "kumo" => Some(SourceKind::KumoYami),
        _ => None,
    }
}

fn last_profile_id_for(config: &AppConfig, source: SourceKind) -> Option<Uuid> {
    match source {
        SourceKind::OpenList => config.last_profile_id,
        SourceKind::GoogleDrive => config.last_drive_profile_id,
        SourceKind::KumoYami => config.last_kumo_profile_id,
    }
}

fn find_source_profile(
    config: &AppConfig,
    source: SourceKind,
    profile_id: Option<&str>,
    create_new: bool,
) -> Option<ConnectionProfile> {
    if create_new {
        return None;
    }
    if let Some(id) = profile_id.and_then(|raw| Uuid::parse_str(raw.trim()).ok()) {
        return config
            .profiles
            .iter()
            .find(|profile| profile.id == id && profile.source == source)
            .cloned();
    }
    if let Some(id) = last_profile_id_for(config, source) {
        if let Some(profile) = config
            .profiles
            .iter()
            .find(|profile| profile.id == id && profile.source == source)
        {
            return Some(profile.clone());
        }
    }
    config
        .profiles
        .iter()
        .find(|profile| profile.source == source)
        .cloned()
}

fn stored_account_user(profile: &ConnectionProfile) -> String {
    match &profile.auth {
        AuthMode::Password { username, .. } if !username.trim().is_empty() => username.clone(),
        _ => String::new(),
    }
}

fn account_label(profile: &ConnectionProfile, active: bool, active_user: &str) -> String {
    if active && !active_user.trim().is_empty() {
        return active_user.to_string();
    }
    let stored = stored_account_user(profile);
    if !stored.is_empty() {
        return stored;
    }
    if !profile.name.trim().is_empty() {
        return profile.name.clone();
    }
    if !profile.base_url.trim().is_empty() {
        return profile.base_url.clone();
    }
    profile.drive_client_id.clone()
}

fn accounts_for(
    config: &AppConfig,
    source: SourceKind,
    active: Option<Uuid>,
    active_user: &str,
    connected: bool,
) -> Vec<Value> {
    config
        .profiles
        .iter()
        .filter(|profile| profile.source == source)
        .map(|profile| {
            let is_active = active == Some(profile.id);
            let user = if is_active {
                active_user.to_string()
            } else {
                stored_account_user(profile)
            };
            json!({
                "id": profile.id,
                "name": profile.name,
                "label": account_label(profile, is_active, active_user),
                "user": user,
                "base_url": profile.base_url,
                "connected": is_active && connected,
                "active": is_active,
            })
        })
        .collect()
}

fn providers_status_value(state: &ServerState) -> Value {
    let config = persist::load_config(&state.paths);
    let live = state.live.lock();
    let openlist_profile = find_source_profile(&config, SourceKind::OpenList, None, false).map(|profile| profile_public(&profile));
    let openlist_accounts = accounts_for(
        &config,
        SourceKind::OpenList,
        live.openlist_profile,
        &live.openlist_user,
        live.openlist.is_some(),
    );
    let mut google_drive = gdrive_public(
        &state.paths,
        &config,
        live.drive.is_some(),
        &live.drive_user,
    );
    google_drive["accounts"] = json!(accounts_for(
        &config,
        SourceKind::GoogleDrive,
        live.drive_profile,
        &live.drive_user,
        live.drive.is_some(),
    ));
    let mut kumoyami = kumo_public(
        &state.paths,
        &config,
        live.kumo.is_some(),
        &live.kumo_user,
    );
    kumoyami["accounts"] = json!(accounts_for(
        &config,
        SourceKind::KumoYami,
        live.kumo_profile,
        &live.kumo_user,
        live.kumo.is_some(),
    ));
    json!({
        "openlist": {
            "connected": live.openlist.is_some(),
            "user": live.openlist_user,
            "base_url": openlist_profile.as_ref().and_then(|p| p["base_url"].as_str()).unwrap_or(""),
            "profile": openlist_profile,
            "accounts": openlist_accounts,
        },
        "google_drive": google_drive,
        "kumoyami": kumoyami,
    })
}

async fn providers_status(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(providers_status_value(&state))
}

async fn activate_profile(state: &ServerState, profile: &ConnectionProfile) -> ApiResult<()> {
    let mut config = persist::load_config(&state.paths);
    match profile.source {
        SourceKind::OpenList => {
            let ready = connect_and_load_openlist(&profile.base_url, profile.auth.clone())
                .await
                .map_err(ApiError::bad)?;
            config.last_profile_id = Some(profile.id);
            persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
            let mut live = state.live.lock();
            live.openlist = Some(ready.client);
            live.openlist_user = ready.user_label;
            live.openlist_profile = Some(profile.id);
        }
        SourceKind::GoogleDrive => {
            let tokens = persist::load_drive_tokens(&state.paths)
                .get(&profile.id.to_string())
                .cloned()
                .unwrap_or_default();
            if tokens.access_token.is_empty() && tokens.refresh_token.is_empty() {
                return Err(ApiError::bad("Esta cuenta de Google Drive no tiene sesión"));
            }
            let ready = connect_and_load_drive(
                profile,
                tokens,
                state.drive_endpoints(),
                Some(state.paths.clone()),
            )
            .await
            .map_err(ApiError::bad)?;
            config.last_drive_profile_id = Some(profile.id);
            persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
            state.manager.set_active_drive_profile(Some(profile.id));
            let mut live = state.live.lock();
            live.drive = Some(ready.client);
            live.drive_user = ready.user_label;
            live.drive_profile = Some(profile.id);
        }
        SourceKind::KumoYami => {
            let stored = persist::load_kumo_tokens(&state.paths)
                .get(&profile.id.to_string())
                .cloned()
                .unwrap_or_default();
            let ready = connect_and_load_kumo(profile, stored, &state.kumo_endpoints())
                .await
                .map_err(ApiError::bad)?;
            config.last_kumo_profile_id = Some(profile.id);
            persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
            state.manager.set_active_kumo_profile(Some(profile.id));
            apply_kumo_ready(state, &ready, profile.id);
        }
    }
    Ok(())
}

async fn provider_account_activate(
    State(state): State<Arc<ServerState>>,
    Path((source, id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let kind = parse_provider_source(&source).ok_or_else(|| ApiError::bad("Proveedor desconocido"))?;
    let profile_id = Uuid::parse_str(&id).map_err(|_| ApiError::bad("Cuenta desconocida"))?;
    let config = persist::load_config(&state.paths);
    let profile = config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id && profile.source == kind)
        .cloned()
        .ok_or_else(|| ApiError::not_found("No existe esa cuenta"))?;
    activate_profile(&state, &profile).await?;
    Ok(Json(providers_status_value(&state)))
}

async fn provider_account_delete(
    State(state): State<Arc<ServerState>>,
    Path((source, id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let kind = parse_provider_source(&source).ok_or_else(|| ApiError::bad("Proveedor desconocido"))?;
    let profile_id = Uuid::parse_str(&id).map_err(|_| ApiError::bad("Cuenta desconocida"))?;
    let mut config = persist::load_config(&state.paths);
    let existed = config
        .profiles
        .iter()
        .any(|profile| profile.id == profile_id && profile.source == kind);
    if !existed {
        return Err(ApiError::not_found("No existe esa cuenta"));
    }
    config
        .profiles
        .retain(|profile| !(profile.id == profile_id && profile.source == kind));
    match kind {
        SourceKind::GoogleDrive => {
            let mut tokens = persist::load_drive_tokens(&state.paths);
            tokens.remove(&profile_id.to_string());
            persist::save_drive_tokens(&state.paths, &tokens).map_err(|e| ApiError::bad(e.to_string()))?;
            if config.last_drive_profile_id == Some(profile_id) {
                config.last_drive_profile_id = config
                    .profiles
                    .iter()
                    .find(|profile| profile.source == SourceKind::GoogleDrive)
                    .map(|profile| profile.id);
            }
        }
        SourceKind::KumoYami => {
            let _ = persist::save_kumo_token(&state.paths, &profile_id.to_string(), "");
            if config.last_kumo_profile_id == Some(profile_id) {
                config.last_kumo_profile_id = config
                    .profiles
                    .iter()
                    .find(|profile| profile.source == SourceKind::KumoYami)
                    .map(|profile| profile.id);
            }
        }
        SourceKind::OpenList => {
            if config.last_profile_id == Some(profile_id) {
                config.last_profile_id = config
                    .profiles
                    .iter()
                    .find(|profile| profile.source == SourceKind::OpenList)
                    .map(|profile| profile.id);
            }
        }
    }
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    let was_live = {
        let live = state.live.lock();
        match kind {
            SourceKind::OpenList => live.openlist_profile == Some(profile_id),
            SourceKind::GoogleDrive => live.drive_profile == Some(profile_id),
            SourceKind::KumoYami => live.kumo_profile == Some(profile_id),
        }
    };
    if was_live {
        {
            let mut live = state.live.lock();
            match kind {
                SourceKind::OpenList => {
                    live.openlist = None;
                    live.openlist_user.clear();
                    live.openlist_profile = None;
                }
                SourceKind::GoogleDrive => {
                    live.drive = None;
                    live.drive_user.clear();
                    live.drive_profile = None;
                    state.manager.set_active_drive_profile(None);
                }
                SourceKind::KumoYami => {
                    live.kumo = None;
                    live.kumo_user.clear();
                    live.kumo_profile = None;
                    state.manager.set_active_kumo_profile(None);
                }
            }
        }
        if let Some(next) = config
            .profiles
            .iter()
            .find(|profile| profile.source == kind)
            .cloned()
        {
            let _ = activate_profile(&state, &next).await;
        }
    }
    Ok(Json(providers_status_value(&state)))
}

fn upsert_profile(config: &mut AppConfig, profile: ConnectionProfile) {
    if let Some(existing) = config.profiles.iter_mut().find(|p| p.id == profile.id) {
        *existing = profile;
    } else {
        config.profiles.push(profile);
    }
}

#[derive(Deserialize)]
struct ConnectBody {
    base_url: Option<String>,
    username: Option<String>,
    password: Option<String>,
    token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    library_url: Option<String>,
    server_code: Option<String>,
    name: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

#[derive(Deserialize)]
struct DriveImportBody {
    json: Option<String>,
    folder: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

#[derive(Deserialize)]
struct DriveOAuthStartBody {
    client_id: Option<String>,
    client_secret: Option<String>,
    redirect_uri: Option<String>,
    folder: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

#[derive(Deserialize)]
struct DriveOAuthExchangeBody {
    code: Option<String>,
    redirect_url: Option<String>,
}

#[derive(Deserialize)]
struct KumoPatreonStartBody {
    base_url: Option<String>,
    library_url: Option<String>,
    server_code: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

#[derive(Deserialize)]
struct KumoPatreonExchangeBody {
    redirect_url: Option<String>,
    url: Option<String>,
    code: Option<String>,
    token: Option<String>,
}

#[derive(Deserialize)]
struct KumoCallbackQuery {
    code: Option<String>,
    token: Option<String>,
    access_token: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct KumoSaveBody {
    base_url: Option<String>,
    library_url: Option<String>,
    server_code: Option<String>,
    token: Option<String>,
    username: Option<String>,
    password: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

#[derive(Deserialize)]
struct DriveCallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct DriveSaveBody {
    client_id: Option<String>,
    client_secret: Option<String>,
    folder: Option<String>,
    profile_id: Option<String>,
    create_new: Option<bool>,
}

async fn gdrive_status(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(gdrive_status_value(&state))
}

async fn gdrive_import_json(
    State(state): State<Arc<ServerState>>,
    req: Request<Body>,
) -> ApiResult<Json<Value>> {
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let (text, folder, profile_id, create_new) = if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(req, &state)
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
        let mut text = String::new();
        let mut folder = None;
        let mut profile_id = None;
        let mut create_new = false;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?
        {
            let name = field.name().unwrap_or("").to_string();
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?;
            if name == "folder" {
                folder = Some(String::from_utf8_lossy(&bytes).to_string());
            } else if name == "profile_id" {
                profile_id = Some(String::from_utf8_lossy(&bytes).to_string());
            } else if name == "create_new" {
                create_new = String::from_utf8_lossy(&bytes).trim() == "true";
            } else if text.is_empty() {
                text = String::from_utf8_lossy(&bytes).to_string();
            }
        }
        (text, folder, profile_id, create_new)
    } else {
        let bytes = axum::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
        let raw = String::from_utf8_lossy(&bytes).to_string();
        if let Ok(body) = serde_json::from_str::<DriveImportBody>(&raw) {
            let profile_id = body.profile_id.clone();
            let create_new = body.create_new.unwrap_or(false);
            if let Some(json) = body.json.filter(|s| !s.trim().is_empty()) {
                (json, body.folder, profile_id, create_new)
            } else {
                (raw, body.folder, profile_id, create_new)
            }
        } else {
            (raw, None, None, false)
        }
    };
    if text.trim().is_empty() {
        return Err(ApiError::bad("Falta el JSON de Google Drive"));
    }
    let mut imported = parse_drive_import_json(&text).map_err(|e| ApiError::bad(e.to_string()))?;
    if let Some(folder) = folder.filter(|s| !s.trim().is_empty()) {
        imported.folder = folder;
    }
    save_imported_drive(&state, imported, profile_id.as_deref(), create_new).await?;
    Ok(Json(gdrive_status_value(&state)))
}

async fn save_imported_drive(
    state: &ServerState,
    imported: ImportedDriveAuth,
    profile_id: Option<&str>,
    create_new: bool,
) -> ApiResult<()> {
    let mut config = persist::load_config(&state.paths);
    let existing = find_source_profile(&config, SourceKind::GoogleDrive, profile_id, create_new);
    let client_secret = if imported.client_secret.is_empty() {
        existing
            .as_ref()
            .map(|p| p.drive_client_secret.clone())
            .unwrap_or_default()
    } else {
        imported.client_secret.clone()
    };
    let mut profile = ConnectionProfile::new_drive(
        existing
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Google Drive".into()),
        imported.client_id.clone(),
        client_secret,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
        if imported.redirect_uris.is_empty() {
            profile.drive_redirect_uris = existing.drive_redirect_uris;
        } else {
            profile.drive_redirect_uris = imported.redirect_uris.clone();
        }
        profile.drive_folder = if imported.folder.is_empty() {
            existing.drive_folder
        } else {
            imported.folder.clone()
        };
    } else {
        profile.drive_redirect_uris = imported.redirect_uris.clone();
        profile.drive_folder = imported.folder.clone();
    }
    if !imported.access_token.is_empty() || !imported.refresh_token.is_empty() {
        let tokens = TokenSet {
            access_token: imported.access_token.clone(),
            refresh_token: imported.refresh_token.clone(),
            expires_at: if imported.expires_at == 0 {
                u64::MAX / 4
            } else {
                imported.expires_at
            },
            token_type: "Bearer".into(),
        };
        persist::save_drive_token(&state.paths, &profile.id.to_string(), &tokens)
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    config.last_drive_profile_id = Some(profile.id);
    let profile_id = profile.id;
    upsert_profile(&mut config, profile.clone());
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_drive_profile(Some(profile_id));
    let tokens = persist::load_drive_tokens(&state.paths)
        .get(&profile_id.to_string())
        .cloned()
        .unwrap_or_default();
    if !tokens.access_token.is_empty() || !tokens.refresh_token.is_empty() {
        if let Ok(ready) = connect_and_load_drive(
            &profile,
            tokens,
            state.drive_endpoints(),
            Some(state.paths.clone()),
        )
        .await
        {
            let mut live = state.live.lock();
            live.drive = Some(ready.client);
            live.drive_user = ready.user_label;
            live.drive_profile = Some(profile_id);
        }
    }
    Ok(())
}

async fn gdrive_oauth_start(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<DriveOAuthStartBody>,
) -> ApiResult<Json<Value>> {
    let profile = save_drive_fields(
        &state,
        body.client_id,
        body.client_secret,
        body.folder,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    )?
    .ok_or_else(|| ApiError::bad("Importa o guarda el Client ID de Google Drive"))?;
    if profile.drive_client_id.trim().is_empty() {
        return Err(ApiError::bad("Falta el Client ID de Google Drive"));
    }
    let endpoints = state.drive_endpoints();
    let redirect_uri = choose_drive_redirect(
        &state,
        body.redirect_uri.as_deref(),
        &profile.drive_redirect_uris,
    );
    let (verifier, challenge) = pkce_pair();
    let oauth_state = random_state();
    let cfg = OAuthClientConfig {
        client_id: profile.drive_client_id.clone(),
        client_secret: profile.drive_client_secret.clone(),
        auth_url: endpoints.auth_url,
        token_url: endpoints.token_url,
    };
    let auth_url = authorization_url(&cfg, &redirect_uri, &challenge, &oauth_state);
    *state.drive_oauth.lock() = Some(PendingDriveOAuth {
        state: oauth_state,
        verifier,
        redirect_uri: redirect_uri.clone(),
    });
    Ok(Json(json!({
        "auth_url": auth_url,
        "redirect_uri": redirect_uri,
        "google_drive": gdrive_status_value(&state),
    })))
}

async fn gdrive_oauth_exchange(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<DriveOAuthExchangeBody>,
) -> ApiResult<Json<Value>> {
    let raw = body
        .redirect_url
        .or(body.code)
        .unwrap_or_default();
    finish_drive_oauth(&state, &raw, None).await?;
    Ok(Json(gdrive_status_value(&state)))
}

async fn gdrive_oauth_callback(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<DriveCallbackQuery>,
) -> Response {
    if let Some(error) = query.error.filter(|s| !s.is_empty()) {
        return drive_callback_page(
            StatusCode::BAD_REQUEST,
            &format!("Google no completó la autorización: {error}"),
        );
    }
    let Some(code) = query.code.filter(|s| !s.is_empty()) else {
        return drive_callback_page(StatusCode::BAD_REQUEST, "No se recibió el código de autorización");
    };
    match finish_drive_oauth(&state, &code, query.state.as_deref()).await {
        Ok(()) => drive_callback_page(
            StatusCode::OK,
            "Autorización recibida. Ya puedes volver a Descargas.",
        ),
        Err(err) => drive_callback_page(err.status, &err.message),
    }
}

fn drive_callback_page(status: StatusCode, message: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html><html lang=\"es\"><body><h1>Google Drive</h1><p>{}</p></body></html>",
        html_escape(message)
    );
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn finish_drive_oauth(
    state: &ServerState,
    raw: &str,
    callback_state: Option<&str>,
) -> ApiResult<()> {
    let (code, returned_state) = extract_oauth_code(raw).map_err(|e| ApiError::bad(e.to_string()))?;
    let pending = state
        .drive_oauth
        .lock()
        .clone()
        .ok_or_else(|| ApiError::bad("Primero pulsa Conectar con Google Drive"))?;
    let state_value = callback_state
        .map(str::to_string)
        .or(returned_state)
        .unwrap_or_default();
    if !state_value.is_empty() && state_value != pending.state {
        return Err(ApiError::bad("El estado OAuth no coincide"));
    }
    let config = persist::load_config(&state.paths);
    let profile = find_source_profile(&config, SourceKind::GoogleDrive, None, false)
        .ok_or_else(|| ApiError::bad("No hay perfil de Google Drive"))?;
    let endpoints = state.drive_endpoints();
    let cfg = OAuthClientConfig {
        client_id: profile.drive_client_id.clone(),
        client_secret: profile.drive_client_secret.clone(),
        auth_url: endpoints.auth_url,
        token_url: endpoints.token_url,
    };
    let http = reqwest::Client::new();
    let tokens = exchange_code(&http, &cfg, &code, &pending.redirect_uri, &pending.verifier)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    persist::save_drive_token(&state.paths, &profile.id.to_string(), &tokens)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    *state.drive_oauth.lock() = None;
    let ready = connect_and_load_drive(
        &profile,
        tokens,
        state.drive_endpoints(),
        Some(state.paths.clone()),
    )
    .await
    .map_err(ApiError::bad)?;
    state.manager.set_active_drive_profile(Some(profile.id));
    let mut live = state.live.lock();
    live.drive = Some(ready.client);
    live.drive_user = ready.user_label;
    live.drive_profile = Some(profile.id);
    Ok(())
}

async fn gdrive_test(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<DriveSaveBody>,
) -> ApiResult<Json<Value>> {
    let profile = save_drive_fields(
        &state,
        body.client_id,
        body.client_secret,
        body.folder,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    )?
    .ok_or_else(|| ApiError::bad("No hay credenciales de Google Drive"))?;
    let tokens = persist::load_drive_tokens(&state.paths)
        .get(&profile.id.to_string())
        .cloned()
        .unwrap_or_default();
    if tokens.access_token.is_empty() && tokens.refresh_token.is_empty() {
        return Err(ApiError::bad(
            "Google Drive todavía no tiene una sesión. Conecta con Google o importa un JSON con refresh_token.",
        ));
    }
    let ready = connect_and_load_drive(
        &profile,
        tokens,
        state.drive_endpoints(),
        Some(state.paths.clone()),
    )
    .await
    .map_err(ApiError::bad)?;
    {
        let mut live = state.live.lock();
        live.drive = Some(ready.client);
        live.drive_user = ready.user_label;
        live.drive_profile = Some(profile.id);
    }
    Ok(Json(gdrive_status_value(&state)))
}

async fn gdrive_disconnect(State(state): State<Arc<ServerState>>) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    let target = find_source_profile(&config, SourceKind::GoogleDrive, None, false).map(|profile| profile.id);
    if let Some(profile) = config
        .profiles
        .iter_mut()
        .find(|p| Some(p.id) == target)
    {
        let key = profile.id.to_string();
        profile.drive_client_id.clear();
        profile.drive_client_secret.clear();
        profile.drive_redirect_uris.clear();
        profile.drive_folder.clear();
        let mut tokens = persist::load_drive_tokens(&state.paths);
        tokens.remove(&key);
        persist::save_drive_tokens(&state.paths, &tokens).map_err(|e| ApiError::bad(e.to_string()))?;
    }
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_drive_profile(None);
    *state.drive_oauth.lock() = None;
    {
        let mut live = state.live.lock();
        live.drive = None;
        live.drive_user.clear();
        live.drive_profile = None;
    }
    Ok(Json(gdrive_status_value(&state)))
}

fn save_drive_fields(
    state: &ServerState,
    client_id: Option<String>,
    client_secret: Option<String>,
    folder: Option<String>,
    profile_id: Option<&str>,
    create_new: bool,
) -> ApiResult<Option<ConnectionProfile>> {
    let mut config = persist::load_config(&state.paths);
    let existing = find_source_profile(&config, SourceKind::GoogleDrive, profile_id, create_new);
    let id = client_id
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.drive_client_id.clone()))
        .unwrap_or_default();
    let secret = client_secret
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.drive_client_secret.clone()))
        .unwrap_or_default();
    if id.is_empty() && existing.is_none() {
        return Ok(None);
    }
    let mut profile = ConnectionProfile::new_drive(
        existing
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Google Drive".into()),
        id,
        secret,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
        profile.drive_redirect_uris = existing.drive_redirect_uris;
        profile.drive_folder = existing.drive_folder;
    }
    if let Some(folder) = folder {
        profile.drive_folder = folder.trim().to_string();
    }
    config.last_drive_profile_id = Some(profile.id);
    let saved = profile.clone();
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    Ok(Some(saved))
}

fn choose_drive_redirect(state: &ServerState, requested: Option<&str>, stored: &[String]) -> String {
    if let Some(requested) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return requested.to_string();
    }
    if let Some(callback) = stored
        .iter()
        .find(|uri| uri.contains("/api/v1/gdrive/oauth/callback"))
    {
        return callback.clone();
    }
    let loopback = stored.iter().any(|uri| {
        uri.starts_with("http://127.0.0.1") || uri.starts_with("http://localhost")
    });
    if !loopback
        && stored
            .iter()
            .any(|uri| uri == "urn:ietf:wg:oauth:2.0:oob")
    {
        return "urn:ietf:wg:oauth:2.0:oob".into();
    }
    let port = state.cast.listen_port();
    let port = if port == 0 { 8090 } else { port };
    format!("http://127.0.0.1:{port}")
}

async fn ensure_drive(state: &ServerState) -> ApiResult<DriveClient> {
    if let Some(client) = state.live.lock().drive.clone() {
        return Ok(client);
    }
    let config = persist::load_config(&state.paths);
    let profile = find_source_profile(&config, SourceKind::GoogleDrive, None, false)
        .ok_or_else(|| ApiError::bad("Google Drive no está conectado"))?;
    let tokens = persist::load_drive_tokens(&state.paths)
        .get(&profile.id.to_string())
        .cloned()
        .unwrap_or_default();
    if tokens.access_token.is_empty() && tokens.refresh_token.is_empty() {
        return Err(ApiError::bad("Google Drive no está conectado"));
    }
    let ready = connect_and_load_drive(
        &profile,
        tokens,
        state.drive_endpoints(),
        Some(state.paths.clone()),
    )
    .await
    .map_err(ApiError::bad)?;
    let client = ready.client.clone();
    let mut live = state.live.lock();
    live.drive = Some(ready.client);
    live.drive_user = ready.user_label;
    live.drive_profile = Some(profile.id);
    Ok(client)
}

async fn provider_connect(
    State(state): State<Arc<ServerState>>,
    Path(source): Path<String>,
    Json(body): Json<ConnectBody>,
) -> ApiResult<Json<Value>> {
    match source.as_str() {
        "openlist" => connect_openlist(&state, body).await,
        "google_drive" | "gdrive" => connect_drive(&state, body).await,
        "kumoyami" | "kumo" => connect_kumo(&state, body).await,
        _ => Err(ApiError::bad("Proveedor desconocido")),
    }
}

async fn connect_openlist(state: &ServerState, body: ConnectBody) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    if body.base_url.as_deref() == Some("") {
        config.profiles.retain(|profile| profile.source != SourceKind::OpenList);
        persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
        state.manager.set_profiles(config.profiles.clone());
        let mut live = state.live.lock();
        live.openlist = None;
        live.openlist_user.clear();
        live.openlist_profile = None;
        return Ok(Json(json!({ "ok": true })));
    }
    let existing = find_source_profile(
        &config,
        SourceKind::OpenList,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    );
    let url = body
        .base_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|profile| profile.base_url.clone()))
        .ok_or_else(|| ApiError::bad("Falta la URL de OpenList"))?;
    let username = body.username.unwrap_or_default();
    let password = body.password.unwrap_or_default();
    let token = body.token.unwrap_or_default();
    let auth = if !token.is_empty() {
        AuthMode::Token { token }
    } else if !username.is_empty() {
        AuthMode::Password {
            username,
            password,
            otp_code: String::new(),
        }
    } else if !password.is_empty() {
        AuthMode::Token { token: password }
    } else {
        AuthMode::Guest
    };
    let ready = connect_and_load_openlist(&url, auth.clone())
        .await
        .map_err(ApiError::bad)?;
    let mut profile = ConnectionProfile::new(
        body.name
            .filter(|name| !name.trim().is_empty())
            .or_else(|| existing.as_ref().map(|profile| profile.name.clone()))
            .unwrap_or_else(|| "OpenList".into()),
        url,
        auth,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
    }
    config.last_profile_id = Some(profile.id);
    let profile_id = profile.id;
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    {
        let mut live = state.live.lock();
        live.openlist = Some(ready.client);
        live.openlist_user = ready.user_label.clone();
        live.openlist_profile = Some(profile_id);
    }
    Ok(Json(json!({ "ok": true, "user": ready.user_label })))
}

async fn connect_drive(state: &ServerState, body: ConnectBody) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    let existing = find_source_profile(
        &config,
        SourceKind::GoogleDrive,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    );
    let client_id = body
        .client_id
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.drive_client_id.clone()))
        .unwrap_or_default();
    let client_secret = body
        .client_secret
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.drive_client_secret.clone()))
        .unwrap_or_default();
    let mut profile = ConnectionProfile::new_drive(
        body.name
            .filter(|name| !name.trim().is_empty())
            .or_else(|| existing.as_ref().map(|profile| profile.name.clone()))
            .unwrap_or_else(|| "Google Drive".into()),
        client_id,
        client_secret,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
        profile.drive_redirect_uris = existing.drive_redirect_uris;
        profile.drive_folder = existing.drive_folder;
    }
    let mut tokens = persist::load_drive_tokens(&state.paths)
        .get(&profile.id.to_string())
        .cloned()
        .unwrap_or_default();
    if let Some(access) = body.access_token.filter(|s| !s.trim().is_empty()) {
        tokens.access_token = access;
        tokens.expires_at = u64::MAX / 4;
    }
    if let Some(refresh) = body.refresh_token.filter(|s| !s.trim().is_empty()) {
        tokens.refresh_token = refresh;
    }
    persist::save_drive_token(&state.paths, &profile.id.to_string(), &tokens)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let ready = connect_and_load_drive(
        &profile,
        tokens,
        state.drive_endpoints(),
        Some(state.paths.clone()),
    )
    .await
    .map_err(ApiError::bad)?;
    config.last_drive_profile_id = Some(profile.id);
    let profile_id = profile.id;
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_drive_profile(Some(profile_id));
    {
        let mut live = state.live.lock();
        live.drive = Some(ready.client);
        live.drive_user = ready.user_label.clone();
        live.drive_profile = Some(profile_id);
    }
    Ok(Json(json!({ "ok": true, "user": ready.user_label })))
}

async fn connect_kumo(state: &ServerState, body: ConnectBody) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    let existing = find_source_profile(
        &config,
        SourceKind::KumoYami,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    );
    let url = body
        .base_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.base_url.clone()))
        .unwrap_or_default();
    let username = body.username.unwrap_or_default();
    let password = body.password.unwrap_or_default();
    let token = body.token.unwrap_or_default();
    let auth = if !token.is_empty() {
        AuthMode::Token { token }
    } else if !username.is_empty() {
        AuthMode::Password {
            username,
            password,
            otp_code: String::new(),
        }
    } else if !password.is_empty() {
        AuthMode::Token { token: password }
    } else {
        existing
            .as_ref()
            .map(|p| p.auth.clone())
            .unwrap_or(AuthMode::Guest)
    };
    let mut profile = ConnectionProfile::new_kumo(
        body.name
            .filter(|name| !name.trim().is_empty())
            .or_else(|| existing.as_ref().map(|profile| profile.name.clone()))
            .unwrap_or_else(|| "KumoYami".into()),
        url,
        body.library_url.unwrap_or_default(),
        body.server_code.unwrap_or_default(),
        auth,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
        if profile.base_url.is_empty() {
            profile.base_url = existing.base_url;
        }
    }
    let stored = persist::load_kumo_tokens(&state.paths)
        .get(&profile.id.to_string())
        .cloned()
        .unwrap_or_default();
    let ready = connect_and_load_kumo(&profile, stored, &state.kumo_endpoints())
        .await
        .map_err(ApiError::bad)?;
    if !ready.token.is_empty() {
        let _ = persist::save_kumo_token(&state.paths, &profile.id.to_string(), &ready.token);
    }
    config.last_kumo_profile_id = Some(profile.id);
    let profile_id = profile.id;
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_kumo_profile(Some(profile_id));
    apply_kumo_ready(state, &ready, profile_id);
    Ok(Json(json!({ "ok": true, "user": ready.user_label })))
}

fn apply_kumo_ready(state: &ServerState, ready: &crate::sessions::KumoReady, profile_id: Uuid) {
    let mut live = state.live.lock();
    live.kumo = Some(ready.client.clone());
    live.kumo_user = ready.user_label.clone();
    live.kumo_profile = Some(profile_id);
}

fn kumo_public(
    paths: &StorePaths,
    config: &AppConfig,
    connected: bool,
    user: &str,
) -> Value {
    let profile = find_source_profile(config, SourceKind::KumoYami, None, false);
    let tokens = persist::load_kumo_tokens(paths);
    let has_token = profile
        .as_ref()
        .map(|p| {
            tokens
                .get(&p.id.to_string())
                .map(|t| !t.is_empty())
                .unwrap_or(false)
                || matches!(&p.auth, AuthMode::Token { token } if !token.is_empty())
        })
        .unwrap_or(false);
    json!({
        "connected": connected,
        "user": user,
        "base_url": profile.as_ref().map(|p| p.base_url.as_str()).unwrap_or(""),
        "library_url": profile.as_ref().map(|p| p.kumo_library_url.as_str()).unwrap_or(""),
        "server_code": profile.as_ref().map(|p| p.kumo_server_code.as_str()).unwrap_or(""),
        "has_token": has_token,
        "profile": profile.as_ref().map(profile_public),
    })
}

fn kumo_status_value(state: &ServerState) -> Value {
    let config = persist::load_config(&state.paths);
    let live = state.live.lock();
    let mut value = kumo_public(
        &state.paths,
        &config,
        live.kumo.is_some(),
        &live.kumo_user,
    );
    drop(live);
    if let Some(pending) = state.kumo_patreon.lock().clone() {
        value["pending"] = json!(true);
        value["user_code"] = json!(pending.user_code);
        value["auth_url"] = json!(pending.auth_url);
        value["verification_uri"] = json!(pending.verification_uri);
        value["state"] = json!(pending.state);
    } else {
        value["pending"] = json!(false);
    }
    value
}

async fn save_kumo_fields(
    state: &ServerState,
    base_url: Option<String>,
    library_url: Option<String>,
    server_code: Option<String>,
    profile_id: Option<&str>,
    create_new: bool,
) -> ApiResult<ConnectionProfile> {
    let mut config = persist::load_config(&state.paths);
    let existing = find_source_profile(&config, SourceKind::KumoYami, profile_id, create_new);
    let mut url = base_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.base_url.clone()))
        .unwrap_or_default();
    let mut library = library_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.kumo_library_url.clone()))
        .unwrap_or_default();
    let code = server_code
        .filter(|s| !s.trim().is_empty())
        .or_else(|| existing.as_ref().map(|p| p.kumo_server_code.clone()))
        .unwrap_or_default();
    if url.trim().is_empty() && !code.trim().is_empty() {
        let resolved = lookup_directory(&code, &state.kumo_endpoints())
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
        url = resolved.files_url;
        if library.trim().is_empty() {
            library = resolved.library_url;
        }
    }
    if url.trim().is_empty() {
        return Err(ApiError::bad(
            "Pega la URL de KumoYami o resuelve el código del servidor",
        ));
    }
    if library.trim().is_empty() {
        library = url.clone();
    }
    let auth = existing
        .as_ref()
        .map(|p| p.auth.clone())
        .unwrap_or(AuthMode::Guest);
    let mut profile = ConnectionProfile::new_kumo(
        existing
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "KumoYami".into()),
        url,
        library,
        code,
        auth,
    );
    if let Some(existing) = existing {
        profile.id = existing.id;
    }
    config.last_kumo_profile_id = Some(profile.id);
    let saved = profile.clone();
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    Ok(saved)
}

fn kumo_callback_uri(state: &ServerState) -> String {
    let port = state.cast.listen_port();
    let port = if port == 0 { 8090 } else { port };
    format!("http://127.0.0.1:{port}/api/v1/kumoyami/patreon/callback")
}

async fn kumo_resolve(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<KumoSaveBody>,
) -> ApiResult<Json<Value>> {
    let code = body
        .server_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad("Escribe el código del servidor"))?
        .to_string();
    let resolved = lookup_directory(&code, &state.kumo_endpoints())
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let profile = save_kumo_fields(
        &state,
        Some(resolved.files_url.clone()),
        Some(if resolved.library_url.is_empty() {
            resolved.files_url.clone()
        } else {
            resolved.library_url.clone()
        }),
        Some(code),
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    )
    .await?;
    Ok(Json(json!({
        "name": resolved.name,
        "files_url": profile.base_url,
        "library_url": profile.kumo_library_url,
        "kumoyami": kumo_status_value(&state),
    })))
}

async fn kumo_patreon_start(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<KumoPatreonStartBody>,
) -> ApiResult<Json<Value>> {
    let profile = save_kumo_fields(
        &state,
        body.base_url,
        body.library_url,
        body.server_code,
        body.profile_id.as_deref(),
        body.create_new.unwrap_or(false),
    )
    .await?;
    let client = KumoClient::new(&profile.base_url, &profile.kumo_library_url, "")
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let info = client.info().await.map_err(|e| ApiError::bad(e.to_string()))?;
    if !info.device && !info.patreon {
        return Err(ApiError::bad(
            "Este servidor KumoYami no ofrece inicio de sesión por dispositivo o Patreon",
        ));
    }
    let start = client
        .start_device_login()
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let auth_url = if start.verification_uri_complete.is_empty() {
        start.verification_uri.clone()
    } else {
        start.verification_uri_complete.clone()
    };
    let oauth_state = random_state();
    let pending = PendingKumoPatreon {
        state: oauth_state.clone(),
        device_code: start.device_code.clone(),
        user_code: start.user_code.clone(),
        auth_url: auth_url.clone(),
        verification_uri: start.verification_uri.clone(),
        interval: start.interval,
        files_url: profile.base_url.clone(),
        library_url: profile.kumo_library_url.clone(),
    };
    let gen = state.kumo_poll_gen.fetch_add(1, Ordering::SeqCst) + 1;
    *state.kumo_patreon.lock() = Some(pending.clone());
    spawn_kumo_patreon_poll(state.clone(), pending, gen);
    Ok(Json(json!({
        "auth_url": auth_url,
        "verification_uri": start.verification_uri,
        "user_code": start.user_code,
        "state": oauth_state,
        "interval": start.interval,
        "callback_uri": kumo_callback_uri(&state),
        "kumoyami": kumo_status_value(&state),
    })))
}

fn spawn_kumo_patreon_poll(state: Arc<ServerState>, pending: PendingKumoPatreon, gen: u64) {
    tokio::spawn(async move {
        let client = match KumoClient::new(&pending.files_url, &pending.library_url, "") {
            Ok(client) => client,
            Err(_) => return,
        };
        for _ in 0..120 {
            tokio::time::sleep(Duration::from_secs(pending.interval.max(1))).await;
            if state.kumo_poll_gen.load(Ordering::SeqCst) != gen {
                return;
            }
            match client.poll_device_login(&pending.device_code).await {
                Ok(DevicePoll::Approved { token }) => {
                    let _ = finish_kumo_token(&state, &token).await;
                    return;
                }
                Ok(DevicePoll::Pending) => {}
                Ok(DevicePoll::Denied(_)) | Err(_) => return,
            }
        }
    });
}

async fn kumo_patreon_exchange(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<KumoPatreonExchangeBody>,
) -> ApiResult<Json<Value>> {
    let raw = body
        .redirect_url
        .or(body.url)
        .or(body.code)
        .or(body.token.clone())
        .unwrap_or_default();
    finish_kumo_patreon(&state, &raw, body.token.as_deref(), None).await?;
    Ok(Json(kumo_status_value(&state)))
}

async fn kumo_patreon_callback(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<KumoCallbackQuery>,
) -> Response {
    if let Some(error) = query.error.filter(|s| !s.is_empty()) {
        return kumo_callback_page(
            StatusCode::BAD_REQUEST,
            &format!("KumoYami no completó el inicio de sesión: {error}"),
        );
    }
    let raw = query
        .token
        .or(query.access_token)
        .or(query.code)
        .unwrap_or_default();
    if raw.is_empty() {
        return kumo_callback_page(
            StatusCode::BAD_REQUEST,
            "No se recibió el código o el token de KumoYami",
        );
    }
    match finish_kumo_patreon(&state, &raw, None, query.state.as_deref()).await {
        Ok(()) => kumo_callback_page(
            StatusCode::OK,
            "Inicio de sesión recibido. Ya puedes volver a Descargas.",
        ),
        Err(err) => kumo_callback_page(err.status, &err.message),
    }
}

fn kumo_callback_page(status: StatusCode, message: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html><html lang=\"es\"><body><h1>KumoYami</h1><p>{}</p></body></html>",
        html_escape(message)
    );
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

struct KumoAuthPaste {
    token: Option<String>,
    code: Option<String>,
    state: Option<String>,
}

fn extract_kumo_auth(raw: &str) -> KumoAuthPaste {
    let raw = raw.trim();
    if raw.is_empty() {
        return KumoAuthPaste {
            token: None,
            code: None,
            state: None,
        };
    }
    if let Ok(url) = url::Url::parse(raw) {
        if url.scheme() == "http" || url.scheme() == "https" {
            let mut token = None;
            let mut code = None;
            let mut state = None;
            let mut take = |key: &str, value: String| match key {
                "token" | "access_token" | "accessToken" | "bearer" => token = Some(value),
                "code" | "user_code" | "userCode" => code = Some(value),
                "state" => state = Some(value),
                _ => {}
            };
            for (key, value) in url.query_pairs() {
                take(&key, value.into_owned());
            }
            if let Some(fragment) = url.fragment() {
                for pair in fragment.split('&') {
                    if let Some((key, value)) = pair.split_once('=') {
                        take(key, urlencoding::decode(value).unwrap_or_else(|_| value.into()).into_owned());
                    }
                }
            }
            return KumoAuthPaste { token, code, state };
        }
    }
    let value = raw.strip_prefix("Bearer ").unwrap_or(raw).trim().to_string();
    if looks_like_kumo_user_code(&value) {
        KumoAuthPaste {
            token: None,
            code: Some(value),
            state: None,
        }
    } else {
        KumoAuthPaste {
            token: Some(value),
            code: None,
            state: None,
        }
    }
}

fn looks_like_kumo_user_code(value: &str) -> bool {
    let parts: Vec<&str> = value.trim().split('-').collect();
    parts.len() == 2
        && parts.iter().all(|part| {
            part.len() == 4 && part.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

async fn finish_kumo_patreon(
    state: &ServerState,
    raw: &str,
    explicit_token: Option<&str>,
    callback_state: Option<&str>,
) -> ApiResult<()> {
    let paste = extract_kumo_auth(raw);
    let pending = state.kumo_patreon.lock().clone();
    let state_value = callback_state
        .map(str::to_string)
        .or(paste.state.clone())
        .unwrap_or_default();
    if let Some(pending) = pending.as_ref() {
        if !state_value.is_empty() && state_value != pending.state {
            return Err(ApiError::bad("El estado del inicio de sesión no coincide"));
        }
    }
    if let Some(token) = explicit_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(paste.token)
    {
        return finish_kumo_token(state, &token).await;
    }
    if let Some(code) = paste.code.as_deref() {
        if !looks_like_kumo_user_code(code) {
            return finish_kumo_token(state, code).await;
        }
    }
    let pending = pending.ok_or_else(|| {
        ApiError::bad("Primero pulsa Conectar con Patreon (KumoYami)")
    })?;
    if let Some(code) = paste.code.as_deref() {
        if code != pending.user_code && code != pending.device_code {
            return Err(ApiError::bad("El código no coincide con el inicio de sesión pendiente"));
        }
    }
    poll_kumo_patreon_now(state, &pending).await
}

async fn poll_kumo_patreon_now(
    state: &ServerState,
    pending: &PendingKumoPatreon,
) -> ApiResult<()> {
    let client = KumoClient::new(&pending.files_url, &pending.library_url, "")
        .map_err(|e| ApiError::bad(e.to_string()))?;
    for attempt in 0..8 {
        match client.poll_device_login(&pending.device_code).await {
            Ok(DevicePoll::Approved { token }) => {
                return finish_kumo_token(state, &token).await;
            }
            Ok(DevicePoll::Pending) => {
                if attempt + 1 < 8 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            Ok(DevicePoll::Denied(msg)) => return Err(ApiError::bad(msg)),
            Err(err) => return Err(ApiError::bad(err.to_string())),
        }
    }
    Err(ApiError::bad(
        "Todavía no se aprobó el dispositivo. Entra con Patreon, aprueba el código y pulsa Completar conexión.",
    ))
}

async fn finish_kumo_token(state: &ServerState, token: &str) -> ApiResult<()> {
    let token = token.trim();
    if token.is_empty() {
        return Err(ApiError::bad("Falta el token de KumoYami"));
    }
    let config = persist::load_config(&state.paths);
    let mut profile = find_source_profile(&config, SourceKind::KumoYami, None, false)
        .ok_or_else(|| ApiError::bad("Guarda primero la URL de KumoYami"))?;
    persist::save_kumo_token(&state.paths, &profile.id.to_string(), token)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    profile.auth = AuthMode::Token {
        token: token.to_string(),
    };
    let ready = connect_and_load_kumo(&profile, token.to_string(), &state.kumo_endpoints())
        .await
        .map_err(ApiError::bad)?;
    let mut config = persist::load_config(&state.paths);
    config.last_kumo_profile_id = Some(profile.id);
    let profile_id = profile.id;
    upsert_profile(&mut config, profile);
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_kumo_profile(Some(profile_id));
    apply_kumo_ready(state, &ready, profile_id);
    state.kumo_poll_gen.fetch_add(1, Ordering::SeqCst);
    *state.kumo_patreon.lock() = None;
    Ok(())
}

async fn kumo_status(State(state): State<Arc<ServerState>>) -> Json<Value> {
    Json(kumo_status_value(&state))
}

async fn kumo_test(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<KumoSaveBody>,
) -> ApiResult<Json<Value>> {
    if body.base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_some()
        || body.library_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_some()
        || body.server_code.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_some()
    {
        save_kumo_fields(
            &state,
            body.base_url.clone(),
            body.library_url.clone(),
            body.server_code.clone(),
            body.profile_id.as_deref(),
            body.create_new.unwrap_or(false),
        )
        .await?;
    }
    if let Some(token) = body.token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        finish_kumo_token(&state, token).await?;
        return Ok(Json(kumo_status_value(&state)));
    }
    if let (Some(username), Some(password)) = (
        body.username.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        body.password.as_deref().filter(|s| !s.is_empty()),
    ) {
        let _ = connect_kumo(
            &state,
            ConnectBody {
                base_url: body.base_url,
                username: Some(username.to_string()),
                password: Some(password.to_string()),
                token: None,
                client_id: None,
                client_secret: None,
                access_token: None,
                refresh_token: None,
                library_url: body.library_url,
                server_code: body.server_code,
                name: None,
                profile_id: body.profile_id,
                create_new: body.create_new,
            },
        )
        .await?;
        return Ok(Json(kumo_status_value(&state)));
    }
    let client = ensure_kumo(&state).await?;
    let user = client.me_label().await.map_err(|e| ApiError::bad(e.to_string()))?;
    {
        let mut live = state.live.lock();
        live.kumo_user = user;
    }
    Ok(Json(kumo_status_value(&state)))
}

async fn kumo_disconnect(State(state): State<Arc<ServerState>>) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    let target = find_source_profile(&config, SourceKind::KumoYami, None, false).map(|profile| profile.id);
    if let Some(profile) = config
        .profiles
        .iter_mut()
        .find(|p| Some(p.id) == target)
    {
        let key = profile.id.to_string();
        profile.auth = AuthMode::Guest;
        let _ = persist::save_kumo_token(&state.paths, &key, "");
    }
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    state.manager.set_profiles(config.profiles.clone());
    state.manager.set_active_kumo_profile(None);
    state.kumo_poll_gen.fetch_add(1, Ordering::SeqCst);
    *state.kumo_patreon.lock() = None;
    {
        let mut live = state.live.lock();
        live.kumo = None;
        live.kumo_user.clear();
        live.kumo_profile = None;
    }
    Ok(Json(kumo_status_value(&state)))
}

async fn ensure_kumo(state: &ServerState) -> ApiResult<KumoClient> {
    if let Some(client) = state.live.lock().kumo.clone() {
        return Ok(client);
    }
    let config = persist::load_config(&state.paths);
    let profile = find_source_profile(&config, SourceKind::KumoYami, None, false)
        .ok_or_else(|| ApiError::bad("KumoYami no está conectado"))?;
    let stored = persist::load_kumo_tokens(&state.paths)
        .get(&profile.id.to_string())
        .cloned()
        .unwrap_or_default();
    let has_auth = !stored.is_empty()
        || matches!(&profile.auth, AuthMode::Token { token } if !token.is_empty())
        || matches!(&profile.auth, AuthMode::Password { username, .. } if !username.is_empty());
    if !has_auth {
        return Err(ApiError::bad("KumoYami no está conectado"));
    }
    let ready = connect_and_load_kumo(&profile, stored, &state.kumo_endpoints())
        .await
        .map_err(ApiError::bad)?;
    if !ready.token.is_empty() {
        let _ = persist::save_kumo_token(&state.paths, &profile.id.to_string(), &ready.token);
    }
    let client = ready.client.clone();
    apply_kumo_ready(state, &ready, profile.id);
    Ok(client)
}

#[derive(Deserialize)]
struct BrowseQuery {
    path: Option<String>,
    mode: Option<String>,
    password: Option<String>,
}

fn map_drive_path(path: &str) -> String {
    match path {
        "" | "/" | "my_drive" | "root" => "root".into(),
        "shared_with_me" | "sharedWithMe" => "sharedWithMe".into(),
        "shared_drives" | "drives" => "drives".into(),
        other => {
            if let Some(parsed) = parse_drive_ref(other) {
                parsed.id
            } else {
                other.to_string()
            }
        }
    }
}

async fn provider_browse(
    State(state): State<Arc<ServerState>>,
    Path(source): Path<String>,
    Query(query): Query<BrowseQuery>,
) -> ApiResult<Json<Value>> {
    let path = query.path.unwrap_or_else(|| "/".into());
    let password = query.password.unwrap_or_default();
    match source.as_str() {
        "openlist" => {
            let client = state
                .live
                .lock()
                .openlist
                .clone()
                .ok_or_else(|| ApiError::bad("OpenList no está conectado"))?;
            let listing = client
                .list_all(&path, &password, false)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?;
            Ok(Json(json!({ "path": path, "entries": listing.entries })))
        }
        "google_drive" | "gdrive" => {
            let client = ensure_drive(&state).await?;
            let folder = map_drive_path(&path);
            let listing = client
                .list_folder(&folder, None)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?;
            Ok(Json(json!({ "path": folder, "entries": listing.entries })))
        }
        "kumoyami" | "kumo" => {
            let client = ensure_kumo(&state).await?;
            let entries = if query.mode.as_deref() == Some("library") || path == "library:" {
                if path == "library:" || path == "/" || path.is_empty() {
                    client
                        .list_libraries()
                        .await
                        .map_err(|e| ApiError::bad(e.to_string()))?
                } else {
                    let lib = path.trim_start_matches("library:");
                    client
                        .browse_library(lib, None)
                        .await
                        .map_err(|e| ApiError::bad(e.to_string()))?
                        .0
                }
            } else {
                client
                    .list_files(&path)
                    .await
                    .map_err(|e| ApiError::bad(e.to_string()))?
            };
            Ok(Json(json!({ "path": path, "entries": entries })))
        }
        _ => Err(ApiError::bad("Proveedor desconocido")),
    }
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    mode: Option<String>,
    path: Option<String>,
    source: Option<String>,
}

fn fold_search_text(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            'Á' | 'À' | 'Ä' | 'Â' | 'Ã' | 'Å' | 'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'É' | 'È' | 'Ë' | 'Ê' | 'é' | 'è' | 'ë' | 'ê' => 'e',
            'Í' | 'Ì' | 'Ï' | 'Î' | 'í' | 'ì' | 'ï' | 'î' => 'i',
            'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' | 'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'Ú' | 'Ù' | 'Ü' | 'Û' | 'ú' | 'ù' | 'ü' | 'û' => 'u',
            'Ñ' | 'ñ' => 'n',
            'Ç' | 'ç' => 'c',
            other => other,
        })
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

fn entry_matches_query(name: &str, query: &str) -> bool {
    let needle = fold_search_text(query);
    !needle.is_empty() && fold_search_text(name).contains(&needle)
}

fn filter_entries_by_query(
    entries: Vec<crate::models::RemoteEntry>,
    query: &str,
) -> Vec<crate::models::RemoteEntry> {
    entries
        .into_iter()
        .filter(|entry| entry_matches_query(&entry.name, query))
        .collect()
}

async fn cloud_search(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let source = query.source.clone().unwrap_or_default();
    provider_search(State(state), Path(source), Query(query)).await
}

async fn provider_search(
    State(state): State<Arc<ServerState>>,
    Path(source): Path<String>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let keywords = query.q.unwrap_or_default();
    if keywords.trim().is_empty() {
        return Err(ApiError::bad("Falta el texto de búsqueda"));
    }
    let keywords = keywords.trim();
    let path = query.path.unwrap_or_else(|| "/".into());
    match source.as_str() {
        "google_drive" | "gdrive" => {
            let client = ensure_drive(&state).await?;
            let listing = client
                .search(keywords)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?;
            Ok(Json(json!({ "path": "search", "entries": listing.entries })))
        }
        "openlist" => {
            let client = state
                .live
                .lock()
                .openlist
                .clone()
                .ok_or_else(|| ApiError::bad("OpenList no está conectado"))?;
            let mut entries = client.search("/", keywords, "").await.unwrap_or_default();
            if entries.is_empty() && path != "/" {
                entries = client.search(&path, keywords, "").await.unwrap_or_default();
            }
            if entries.is_empty() {
                if let Ok(listing) = client.list_all(&path, "", false).await {
                    entries = filter_entries_by_query(listing.entries, keywords);
                }
            }
            Ok(Json(json!({ "path": "search", "entries": entries })))
        }
        "kumoyami" | "kumo" => {
            let client = ensure_kumo(&state).await?;
            let library = query.mode.as_deref() == Some("library");
            let searched = if library {
                client.search_library(keywords).await
            } else {
                client.search_files(keywords).await
            };
            let mut entries = searched.unwrap_or_default();
            entries.retain(|entry| entry_matches_query(&entry.name, keywords));
            if entries.is_empty() {
                let listed = if library {
                    if path == "library:" || path == "/" || path.is_empty() {
                        client.list_libraries().await.unwrap_or_default()
                    } else {
                        let lib = path.trim_start_matches("library:");
                        client
                            .browse_library(lib, None)
                            .await
                            .map(|item| item.0)
                            .unwrap_or_default()
                    }
                } else {
                    client.list_files(&path).await.unwrap_or_default()
                };
                entries = filter_entries_by_query(listed, keywords);
            }
            Ok(Json(json!({ "path": "search", "entries": entries })))
        }
        _ => Err(ApiError::bad("La búsqueda de este proveedor no está disponible")),
    }
}

#[derive(Deserialize)]
struct LinkBody {
    url: String,
}

async fn provider_open_link(
    State(state): State<Arc<ServerState>>,
    Path(source): Path<String>,
    Json(body): Json<LinkBody>,
) -> ApiResult<Json<Value>> {
    match source.as_str() {
        "google_drive" | "gdrive" => {
            let client = ensure_drive(&state).await?;
            let parsed = parse_drive_ref(&body.url)
                .ok_or_else(|| ApiError::bad("No se reconoció el enlace de Drive"))?;
            let item = client
                .resolve_item(&parsed.id, parsed.resource_key.as_deref())
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?;
            if item.is_dir {
                let listing = client
                    .list_folder(
                        &item.id,
                        Some(item.resource_key.as_str()).filter(|s| !s.is_empty()),
                    )
                    .await
                    .map_err(|e| ApiError::bad(e.to_string()))?;
                Ok(Json(json!({ "path": item.id, "entries": listing.entries })))
            } else {
                let entry = RemoteEntry {
                    name: item.name,
                    path: item.id,
                    size: item.size,
                    is_dir: false,
                    modified: item.modified,
                    created: item.created,
                    sign: String::new(),
                    obj_type: 0,
                    resource_key: item.resource_key,
                    mime_type: item.mime_type,
                    export_ext: String::new(),
                    locked: false,
                };
                Ok(Json(json!({ "path": entry.path, "entries": [entry] })))
            }
        }
        "openlist" => {
            let path = body.url.trim();
            provider_browse(
                State(state),
                Path("openlist".into()),
                Query(BrowseQuery {
                    path: Some(path.to_string()),
                    mode: None,
                    password: None,
                }),
            )
            .await
        }
        "kumoyami" | "kumo" => {
            let path = parse_kumo_link(&body.url).unwrap_or_else(|| body.url.clone());
            let mode = if path.starts_with("library:") {
                Some("library".into())
            } else {
                None
            };
            provider_browse(
                State(state),
                Path("kumoyami".into()),
                Query(BrowseQuery {
                    path: Some(path),
                    mode,
                    password: None,
                }),
            )
            .await
        }
        _ => Err(ApiError::bad("Proveedor desconocido")),
    }
}

fn volume_of(queue: &DownloadQueue) -> VolumeRef {
    let mounts = detect_mounts();
    VolumeRef {
        device_id: device_id_for_path(&queue.dest_dir),
        mount_point: mount_for_path(&mounts, &queue.dest_dir).map(|m| m.mount_point.clone()),
        dest: queue.dest_dir.clone(),
    }
}

fn disk_json(queue: &DownloadQueue, queues: &[DownloadQueue]) -> Value {
    let (total, free, avail) = space_for_path(&queue.dest_dir).unwrap_or((0, 0, 0));
    let free = avail.max(free);
    let target = volume_of(queue);
    let (pending, unknown) = pending_bytes_on_volume(queues, volume_of, &target);
    let projection = project_space(
        queue.dest_dir.display().to_string(),
        total,
        free,
        pending,
        unknown,
        selection_size(&[], &HashSet::new()),
    );
    let level = match projection.level {
        SpaceLevel::Ok => "ok",
        SpaceLevel::Tight => "tight",
        SpaceLevel::Full => "full",
    };
    json!({
        "total_bytes": total,
        "free_bytes": free,
        "pending_bytes": pending,
        "projected_free": projection.projected_free,
        "level": level,
        "summary": projection_summary_es(&projection),
    })
}

fn queue_json(queue: &DownloadQueue, queues: &[DownloadQueue], config: &AppConfig) -> Value {
    let remaining = queue.total_bytes().saturating_sub(queue.downloaded_bytes());
    let speed = queue.speed_bps();
    let tasks: Vec<Value> = queue
        .tasks
        .iter()
        .map(|task| {
            json!({
                "id": task.id,
                "file_name": task.file_name(),
                "relative_path": task.relative_path,
                "size": task.size,
                "downloaded": task.downloaded,
                "status": task.status,
                "status_label": task.status.label_es(),
                "error": task.error,
                "speed_bps": task.speed_bps,
                "source": task.source,
                "extract_status": task.extract_status,
                "extract_label": task.extract_status.label_es(task.extract_path.as_ref()),
                "extract_path": task.extract_path,
                "extract_error": task.extract_error,
            })
        })
        .collect();
    json!({
        "id": queue.id,
        "name": queue.name,
        "dest_dir": queue.dest_dir,
        "max_parallel": queue.max_parallel,
        "paused": queue.paused,
        "start_mode": queue.start_mode,
        "schedule_start": queue.schedule_start,
        "schedule_end": queue.schedule_end,
        "schedule_days": queue.schedule_days,
        "schedule_user_hold": queue.schedule_user_hold,
        "schedule_override": queue.schedule_override,
        "schedule_active": crate::queue_schedule::schedule_active_at(
            &queue.schedule_start,
            &queue.schedule_end,
            &queue.schedule_days,
            chrono::Local::now(),
        ),
        "waiting_for_schedule": queue.start_mode == crate::models::QueueStartMode::Scheduled
            && !crate::queue_schedule::schedule_active_at(
                &queue.schedule_start,
                &queue.schedule_end,
                &queue.schedule_days,
                chrono::Local::now(),
            )
            && !queue.schedule_override,
        "next_window_label": crate::queue_schedule::next_window_label(
            &queue.schedule_start,
            &queue.schedule_end,
            &queue.schedule_days,
            chrono::Local::now(),
        ),
        "schedule_window_label": crate::queue_schedule::window_label(
            &queue.schedule_start,
            &queue.schedule_end,
        ),
        "speed_limit_kbps": queue.speed_limit_kbps,
        "speed_limit_mbps": queue.speed_limit_kbps as f64 / 1000.0,
        "existing_policy": queue.existing_policy,
        "auto_extract": queue.auto_extract.unwrap_or(config.default_auto_extract),
        "auto_extract_override": queue.auto_extract,
        "extract_dir": queue.extract_dir.clone().or_else(|| config.default_extract_dir.clone()),
        "extract_dir_override": queue.extract_dir,
        "delete_archive_after_extract": queue.delete_archive_after_extract.unwrap_or(config.default_delete_archive_after_extract),
        "delete_archive_after_extract_override": queue.delete_archive_after_extract,
        "total_bytes": queue.total_bytes(),
        "downloaded_bytes": queue.downloaded_bytes(),
        "speed_bps": speed,
        "eta_seconds": if speed > 0.0 { Some((remaining as f64 / speed).round() as u64) } else { None },
        "progress": queue.progress_ratio(),
        "disk": disk_json(queue, queues),
        "tasks": tasks,
    })
}

async fn queues_list(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let config = persist::load_config(&state.paths);
    let queues = state.manager.snapshot();
    let list: Vec<Value> = queues
        .iter()
        .map(|queue| queue_json(queue, &queues, &config))
        .collect();
    Json(json!({ "queues": list }))
}

#[derive(Deserialize)]
struct QueueBody {
    name: Option<String>,
    dest_dir: Option<String>,
    max_parallel: Option<usize>,
    paused: Option<bool>,
    auto_extract: Option<bool>,
    extract_dir: Option<String>,
    delete_archive_after_extract: Option<bool>,
    start_mode: Option<String>,
    schedule_start: Option<String>,
    schedule_end: Option<String>,
    schedule_days: Option<Vec<u8>>,
    speed_limit_kbps: Option<u64>,
    speed_limit_mbps: Option<f64>,
}

fn speed_limit_from_body(body: &QueueBody) -> Option<u64> {
    if let Some(kbps) = body.speed_limit_kbps {
        return Some(crate::rate_limit::clamp_kbps(kbps));
    }
    body.speed_limit_mbps
        .map(crate::rate_limit::mbps_to_kbps)
}

async fn queues_create(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<QueueBody>,
) -> ApiResult<Json<Value>> {
    let speed_limit = speed_limit_from_body(&body);
    let dest = body
        .dest_dir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| state.nas_root.display().to_string());
    let mut queue = DownloadQueue::new(
        body.name.unwrap_or_else(|| "Cola".into()),
        PathBuf::from(dest),
    );
    if let Some(parallel) = body.max_parallel {
        queue.max_parallel = DownloadQueue::clamp_parallel(parallel);
    }
    queue.auto_extract = body.auto_extract;
    queue.delete_archive_after_extract = body.delete_archive_after_extract;
    if let Some(mode) = body.start_mode.as_deref().and_then(crate::models::QueueStartMode::parse) {
        queue.start_mode = mode;
    }
    if let Some(start) = body.schedule_start.clone() {
        queue.schedule_start = start;
    }
    if let Some(end) = body.schedule_end.clone() {
        queue.schedule_end = end;
    }
    if let Some(days) = body.schedule_days.clone() {
        queue.schedule_days = days;
    }
    if let Some(limit) = speed_limit {
        queue.speed_limit_kbps = limit;
    }
    queue.extract_dir = body
        .extract_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    fs::create_dir_all(&queue.dest_dir).ok();
    let id = state.manager.create_queue(queue);
    let config = persist::load_config(&state.paths);
    let queues = state.manager.snapshot();
    let queue = queues.iter().find(|q| q.id == id).unwrap();
    Ok(Json(queue_json(queue, &queues, &config)))
}

fn parse_id(raw: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw).map_err(|_| ApiError::bad("Identificador inválido"))
}

async fn queues_patch(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<QueueBody>,
) -> ApiResult<Json<Value>> {
    let id = parse_id(&id)?;
    let previous = state
        .manager
        .queue(id)
        .ok_or_else(|| ApiError::not_found("No existe esa cola"))?;
    let mode_changed = body
        .start_mode
        .as_deref()
        .and_then(crate::models::QueueStartMode::parse)
        .is_some_and(|mode| mode != previous.start_mode);
    let schedule_changed = body.schedule_start.is_some()
        || body.schedule_end.is_some()
        || body.schedule_days.is_some();
    state.manager.update_queue(id, |queue| {
        if let Some(name) = body.name.clone() {
            queue.name = name;
        }
        if let Some(dest) = body.dest_dir.clone() {
            queue.dest_dir = PathBuf::from(dest);
        }
        if let Some(parallel) = body.max_parallel {
            queue.max_parallel = DownloadQueue::clamp_parallel(parallel);
        }
        if let Some(paused) = body.paused {
            queue.paused = paused;
        }
        if body.auto_extract.is_some() {
            queue.auto_extract = body.auto_extract;
        }
        if let Some(dir) = body.extract_dir.clone() {
            queue.extract_dir = if dir.trim().is_empty() {
                None
            } else {
                Some(PathBuf::from(dir))
            };
        }
        if body.delete_archive_after_extract.is_some() {
            queue.delete_archive_after_extract = body.delete_archive_after_extract;
        }
        if let Some(mode) = body.start_mode.as_deref().and_then(crate::models::QueueStartMode::parse) {
            queue.start_mode = mode;
        }
        if let Some(start) = body.schedule_start.clone() {
            queue.schedule_start = start;
        }
        if let Some(end) = body.schedule_end.clone() {
            queue.schedule_end = end;
        }
        if let Some(days) = body.schedule_days.clone() {
            queue.schedule_days = days;
        }
        if let Some(limit) = speed_limit_from_body(&body) {
            queue.speed_limit_kbps = limit;
        }
    });
    if mode_changed {
        state.manager.sync_queue_mode(id);
    } else if schedule_changed {
        state.manager.apply_queue_schedules();
    }
    let config = persist::load_config(&state.paths);
    let queues = state.manager.snapshot();
    let queue = queues
        .iter()
        .find(|q| q.id == id)
        .ok_or_else(|| ApiError::not_found("No existe esa cola"))?;
    Ok(Json(queue_json(queue, &queues, &config)))
}

async fn queues_delete(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = parse_id(&id)?;
    state.manager.delete_queue(id);
    Ok(Json(json!({ "ok": true })))
}

async fn queues_pause(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.manager.pause_queue(parse_id(&id)?);
    Ok(Json(json!({ "ok": true })))
}
async fn queues_resume(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.manager.resume_queue(parse_id(&id)?);
    Ok(Json(json!({ "ok": true })))
}
async fn queues_clear(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.manager.clear_completed(parse_id(&id)?);
    Ok(Json(json!({ "ok": true })))
}
async fn queues_retry(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.manager.retry_failed(parse_id(&id)?);
    Ok(Json(json!({ "ok": true })))
}

async fn queues_delete_task(
    State(state): State<Arc<ServerState>>,
    Path((id, task_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let id = parse_id(&id)?;
    let task_id = parse_id(&task_id)?;
    state.manager.cancel_task(id, task_id);
    state.manager.update_queue(id, |queue| {
        queue.tasks.retain(|task| task.id != task_id);
    });
    Ok(Json(json!({ "ok": true })))
}

async fn queues_retry_extract(
    State(state): State<Arc<ServerState>>,
    Path((id, task_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let ok = state
        .manager
        .retry_extract(parse_id(&id)?, parse_id(&task_id)?);
    if !ok {
        return Err(ApiError::bad("Esa tarea no se puede volver a descomprimir"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct EnqueueBody {
    source: String,
    password: Option<String>,
    items: Vec<RemoteEntry>,
}

async fn queues_enqueue(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<EnqueueBody>,
) -> ApiResult<Json<Value>> {
    let id = parse_id(&id)?;
    if state.manager.queue(id).is_none() {
        return Err(ApiError::not_found("No existe esa cola"));
    }
    let password = body.password.unwrap_or_default();
    let mut passwords = HashMap::new();
    if !password.is_empty() {
        for item in &body.items {
            passwords.insert(item.path.clone(), password.clone());
        }
    }
    let source = match body.source.as_str() {
        "openlist" => SourceKind::OpenList,
        "google_drive" | "gdrive" => SourceKind::GoogleDrive,
        "kumoyami" | "kumo" => SourceKind::KumoYami,
        _ => return Err(ApiError::bad("Proveedor desconocido")),
    };
    let files = match source {
        SourceKind::OpenList => {
            let client = state
                .live
                .lock()
                .openlist
                .clone()
                .ok_or_else(|| ApiError::bad("OpenList no está conectado"))?;
            expand_selection(&client, "/", &body.items, &passwords)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?
        }
        SourceKind::GoogleDrive => {
            let client = state
                .live
                .lock()
                .drive
                .clone()
                .ok_or_else(|| ApiError::bad("Google Drive no está conectado"))?;
            expand_drive_selection(&client, &body.items)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?
        }
        SourceKind::KumoYami => {
            let client = state
                .live
                .lock()
                .kumo
                .clone()
                .ok_or_else(|| ApiError::bad("KumoYami no está conectado"))?;
            expand_kumo_selection(&client, &body.items, &passwords)
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?
        }
    };
    let count = files.len();
    let (base_url, auth, profile_id) = {
        let live = state.live.lock();
        match source {
            SourceKind::OpenList => (
                live.openlist
                    .as_ref()
                    .map(|c| c.base_url().to_string())
                    .unwrap_or_default(),
                live.openlist
                    .as_ref()
                    .map(|c| c.auth().clone())
                    .unwrap_or(AuthMode::Guest),
                live.openlist_profile,
            ),
            SourceKind::GoogleDrive => (String::new(), AuthMode::Guest, live.drive_profile),
            SourceKind::KumoYami => (String::new(), AuthMode::Guest, live.kumo_profile),
        }
    };
    state
        .manager
        .enqueue_files(id, files, password, base_url, auth, profile_id);
    Ok(Json(json!({ "ok": true, "queued": count })))
}

async fn events(
    State(state): State<Arc<ServerState>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let stream = stream::unfold(state, |state| async move {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let config = persist::load_config(&state.paths);
        let queues = state.manager.snapshot();
        let list: Vec<Value> = queues
            .iter()
            .map(|queue| queue_json(queue, &queues, &config))
            .collect();
        let event = Event::default().data(json!({ "queues": list }).to_string());
        Some((Ok(event), state))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
}

#[derive(Deserialize)]
struct SpaceQuery {
    dest: Option<String>,
    bytes: Option<u64>,
}

async fn space_projection(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<SpaceQuery>,
) -> Json<Value> {
    let dest = PathBuf::from(
        query
            .dest
            .unwrap_or_else(|| state.nas_root.display().to_string()),
    );
    let (total, free, avail) = space_for_path(&dest).unwrap_or((0, 0, 0));
    let free = avail.max(free);
    let queues = state.manager.snapshot();
    let fake = DownloadQueue::new("tmp", dest.clone());
    let target = volume_of(&fake);
    let (pending, unknown) = pending_bytes_on_volume(&queues, volume_of, &target);
    let mut selection = selection_size(&[], &HashSet::new());
    selection.known_bytes = query.bytes.unwrap_or(0);
    let projection = project_space(
        dest.display().to_string(),
        total,
        free,
        pending,
        unknown,
        selection,
    );
    Json(json!({
        "total_bytes": total,
        "free_bytes": free,
        "pending_bytes": pending,
        "projected_free": projection.projected_free,
        "summary": projection_summary_es(&projection),
    }))
}

async fn settings_get(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let config = persist::load_config(&state.paths);
    Json(json!({
        "default_download_dir": config.default_download_dir,
        "default_parallel": config.default_parallel.unwrap_or(3),
        "default_auto_extract": config.default_auto_extract,
        "default_extract_dir": config.default_extract_dir,
        "default_delete_archive_after_extract": config.default_delete_archive_after_extract,
        "nas_root": state.nas_root,
    }))
}

#[derive(Deserialize)]
struct SettingsBody {
    default_download_dir: Option<String>,
    default_parallel: Option<usize>,
    default_auto_extract: Option<bool>,
    default_extract_dir: Option<String>,
    default_delete_archive_after_extract: Option<bool>,
}

async fn settings_patch(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<SettingsBody>,
) -> ApiResult<Json<Value>> {
    let mut config = persist::load_config(&state.paths);
    if let Some(dir) = body.default_download_dir {
        config.default_download_dir = if dir.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(dir))
        };
    }
    if let Some(parallel) = body.default_parallel {
        config.default_parallel = Some(parallel.clamp(1, 32));
    }
    if let Some(value) = body.default_auto_extract {
        config.default_auto_extract = value;
    }
    if let Some(dir) = body.default_extract_dir {
        config.default_extract_dir = if dir.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(dir))
        };
    }
    if let Some(value) = body.default_delete_archive_after_extract {
        config.default_delete_archive_after_extract = value;
    }
    persist::save_config(&state.paths, &config).map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(settings_get(State(state)).await)
}

async fn passwords_list(State(state): State<Arc<ServerState>>) -> Json<Value> {
    let vault = vault::load_vault(&state.paths);
    let passwords: Vec<_> = vault.passwords.iter().map(|entry| entry.public()).collect();
    Json(json!({ "passwords": passwords }))
}

#[derive(Deserialize)]
struct PasswordBody {
    label: Option<String>,
    password: String,
}

async fn passwords_add(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PasswordBody>,
) -> ApiResult<Json<Value>> {
    let entry = vault::add_password(
        &state.paths,
        body.label.as_deref().unwrap_or(""),
        &body.password,
    )
    .map_err(|e| ApiError::bad(e.to_string()))?;
    Ok(Json(json!(entry.public())))
}

async fn passwords_delete(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let removed = vault::delete_password(&state.paths, parse_id(&id)?)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    if !removed {
        return Err(ApiError::not_found("No existe esa contraseña"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn auto_connect(state: &ServerState) {
    let config = persist::load_config(&state.paths);
    if let Some(profile) = find_source_profile(&config, SourceKind::OpenList, None, false) {

        if let Ok(ready) = connect_and_load_openlist(&profile.base_url, profile.auth.clone()).await
        {
            let mut live = state.live.lock();
            live.openlist = Some(ready.client);
            live.openlist_user = ready.user_label;
            live.openlist_profile = Some(profile.id);
        }
    }
    if let Some(profile) = find_source_profile(&config, SourceKind::GoogleDrive, None, false) {

        let tokens = persist::load_drive_tokens(&state.paths)
            .get(&profile.id.to_string())
            .cloned()
            .unwrap_or_default();
        if !tokens.access_token.is_empty() || !tokens.refresh_token.is_empty() {
            if let Ok(ready) = connect_and_load_drive(
                &profile,
                tokens,
                state.drive_endpoints(),
                Some(state.paths.clone()),
            )
            .await
            {
                let mut live = state.live.lock();
                live.drive = Some(ready.client);
                live.drive_user = ready.user_label;
                live.drive_profile = Some(profile.id);
            }
        }
    }
    if let Some(profile) = find_source_profile(&config, SourceKind::KumoYami, None, false) {
        let stored = persist::load_kumo_tokens(&state.paths)
            .get(&profile.id.to_string())
            .cloned()
            .unwrap_or_default();
        if let Ok(ready) = connect_and_load_kumo(&profile, stored, &state.kumo_endpoints()).await
        {
            apply_kumo_ready(state, &ready, profile.id);
        }
    }
}
