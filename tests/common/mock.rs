//! Servidor HTTP de prueba compatible con la API de OpenList.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
pub struct MockFile {
    pub path: String,
    pub data: Vec<u8>,
    pub sign: String,
}

#[derive(Clone, Debug)]
pub struct MockFolder {
    pub path: String,
    pub password: Option<String>,
}

#[derive(Clone)]
pub struct MockConfig {
    pub username: String,
    pub password: String,
    pub token: String,
    pub guest_enabled: bool,
    pub require_sign: bool,
    pub redirect_downloads: bool,
    pub page_size_cap: Option<usize>,
    pub chunk_delay_ms: u64,
    pub files: Vec<MockFile>,
    pub folders: Vec<MockFolder>,
}

impl Default for MockConfig {
    fn default() -> Self {
        Self {
            username: "admin".into(),
            password: "secreto".into(),
            token: "jwt-token-prueba".into(),
            guest_enabled: true,
            require_sign: false,
            redirect_downloads: false,
            page_size_cap: None,
            chunk_delay_ms: 0,
            files: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl MockConfig {
    pub fn with_sample_tree() -> Self {
        let mut cfg = Self::default();
        cfg.folders = vec![
            MockFolder {
                path: "/docs".into(),
                password: None,
            },
            MockFolder {
                path: "/docs/nested".into(),
                password: None,
            },
            MockFolder {
                path: "/privado".into(),
                password: Some("clave".into()),
            },
        ];
        cfg.files = vec![
            file("/readme.txt", b"hola openlist"),
            file("/docs/guia.txt", b"guia de usuario"),
            file("/docs/nested/nota.txt", b"nota anidada"),
            file("/privado/secreto.bin", &[7u8; 64]),
            file("/grande.bin", &vec![9u8; 32 * 1024]),
        ];
        cfg
    }
}

fn file(path: &str, data: &[u8]) -> MockFile {
    MockFile {
        path: path.into(),
        data: data.to_vec(),
        sign: format!("firma-{}", path.replace('/', "_")),
    }
}

#[derive(Clone)]
struct AppState {
    cfg: Arc<MockConfig>,
    inflight: Arc<AtomicUsize>,
    max_inflight: Arc<AtomicUsize>,
    range_hits: Arc<AtomicUsize>,
    auth_failures: Arc<AtomicUsize>,
    downloads: Arc<Mutex<Vec<String>>>,
}

pub struct MockHandle {
    pub addr: SocketAddr,
    pub base_url: String,
    inflight: Arc<AtomicUsize>,
    max_inflight: Arc<AtomicUsize>,
    range_hits: Arc<AtomicUsize>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl MockHandle {
    pub fn current_inflight(&self) -> usize {
        self.inflight.load(Ordering::SeqCst)
    }

    pub fn max_inflight(&self) -> usize {
        self.max_inflight.load(Ordering::SeqCst)
    }

    pub fn range_hits(&self) -> usize {
        self.range_hits.load(Ordering::SeqCst)
    }

    pub fn reset_max_inflight(&self) {
        self.max_inflight
            .store(self.inflight.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

impl Drop for MockHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn spawn_mock(cfg: MockConfig) -> MockHandle {
    let inflight = Arc::new(AtomicUsize::new(0));
    let max_inflight = Arc::new(AtomicUsize::new(0));
    let range_hits = Arc::new(AtomicUsize::new(0));
    let state = AppState {
        cfg: Arc::new(cfg),
        inflight: inflight.clone(),
        max_inflight: max_inflight.clone(),
        range_hits: range_hits.clone(),
        auth_failures: Arc::new(AtomicUsize::new(0)),
        downloads: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/ping", get(|| async { "pong" }))
        .route("/api/auth/login", post(login))
        .route("/api/me", get(me))
        .route("/api/fs/list", post(fs_list))
        .route("/api/fs/get", post(fs_get))
        .route("/api/fs/search", post(fs_search))
        .route("/d/*path", get(download))
        .route("/p/*path", get(download))
        .route("/cdn/*path", get(cdn_download))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await
            .ok();
    });
    MockHandle {
        addr,
        base_url: format!("http://{addr}"),
        inflight,
        max_inflight,
        range_hits,
        shutdown: Some(tx),
    }
}

fn api_ok(data: Value) -> Json<Value> {
    Json(json!({"code": 200, "message": "success", "data": data}))
}

fn api_err(code: i64, message: &str) -> Json<Value> {
    Json(json!({"code": code, "message": message, "data": null}))
}

fn check_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Json<Value>> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if token.is_empty() {
        if state.cfg.guest_enabled {
            return Ok(());
        }
        state.auth_failures.fetch_add(1, Ordering::SeqCst);
        return Err(api_err(401, "Guest user is disabled, login please"));
    }
    if token == state.cfg.token {
        Ok(())
    } else {
        state.auth_failures.fetch_add(1, Ordering::SeqCst);
        Err(api_err(401, "token is invalidated"))
    }
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

async fn login(State(state): State<AppState>, Json(req): Json<LoginReq>) -> Json<Value> {
    if req.username == state.cfg.username && req.password == state.cfg.password {
        api_ok(json!({"token": state.cfg.token}))
    } else {
        api_err(401, "Invalid username or password")
    }
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Json<Value> {
    if let Err(err) = check_auth(&state, &headers) {
        return err;
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if token.is_empty() {
        api_ok(json!({
            "id": 0,
            "username": "guest",
            "base_path": "/",
            "role": 0,
            "disabled": false,
            "otp": false
        }))
    } else {
        api_ok(json!({
            "id": 1,
            "username": state.cfg.username,
            "base_path": "/",
            "role": 2,
            "disabled": false,
            "otp": false
        }))
    }
}

#[derive(Deserialize)]
struct ListReq {
    #[serde(default)]
    path: String,
    #[serde(default)]
    password: String,
    #[serde(default = "one")]
    page: i32,
    #[serde(default)]
    per_page: i32,
}

fn one() -> i32 {
    1
}

fn normalize_path(path: &str) -> String {
    let p = if path.is_empty() { "/" } else { path };
    if p != "/" {
        p.trim_end_matches('/').to_string()
    } else {
        "/".into()
    }
}

fn folder_password<'a>(cfg: &'a MockConfig, path: &str) -> Option<&'a str> {
    let mut current = normalize_path(path);
    loop {
        if let Some(folder) = cfg.folders.iter().find(|f| f.path == current) {
            if let Some(pw) = &folder.password {
                return Some(pw.as_str());
            }
        }
        if current == "/" {
            break;
        }
        current = parent(&current);
    }
    None
}

fn parent(path: &str) -> String {
    let path = path.trim_end_matches('/');
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].to_string(),
    }
}

fn children(cfg: &MockConfig, dir: &str) -> Vec<Value> {
    let dir = normalize_path(dir);
    let prefix = if dir == "/" {
        "/".to_string()
    } else {
        format!("{dir}/")
    };
    let mut names: HashMap<String, Value> = HashMap::new();
    for folder in &cfg.folders {
        if let Some(rest) = folder.path.strip_prefix(&prefix) {
            if !rest.is_empty() && !rest.contains('/') {
                names.insert(
                    rest.to_string(),
                    json!({
                        "name": rest,
                        "size": 0,
                        "is_dir": true,
                        "modified": "2024-05-17T13:47:55Z",
                        "created": "2024-05-17T13:47:47Z",
                        "sign": "",
                        "thumb": "",
                        "type": 1
                    }),
                );
            }
        }
    }
    for file in &cfg.files {
        if let Some(rest) = file.path.strip_prefix(&prefix) {
            if !rest.is_empty() && !rest.contains('/') {
                names.insert(
                    rest.to_string(),
                    json!({
                        "name": rest,
                        "size": file.data.len(),
                        "is_dir": false,
                        "modified": "2024-06-01T10:00:00Z",
                        "created": "2024-06-01T09:00:00Z",
                        "sign": file.sign,
                        "thumb": "",
                        "type": 0
                    }),
                );
            }
        }
    }
    let mut items: Vec<Value> = names.into_values().collect();
    items.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or("")
            .cmp(b["name"].as_str().unwrap_or(""))
    });
    items
}

async fn fs_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ListReq>,
) -> Json<Value> {
    if let Err(err) = check_auth(&state, &headers) {
        return err;
    }
    let path = normalize_path(&req.path);
    if let Some(expected) = folder_password(&state.cfg, &path) {
        if req.password != expected {
            return api_err(403, "password is incorrect or you have no permission");
        }
    }
    let mut items = children(&state.cfg, &path);
    let total = items.len() as i64;
    let page = if req.page < 1 { 1 } else { req.page };
    let per_page = if req.per_page < 1 {
        state.cfg.page_size_cap.unwrap_or(items.len().max(1)) as i32
    } else {
        req.per_page
    };
    let start = ((page - 1) * per_page) as usize;
    if start >= items.len() {
        items.clear();
    } else {
        let end = (start + per_page as usize).min(items.len());
        items = items[start..end].to_vec();
    }
    api_ok(json!({
        "content": items,
        "total": total,
        "readme": "",
        "header": "",
        "write": true,
        "provider": "Mock"
    }))
}

#[derive(Deserialize)]
struct GetReq {
    path: String,
    #[serde(default)]
    password: String,
}

async fn fs_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<GetReq>,
) -> Json<Value> {
    if let Err(err) = check_auth(&state, &headers) {
        return err;
    }
    let path = normalize_path(&req.path);
    if let Some(expected) = folder_password(&state.cfg, &path) {
        if req.password != expected {
            return api_err(403, "password is incorrect or you have no permission");
        }
    }
    if let Some(file) = state.cfg.files.iter().find(|f| f.path == path) {
        let name = path.rsplit('/').next().unwrap_or(&path);
        let raw = if state.cfg.redirect_downloads {
            format!("/cdn{}", path)
        } else {
            format!("/d{}?sign={}", path, file.sign)
        };
        return api_ok(json!({
            "name": name,
            "size": file.data.len(),
            "is_dir": false,
            "modified": "2024-06-01T10:00:00Z",
            "created": "2024-06-01T09:00:00Z",
            "sign": file.sign,
            "thumb": "",
            "type": 0,
            "raw_url": raw,
            "readme": "",
            "header": "",
            "provider": "Mock",
            "related": null
        }));
    }
    if state.cfg.folders.iter().any(|f| f.path == path) || path == "/" {
        let name = if path == "/" {
            "/".into()
        } else {
            path.rsplit('/').next().unwrap_or(&path).to_string()
        };
        return api_ok(json!({
            "name": name,
            "size": 0,
            "is_dir": true,
            "modified": "2024-06-01T10:00:00Z",
            "created": "2024-06-01T09:00:00Z",
            "sign": "",
            "type": 1,
            "raw_url": "",
            "provider": "Mock"
        }));
    }
    api_err(500, "object not found")
}

