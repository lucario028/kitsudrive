//! Servidor HTTP de prueba compatible con Google Drive API v3 y el token OAuth.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const SHORTCUT: &str = "application/vnd.google-apps.shortcut";
pub const DOC: &str = "application/vnd.google-apps.document";

#[derive(Clone, Debug)]
pub struct DriveMockFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub parents: Vec<String>,
    pub data: Vec<u8>,
    pub shared_with_me: bool,
    pub resource_key: Option<String>,
    pub shortcut_target: Option<String>,
    pub shortcut_target_mime: Option<String>,
    pub drive_id: Option<String>,
}

#[derive(Clone)]
pub struct DriveMockConfig {
    pub access_token: String,
    pub refresh_token: String,
    pub expired_access_token: String,
    pub page_size: usize,
    pub drives_page_size: usize,
    pub chunk_delay_ms: u64,
    pub fail_download_401_once: bool,
    pub fail_download_429_once: bool,
    pub files: Vec<DriveMockFile>,
    pub drives: Vec<(String, String)>,
}

impl Default for DriveMockConfig {
    fn default() -> Self {
        Self {
            access_token: "drive-access".into(),
            refresh_token: "drive-refresh".into(),
            expired_access_token: "drive-expired".into(),
            page_size: 1000,
            drives_page_size: 100,
            chunk_delay_ms: 0,
            fail_download_401_once: false,
            fail_download_429_once: false,
            files: Vec::new(),
            drives: Vec::new(),
        }
    }
}

impl DriveMockConfig {
    pub fn with_shared_tree() -> Self {
        let mut cfg = Self::default();
        cfg.page_size = 2;
        cfg.drives_page_size = 1;
        cfg.drives = vec![
            ("drive-equipo".into(), "Unidad del equipo".into()),
            ("drive-diseno".into(), "Unidad de diseño".into()),
        ];
        cfg.files = vec![
            folder(
                "shared-root",
                "Carpeta compartida",
                vec![],
                true,
                Some("rk-shared"),
            ),
            folder("nested", "Anidada", vec!["shared-root".into()], false, None),
            file(
                "f-guia",
                "guia.txt",
                "text/plain",
                vec!["shared-root".into()],
                b"guia compartida",
                true,
                Some("rk-guia"),
            ),
            file(
                "f-nota",
                "nota.txt",
                "text/plain",
                vec!["nested".into()],
                b"nota anidada",
                false,
                None,
            ),
            file(
                "f-extra",
                "extra.txt",
                "text/plain",
                vec!["shared-root".into()],
                b"pagina dos",
                false,
                None,
            ),
            DriveMockFile {
                id: "sc-folder".into(),
                name: "Acceso a Anidada".into(),
                mime_type: SHORTCUT.into(),
                parents: vec!["shared-root".into()],
                data: Vec::new(),
                shared_with_me: false,
                resource_key: None,
                shortcut_target: Some("nested".into()),
                shortcut_target_mime: Some(FOLDER.into()),
                drive_id: None,
            },
            DriveMockFile {
                id: "doc-1".into(),
                name: "Apuntes".into(),
                mime_type: DOC.into(),
                parents: vec!["shared-root".into()],
                data: b"contenido exportado".to_vec(),
                shared_with_me: false,
                resource_key: None,
                shortcut_target: None,
                shortcut_target_mime: None,
                drive_id: None,
            },
            file(
                "root-file",
                "mio.txt",
                "text/plain",
                vec!["root".into()],
                b"mi unidad",
                false,
                None,
            ),
            file(
                "drive-file",
                "equipo.txt",
                "text/plain",
                vec!["drive-equipo".into()],
                b"unidad compartida",
                false,
                None,
            ),
            folder(
                "drive-planos",
                "Planos",
                vec!["drive-equipo".into()],
                false,
                None,
            ),
            file(
                "f-plano",
                "plano.txt",
                "text/plain",
                vec!["drive-planos".into()],
                b"plano",
                false,
                None,
            ),
            DriveMockFile {
                id: "sc-drive".into(),
                name: "Acceso a Planos".into(),
                mime_type: SHORTCUT.into(),
                parents: vec!["drive-equipo".into()],
                data: Vec::new(),
                shared_with_me: false,
                resource_key: None,
                shortcut_target: Some("drive-planos".into()),
                shortcut_target_mime: Some(FOLDER.into()),
                drive_id: Some("drive-equipo".into()),
            },
            file(
                "drive-brief",
                "brief.txt",
                "text/plain",
                vec!["drive-diseno".into()],
                b"brief",
                false,
                None,
            ),
            DriveMockFile {
                id: "sc-shared".into(),
                name: "Acceso compartido".into(),
                mime_type: SHORTCUT.into(),
                parents: vec![],
                data: Vec::new(),
                shared_with_me: true,
                resource_key: None,
                shortcut_target: Some("nested".into()),
                shortcut_target_mime: Some(FOLDER.into()),
                drive_id: None,
            },
            file(
                "grande",
                "grande.bin",
                "application/octet-stream",
                vec!["root".into()],
                &vec![7u8; 24 * 1024],
                false,
                None,
            ),
        ];
        cfg
    }
}

