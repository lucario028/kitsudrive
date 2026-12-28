//! Servidor HTTP de prueba compatible con KumoYami API v1.

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct KumoMockConfig {
    pub token: String,
    pub password_folder: Option<String>,
    pub files: Vec<KumoFile>,
    pub chunk_delay_ms: u64,
}

#[derive(Clone)]
pub struct KumoFile {
    pub path: String,
    pub is_dir: bool,
    pub data: Vec<u8>,
    pub locked: bool,
}

impl Default for KumoMockConfig {
    fn default() -> Self {
        Self {
            token: "kumo-token".into(),
            password_folder: Some("secreto".into()),
            chunk_delay_ms: 0,
            files: vec![
                dir("/Anime"),
                dir("/Anime/Temp"),
                file("/Anime/Temp/cap.mkv", b"episodio"),
                file("/readme.txt", b"hola kumo"),
                dir("/Privado"),
                file("/Privado/dato.txt", b"privado"),
                file("/grande.bin", &vec![3u8; 16 * 1024]),
            ],
        }
    }
}

fn dir(path: &str) -> KumoFile {
    KumoFile {
        path: path.into(),
        is_dir: true,
        data: Vec::new(),
        locked: path == "/Privado",
    }
}

fn file(path: &str, data: &[u8]) -> KumoFile {
    KumoFile {
        path: path.into(),
        is_dir: false,
        data: data.to_vec(),
        locked: path.starts_with("/Privado"),
    }
}

struct MockState {
    cfg: KumoMockConfig,
    unlocked: Mutex<bool>,
    device_polls: AtomicUsize,
    range_hits: AtomicUsize,
    last_accept_language: Mutex<String>,
    public_base: Mutex<String>,
    saw_bearer: AtomicUsize,
}

pub struct KumoMockHandle {
    pub base_url: String,
    pub directory_base: String,
    state: Arc<MockState>,
}

impl KumoMockHandle {
    pub fn range_hits(&self) -> usize {
        self.state.range_hits.load(Ordering::SeqCst)
    }
    pub fn accept_language(&self) -> String {
        self.state.last_accept_language.lock().unwrap().clone()
    }
    pub fn saw_bearer(&self) -> bool {
        self.state.saw_bearer.load(Ordering::SeqCst) > 0
    }
}

pub async fn spawn_kumo_mock(cfg: KumoMockConfig) -> KumoMockHandle {
    let state = Arc::new(MockState {
        cfg,
        unlocked: Mutex::new(false),
        device_polls: AtomicUsize::new(0),
        range_hits: AtomicUsize::new(0),
        last_accept_language: Mutex::new(String::new()),
        public_base: Mutex::new(String::new()),
        saw_bearer: AtomicUsize::new(0),
    });
    let app = Router::new()
        .route("/v1/directory/:code", get(directory))
        .route("/api/v1/info/", get(info))
        .route("/api/v1/me/", get(me))
        .route("/api/v1/auth/device/", post(device))
        .route("/api/v1/auth/password/", post(password_login))
        .route("/api/v1/auth/logout/", post(logout))
        .route("/api/v1/files/list/", get(files_list))
        .route("/api/v1/files/search/", get(files_search))
        .route("/api/v1/files/unlock/", post(files_unlock))
        .route("/api/v1/files/download/", get(files_download))
        .route("/api/v1/libraries/", get(libraries))
        .route("/api/v1/browse/", get(browse))
        .route("/api/v1/search/", get(library_search))
        .route("/api/v1/title/", get(title))
        .route("/api/v1/downloads/", get(library_download))
        .route("/api/v1/unlock/", post(library_unlock))
        .route("/api/v1/media/file/", get(media))
        .route("/api/v1/info", get(missing_slash))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    *state.public_base.lock().unwrap() = base.clone();
    KumoMockHandle {
        directory_base: base.clone(),
        base_url: base,
        state,
    }
}

async fn missing_slash() -> impl IntoResponse {
    (
        StatusCode::PERMANENT_REDIRECT,
        [(header::LOCATION, "/api/v1/info/")],
        "redir",
    )
}

async fn directory(
    State(state): State<Arc<MockState>>,
    axum::extract::Path(_code): axum::extract::Path<String>,
) -> impl IntoResponse {
    let base = state.public_base.lock().unwrap().clone();
    Json(json!({
        "name": "Kumo Demo",
        "urls": { "files": base, "library": base },
        "reachable": { "files": true, "library": true },
        "version": "0.1.4"
    }))
}