#[derive(Deserialize)]
struct SearchReq {
    #[serde(default)]
    parent: String,
    #[serde(default)]
    keywords: String,
}

async fn fs_search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SearchReq>,
) -> Json<Value> {
    if let Err(err) = check_auth(&state, &headers) {
        return err;
    }
    let parent = normalize_path(&req.parent);
    let kw = req.keywords.to_lowercase();
    let mut content = Vec::new();
    for folder in &state.cfg.folders {
        if folder.path.starts_with(&parent) || parent == "/" {
            let name = folder.path.rsplit('/').next().unwrap_or("");
            if name.to_lowercase().contains(&kw) {
                content.push(json!({
                    "parent": parent_of(&folder.path),
                    "name": name,
                    "is_dir": true,
                    "size": 0,
                    "type": 1
                }));
            }
        }
    }
    for file in &state.cfg.files {
        if file.path.starts_with(&parent) || parent == "/" {
            let name = file.path.rsplit('/').next().unwrap_or("");
            if name.to_lowercase().contains(&kw) {
                content.push(json!({
                    "parent": parent_of(&file.path),
                    "name": name,
                    "is_dir": false,
                    "size": file.data.len(),
                    "type": 0
                }));
            }
        }
    }
    api_ok(json!({"content": content, "total": content.len()}))
}