fn folder(
    id: &str,
    name: &str,
    parents: Vec<String>,
    shared: bool,
    resource_key: Option<&str>,
) -> DriveMockFile {
    DriveMockFile {
        id: id.into(),
        name: name.into(),
        mime_type: FOLDER.into(),
        parents,
        data: Vec::new(),
        shared_with_me: shared,
        resource_key: resource_key.map(|s| s.to_string()),
        shortcut_target: None,
        shortcut_target_mime: None,
        drive_id: None,
    }
}

fn file(
    id: &str,
    name: &str,
    mime: &str,
    parents: Vec<String>,
    data: &[u8],
    shared: bool,
    resource_key: Option<&str>,
) -> DriveMockFile {
    DriveMockFile {
        id: id.into(),
        name: name.into(),
        mime_type: mime.into(),
        parents,
        data: data.to_vec(),
        shared_with_me: shared,
        resource_key: resource_key.map(|s| s.to_string()),
        shortcut_target: None,
        shortcut_target_mime: None,
        drive_id: None,
    }
}

struct MockState {
    cfg: DriveMockConfig,
    current_access: Mutex<String>,
    range_hits: AtomicUsize,
    refresh_hits: AtomicUsize,
    download_401: AtomicUsize,
    download_429: AtomicUsize,
    inflight: AtomicUsize,
    max_inflight: AtomicUsize,
    last_list_query: std::sync::Mutex<String>,
    last_list_flags: std::sync::Mutex<String>,
    last_drive_id: std::sync::Mutex<String>,
    drive_list_pages: AtomicUsize,
    saw_all_drives: AtomicUsize,
}

pub struct DriveMockHandle {
    pub base_url: String,
    pub api_base: String,
    pub token_url: String,
    state: Arc<MockState>,
}

impl DriveMockHandle {
    pub fn range_hits(&self) -> usize {
        self.state.range_hits.load(Ordering::SeqCst)
    }
    pub fn refresh_hits(&self) -> usize {
        self.state.refresh_hits.load(Ordering::SeqCst)
    }
    pub fn saw_all_drives(&self) -> bool {
        self.state.saw_all_drives.load(Ordering::SeqCst) > 0
    }
    pub fn last_list_query(&self) -> String {
        self.state.last_list_query.lock().unwrap().clone()
    }
    pub fn last_list_flags(&self) -> String {
        self.state.last_list_flags.lock().unwrap().clone()
    }
    pub fn last_drive_id(&self) -> String {
        self.state.last_drive_id.lock().unwrap().clone()
    }
    pub fn drive_list_pages(&self) -> usize {
        self.state.drive_list_pages.load(Ordering::SeqCst)
    }
}

pub async fn spawn_drive_mock(cfg: DriveMockConfig) -> DriveMockHandle {
    let access = cfg.access_token.clone();
    let state = Arc::new(MockState {
        cfg,
        current_access: Mutex::new(access),
        range_hits: AtomicUsize::new(0),
        refresh_hits: AtomicUsize::new(0),
        download_401: AtomicUsize::new(0),
        download_429: AtomicUsize::new(0),
        inflight: AtomicUsize::new(0),
        max_inflight: AtomicUsize::new(0),
        last_list_query: std::sync::Mutex::new(String::new()),
        last_list_flags: std::sync::Mutex::new(String::new()),
        last_drive_id: std::sync::Mutex::new(String::new()),
        drive_list_pages: AtomicUsize::new(0),
        saw_all_drives: AtomicUsize::new(0),
    });
    let app = Router::new()
        .route("/token", post(token))
        .route("/drive/v3/about", get(about))
        .route("/drive/v3/files", get(list_files))
        .route("/drive/v3/files/:id", get(get_or_download))
        .route("/drive/v3/files/:id/export", get(export_file))
        .route("/drive/v3/drives", get(list_drives))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    DriveMockHandle {
        api_base: format!("{base}/drive/v3"),
        token_url: format!("{base}/token"),
        base_url: base,
        state,
    }
}

#[derive(Deserialize)]
struct TokenForm {
    grant_type: String,
    refresh_token: Option<String>,
    code: Option<String>,
}