async fn info(State(state): State<Arc<MockState>>, headers: HeaderMap) -> impl IntoResponse {
    remember_lang(&state, &headers).await;
    Json(json!({
        "name": "KumoYami",
        "version": "0.1.4",
        "api": 1,
        "library": true,
        "users": true,
        "files": true,
        "anonymous": "all",
        "signIn": { "password": true, "passkey": false, "device": true, "patreon": true }
    }))
}

async fn me(State(state): State<Arc<MockState>>, headers: HeaderMap) -> impl IntoResponse {
    remember_lang(&state, &headers).await;
    if !authorized(&state, &headers) {
        return err(
            StatusCode::UNAUTHORIZED,
            "auth",
            "Hace falta iniciar sesión",
        );
    }
    Json(json!({"name":"Usuario Kumo"})).into_response()
}

async fn device(State(state): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("");
    if action == "start" {
        return Json(json!({
            "userCode": "BCDF-GHJK",
            "deviceCode": "dev-1",
            "verificationUri": "https://kumoyami.example/device",
            "verificationUriComplete": "https://kumoyami.example/device?code=BCDF-GHJK",
            "interval": 1
        }))
        .into_response();
    }
    let polls = state.device_polls.fetch_add(1, Ordering::SeqCst);
    if polls == 0 {
        Json(json!({"status":"pending"})).into_response()
    } else {
        Json(json!({"status":"approved","token": state.cfg.token})).into_response()
    }
}

async fn password_login(Json(body): Json<Value>) -> impl IntoResponse {
    if body.get("username").and_then(|v| v.as_str()) == Some("ana")
        && body.get("password").and_then(|v| v.as_str()) == Some("clave")
    {
        Json(json!({"token":"kumo-token"})).into_response()
    } else {
        err(StatusCode::UNAUTHORIZED, "auth", "Credenciales incorrectas")
    }
}

async fn logout() -> impl IntoResponse {
    Json(json!({"ok": true}))
}

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
    q: Option<String>,
    query: Option<String>,
    library: Option<String>,
    ks: Option<String>,
}

async fn files_list(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<PathQuery>,
) -> impl IntoResponse {
    remember_lang(&state, &headers).await;
    let path = query.path.unwrap_or_else(|| "/".into());
    if path.starts_with("/Privado") && !*state.unlocked.lock().unwrap() {
        return err(
            StatusCode::FORBIDDEN,
            "password",
            "Hace falta la contraseña",
        );
    }
    let items: Vec<Value> = children(&state.cfg, &path)
        .into_iter()
        .map(|f| file_json(&f))
        .collect();
    Json(json!({ "items": items })).into_response()
}

async fn files_search(
    State(state): State<Arc<MockState>>,
    Query(query): Query<PathQuery>,
) -> impl IntoResponse {
    let q = query.q.or(query.query).unwrap_or_default().to_lowercase();
    let items: Vec<Value> = state
        .cfg
        .files
        .iter()
        .filter(|f| f.path.to_lowercase().contains(&q))
        .map(file_json)
        .collect();
    Json(json!({ "files": items })).into_response()
}

async fn files_unlock(
    State(state): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if state.cfg.password_folder.as_deref() == Some(password) {
        *state.unlocked.lock().unwrap() = true;
        Json(json!({"ok":true})).into_response()
    } else {
        err(StatusCode::FORBIDDEN, "password", "Contraseña incorrecta")
    }
}

async fn files_download(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<PathQuery>,
) -> Response {
    let path = query.path.unwrap_or_default();
    let Some(file) = state.cfg.files.iter().find(|f| f.path == path && !f.is_dir) else {
        return err(StatusCode::NOT_FOUND, "not_found", "No existe");
    };
    if path.ends_with("readme.txt") {
        return Json(json!({
            "downloadUrl": format!("/api/v1/media/file/?path={}&ks=firma", urlencoding::encode(&path)),
            "size": file.data.len()
        }))
        .into_response();
    }
    if path.ends_with("cap.mkv") {
        let location = format!(
            "/api/v1/media/file/?path={}&ks=firma",
            urlencoding::encode(&path)
        );
        return Response::builder()
            .status(StatusCode::TEMPORARY_REDIRECT)
            .header(header::LOCATION, location)
            .body(Body::empty())
            .unwrap();
    }
    serve_bytes(&state, &headers, &file.data).await
}