fn parent_of(path: &str) -> String {
    parent(path)
}

#[derive(Deserialize)]
struct SignQuery {
    sign: Option<String>,
}

async fn download(
    State(state): State<AppState>,
    Path(path): Path<String>,
    Query(query): Query<SignQuery>,
    headers: HeaderMap,
) -> Response {
    let full = normalize_path(&format!("/{}", path.trim_start_matches('/')));
    serve_file(&state, &full, query.sign.as_deref(), &headers, true).await
}

async fn cdn_download(
    State(state): State<AppState>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    let full = normalize_path(&format!("/{}", path.trim_start_matches('/')));
    serve_file(&state, &full, None, &headers, false).await
}

async fn serve_file(
    state: &AppState,
    path: &str,
    sign: Option<&str>,
    headers: &HeaderMap,
    check_sign: bool,
) -> Response {
    let Some(file) = state.cfg.files.iter().find(|f| f.path == path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if check_sign && (state.cfg.require_sign || !file.sign.is_empty() && state.cfg.require_sign) {
        if sign != Some(file.sign.as_str()) {
            return (StatusCode::UNAUTHORIZED, "invalid sign").into_response();
        }
    }
    if state.cfg.redirect_downloads && check_sign {
        return Redirect::temporary(&format!("/cdn{path}")).into_response();
    }

    let current = state.inflight.fetch_add(1, Ordering::SeqCst) + 1;
    state.max_inflight.fetch_max(current, Ordering::SeqCst);
    state.downloads.lock().await.push(path.to_string());

    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_range_start);
    if range.is_some() {
        state.range_hits.fetch_add(1, Ordering::SeqCst);
    }
    let start = range.unwrap_or(0) as usize;
    if start > file.data.len() {
        state.inflight.fetch_sub(1, Ordering::SeqCst);
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }
    let slice = file.data[start..].to_vec();
    let delay = state.cfg.chunk_delay_ms;
    let inflight = state.inflight.clone();
    let stream = async_stream_chunks(slice, delay, inflight);
    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", path.rsplit('/').next().unwrap_or("file")),
        );
    if start > 0 {
        builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!(
                "bytes {}-{}/{}",
                start,
                file.data.len().saturating_sub(1),
                file.data.len()
            ),
        );
    } else {
        builder = builder.status(StatusCode::OK);
    }
    builder.body(Body::from_stream(stream)).unwrap()
}