async fn token(State(state): State<Arc<MockState>>, body: String) -> impl IntoResponse {
    let form: TokenForm = serde_urlencoded::from_str(&body).unwrap_or(TokenForm {
        grant_type: String::new(),
        refresh_token: None,
        code: None,
    });
    if form.grant_type == "refresh_token" {
        if form.refresh_token.as_deref() != Some(state.cfg.refresh_token.as_str()) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"invalid_grant"})),
            )
                .into_response();
        }
        state.refresh_hits.fetch_add(1, Ordering::SeqCst);
        *state.current_access.lock().await = state.cfg.access_token.clone();
        return Json(json!({
            "access_token": state.cfg.access_token,
            "expires_in": 3600,
            "token_type": "Bearer"
        }))
        .into_response();
    }
    if form.grant_type == "authorization_code" && form.code.as_deref() == Some("codigo-ok") {
        return Json(json!({
            "access_token": state.cfg.access_token,
            "refresh_token": state.cfg.refresh_token,
            "expires_in": 3600,
            "token_type": "Bearer"
        }))
        .into_response();
    }
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"unsupported_grant_type"})),
    )
        .into_response()
}

async fn about(State(state): State<Arc<MockState>>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    Json(json!({"user":{"displayName":"Usuario Drive","emailAddress":"drive@ejemplo.mx"}}))
        .into_response()
}

#[derive(Deserialize)]
struct ListQuery {
    q: Option<String>,
    #[serde(rename = "pageToken")]
    page_token: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<usize>,
    #[serde(rename = "supportsAllDrives")]
    supports_all_drives: Option<String>,
    #[serde(rename = "includeItemsFromAllDrives")]
    include_items: Option<String>,
    corpora: Option<String>,
    #[serde(rename = "driveId")]
    drive_id: Option<String>,
}

#[derive(Deserialize)]
struct DriveQuery {
    #[serde(rename = "pageToken")]
    page_token: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<usize>,
}

async fn list_files(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> impl IntoResponse {
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    if query.supports_all_drives.as_deref() == Some("true")
        && query.include_items.as_deref() == Some("true")
    {
        state.saw_all_drives.fetch_add(1, Ordering::SeqCst);
    }
    let q = query.q.unwrap_or_default();
    *state.last_list_query.lock().unwrap() = q.clone();
    *state.last_list_flags.lock().unwrap() = format!(
        "supportsAllDrives={}&includeItemsFromAllDrives={}&corpora={}&driveId={}",
        query.supports_all_drives.as_deref().unwrap_or(""),
        query.include_items.as_deref().unwrap_or(""),
        query.corpora.as_deref().unwrap_or(""),
        query.drive_id.as_deref().unwrap_or("")
    );
    *state.last_drive_id.lock().unwrap() = query.drive_id.clone().unwrap_or_default();
    let mut matched: Vec<&DriveMockFile> = state
        .cfg
        .files
        .iter()
        .filter(|f| matches_query(f, &q, query.drive_id.as_deref()))
        .collect();
    matched.sort_by(|a, b| a.name.cmp(&b.name));
    let page_size = query
        .page_size
        .unwrap_or(state.cfg.page_size)
        .min(state.cfg.page_size)
        .max(1);
    let start = query
        .page_token
        .as_deref()
        .and_then(|t| t.parse::<usize>().ok())
        .unwrap_or(0);
    let end = (start + page_size).min(matched.len());
    let files: Vec<Value> = matched[start..end].iter().map(|f| file_json(f)).collect();
    let mut body = json!({ "files": files });
    if end < matched.len() {
        body["nextPageToken"] = json!(end.to_string());
    }
    Json(body).into_response()
}

async fn list_drives(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<DriveQuery>,
) -> impl IntoResponse {
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    state.drive_list_pages.fetch_add(1, Ordering::SeqCst);
    let page_size = query
        .page_size
        .unwrap_or(state.cfg.drives_page_size)
        .min(state.cfg.drives_page_size)
        .max(1);
    let start = query
        .page_token
        .as_deref()
        .and_then(|token| token.parse::<usize>().ok())
        .unwrap_or(0);
    let end = (start + page_size).min(state.cfg.drives.len());
    let drives: Vec<Value> = state.cfg.drives[start..end]
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    let mut body = json!({ "drives": drives });
    if end < state.cfg.drives.len() {
        body["nextPageToken"] = json!(end.to_string());
    }
    Json(body).into_response()
}

#[derive(Deserialize)]
struct FileQuery {
    alt: Option<String>,
    #[serde(rename = "supportsAllDrives")]
    supports_all_drives: Option<String>,
    #[serde(rename = "acknowledgeAbuse")]
    acknowledge_abuse: Option<String>,
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
}

async fn get_or_download(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<FileQuery>,
) -> Response {
    if query.alt.as_deref() == Some("media") {
        return download(state, headers, id, query).await;
    }
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    if query.supports_all_drives.as_deref() == Some("true") {
        state.saw_all_drives.fetch_add(1, Ordering::SeqCst);
    }
    match state.cfg.files.iter().find(|f| f.id == id) {
        Some(file) => Json(file_json(file)).into_response(),
        None => (StatusCode::NOT_FOUND, "missing").into_response(),
    }
}

async fn export_file(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<FileQuery>,
) -> Response {
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    let _ = query.mime_type;
    match state.cfg.files.iter().find(|f| f.id == id) {
        Some(file) => bytes_response(&file.data, None),
        None => (StatusCode::NOT_FOUND, "missing").into_response(),
    }
}

async fn download(
    state: Arc<MockState>,
    headers: HeaderMap,
    id: String,
    query: FileQuery,
) -> Response {
    if state.cfg.fail_download_401_once && state.download_401.fetch_add(1, Ordering::SeqCst) == 0 {
        return (StatusCode::UNAUTHORIZED, "expired").into_response();
    }
    if let Err(resp) = authorize(&state, &headers).await {
        return resp;
    }
    if state.cfg.fail_download_429_once && state.download_429.fetch_add(1, Ordering::SeqCst) == 0 {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "0")],
            "slow down",
        )
            .into_response();
    }
    if query.supports_all_drives.as_deref() != Some("true")
        || query.acknowledge_abuse.as_deref() != Some("true")
    {
        return (StatusCode::BAD_REQUEST, "faltan flags de Drive").into_response();
    }
    let Some(file) = state.cfg.files.iter().find(|f| f.id == id) else {
        return (StatusCode::NOT_FOUND, "missing").into_response();
    };
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_range_start);
    if range.is_some() {
        state.range_hits.fetch_add(1, Ordering::SeqCst);
    }
    let inflight = state.inflight.fetch_add(1, Ordering::SeqCst) + 1;
    state.max_inflight.fetch_max(inflight, Ordering::SeqCst);
    if state.cfg.chunk_delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(state.cfg.chunk_delay_ms)).await;
    }
    state.inflight.fetch_sub(1, Ordering::SeqCst);
    bytes_response(&file.data, range)
}