async fn media(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<PathQuery>,
) -> Response {
    if query.ks.as_deref() != Some("firma") {
        return err(StatusCode::FORBIDDEN, "forbidden", "Firma inválida");
    }
    let path = query.path.unwrap_or_default();
    let Some(file) = state.cfg.files.iter().find(|f| f.path == path) else {
        return err(StatusCode::NOT_FOUND, "not_found", "No existe");
    };
    serve_bytes(&state, &headers, &file.data).await
}

async fn libraries() -> impl IntoResponse {
    Json(json!({
        "libraries": [
            {"id":"series","name":"Series","type":"library"},
            {"id":"pelis","title":"Películas","kind":"library","locked":"password"}
        ]
    }))
}

async fn browse(Query(query): Query<PathQuery>) -> impl IntoResponse {
    let library = query.library.unwrap_or_default();
    if library == "series" {
        Json(json!({
            "data": { "entries": [
                {"title":"3 Body Problem","path":"/Series/3 Body Problem (2024)","type":"series"}
            ]}
        }))
        .into_response()
    } else {
        Json(json!({"items":[]})).into_response()
    }
}

async fn library_search(Query(query): Query<PathQuery>) -> impl IntoResponse {
    let q = query.q.or(query.query).unwrap_or_default().to_lowercase();
    let mut items = Vec::new();
    if "3 body problem".contains(&q) || q.contains("body") {
        items.push(json!({
            "title":"3 Body Problem",
            "path":"/Series/3 Body Problem (2024)",
            "type":"series"
        }));
    }
    Json(json!({ "results": items }))
}

async fn title(Query(query): Query<PathQuery>) -> impl IntoResponse {
    let path = query.path.unwrap_or_default();
    Json(json!({
        "title": path,
        "children": [
            {"name":"episodio.mkv","path": format!("{path}/episodio.mkv"), "size": 8, "isDir": false}
        ]
    }))
}

async fn library_download(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Query(query): Query<PathQuery>,
) -> Response {
    let path = query.path.unwrap_or_default();
    if path.ends_with("episodio.mkv") {
        return serve_bytes(&state, &headers, b"episodio").await;
    }
    err(StatusCode::NOT_FOUND, "not_found", "No existe")
}

async fn library_unlock(Json(body): Json<Value>) -> impl IntoResponse {
    if body.get("password").and_then(|v| v.as_str()) == Some("secreto") {
        Json(json!({"ok":true})).into_response()
    } else {
        err(StatusCode::FORBIDDEN, "password", "Contraseña incorrecta")
    }
}

async fn serve_bytes(state: &MockState, headers: &HeaderMap, data: &[u8]) -> Response {
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.split('-').next())
        .and_then(|v| v.parse::<usize>().ok());
    if range.is_some() {
        state.range_hits.fetch_add(1, Ordering::SeqCst);
    }
    if state.cfg.chunk_delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(state.cfg.chunk_delay_ms)).await;
    }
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
            .body(Body::from(slice))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(data.to_vec()))
            .unwrap()
    }
}

fn children(cfg: &KumoMockConfig, dir: &str) -> Vec<KumoFile> {
    let dir = if dir == "/" {
        ""
    } else {
        dir.trim_end_matches('/')
    };
    cfg.files
        .iter()
        .filter(|f| {
            let parent = parent_of(&f.path);
            if dir.is_empty() {
                parent == "/"
            } else {
                parent == dir
            }
        })
        .cloned()
        .collect()
}

fn parent_of(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].to_string(),
    }
}

fn file_json(file: &KumoFile) -> Value {
    json!({
        "name": file.path.rsplit('/').next().unwrap_or(&file.path),
        "path": file.path,
        "isDir": file.is_dir,
        "size": file.data.len(),
        "locked": file.locked,
        "type": if file.is_dir { "folder" } else { "file" }
    })
}

fn authorized(state: &MockState, headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == format!("Bearer {}", state.cfg.token))
        .unwrap_or(false)
}

async fn remember_lang(state: &MockState, headers: &HeaderMap) {
    if let Some(lang) = headers.get("accept-language").and_then(|v| v.to_str().ok()) {
        *state.last_accept_language.lock().unwrap() = lang.to_string();
    }
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("Bearer "))
        .unwrap_or(false)
    {
        state.saw_bearer.fetch_add(1, Ordering::SeqCst);
    }
}

fn err(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({"error": message, "code": code}))).into_response()
}