fn parse_range_start(value: &str) -> Option<u64> {
    let value = value.strip_prefix("bytes=")?;
    let start = value.split('-').next()?;
    start.parse().ok()
}

fn async_stream_chunks(
    data: Vec<u8>,
    delay_ms: u64,
    inflight: Arc<AtomicUsize>,
) -> impl futures_util::Stream<Item = Result<axum::body::Bytes, std::io::Error>> {
    async_stream_impl(data, delay_ms, inflight)
}

fn async_stream_impl(
    data: Vec<u8>,
    delay_ms: u64,
    inflight: Arc<AtomicUsize>,
) -> impl futures_util::Stream<Item = Result<axum::body::Bytes, std::io::Error>> {
    let chunks: Vec<Vec<u8>> = if data.is_empty() {
        vec![Vec::new()]
    } else {
        data.chunks(1024).map(|c| c.to_vec()).collect()
    };
    futures_util::stream::unfold(
        (chunks.into_iter(), delay_ms, inflight, false),
        |(mut iter, delay_ms, inflight, done)| async move {
            if done {
                return None;
            }
            match iter.next() {
                Some(chunk) => {
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    Some((
                        Ok(axum::body::Bytes::from(chunk)),
                        (iter, delay_ms, inflight, false),
                    ))
                }
                None => {
                    inflight.fetch_sub(1, Ordering::SeqCst);
                    None
                }
            }
        },
    )
}