fn bytes_response(data: &[u8], range: Option<usize>) -> Response {
    if let Some(start) = range {
        if start >= data.len() {
            return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        }
        let slice = data[start..].to_vec();
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, data.len() - 1, data.len()),
            )
            .header(header::CONTENT_LENGTH, slice.len())
            .body(Body::from(slice))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, data.len())
            .body(Body::from(data.to_vec()))
            .unwrap()
    }
}

async fn authorize(state: &MockState, headers: &HeaderMap) -> Result<(), Response> {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth.strip_prefix("Bearer ").unwrap_or("");
    let current = state.current_access.lock().await.clone();
    if token == current || token == state.cfg.access_token {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, "unauthorized").into_response())
    }
}

fn matches_query(file: &DriveMockFile, q: &str, drive_id: Option<&str>) -> bool {
    if q.contains("sharedWithMe = true") {
        return file.shared_with_me;
    }
    if q.contains("'root' in parents") {
        return file.parents.iter().any(|p| p == "root");
    }
    if let Some(drive_id) = drive_id {
        return file.parents.iter().any(|p| p == drive_id);
    }
    if let Some(term) = q.split("name contains '").nth(1) {
        let term = term.split('\'').next().unwrap_or("");
        return file.name.to_lowercase().contains(&term.to_lowercase());
    }
    if q.contains("in parents") {
        if let Some(parent) = q.split('\'').nth(1) {
            return file.parents.iter().any(|p| p == parent);
        }
    }
    false
}

fn file_json(file: &DriveMockFile) -> Value {
    let mut value = json!({
        "id": file.id,
        "name": file.name,
        "mimeType": file.mime_type,
        "modifiedTime": "2026-01-02T03:04:05Z",
    });
    if !file.data.is_empty() {
        value["size"] = json!(file.data.len().to_string());
    }
    if let Some(key) = &file.resource_key {
        value["resourceKey"] = json!(key);
    }
    if let Some(target) = &file.shortcut_target {
        value["shortcutDetails"] = json!({
            "targetId": target,
            "targetMimeType": file.shortcut_target_mime,
        });
    }
    value
}

fn parse_range_start(value: &str) -> Option<usize> {
    let value = value.strip_prefix("bytes=")?;
    let start = value.split('-').next()?;
    start.parse().ok()
}
