use crate::models::{
    normalize_base_url, AuthMode, CurrentUser, FileInfo, ListResult, RemoteEntry,
};
use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, RANGE, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;
use url::Url;

const USER_AGENT_VALUE: &str = "OpenListDescargas/1.0 (Linux; es-MX)";

#[derive(Debug, Error)]
pub enum OpenListError {
    #[error("URL base inválida: {0}")]
    InvalidUrl(String),
    #[error("Error de red: {0}")]
    Network(#[from] reqwest::Error),
    #[error("OpenList respondió {code}: {message}")]
    Api { code: i64, message: String },
    #[error("Se requiere iniciar sesión: {0}")]
    AuthRequired(String),
    #[error("Contraseña de carpeta incorrecta o sin permiso")]
    FolderPassword,
    #[error("Respuesta inválida de OpenList: {0}")]
    InvalidResponse(String),
    #[error("{0}")]
    Other(String),
}

impl OpenListError {
    pub fn is_auth(&self) -> bool {
        matches!(self, Self::AuthRequired(_) | Self::Api { code: 401, .. })
    }

    pub fn is_folder_password(&self) -> bool {
        match self {
            Self::FolderPassword => true,
            Self::Api { code: 403, message } => {
                let m = message.to_lowercase();
                m.contains("password") || m.contains("permission") || m.contains("contraseña")
            }
            _ => false,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApiEnvelope<T> {
    code: i64,
    #[serde(default)]
    message: String,
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct LoginData {
    token: String,
}

#[derive(Debug, Deserialize)]
struct ListData {
    #[serde(default)]
    content: Option<Vec<ObjResp>>,
    #[serde(default)]
    total: i64,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    write: bool,
}

#[derive(Debug, Deserialize)]
struct ObjResp {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    is_dir: bool,
    #[serde(default)]
    modified: Option<DateTime<Utc>>,
    #[serde(default)]
    created: Option<DateTime<Utc>>,
    #[serde(default)]
    sign: String,
    #[serde(default, rename = "type")]
    obj_type: i32,
    #[serde(default)]
    raw_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchData {
    #[serde(default)]
    content: Option<Vec<SearchNode>>,
    #[serde(default)]
    total: i64,
}

#[derive(Debug, Deserialize)]
struct SearchNode {
    #[serde(default)]
    parent: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_dir: bool,
    #[serde(default)]
    size: i64,
    #[serde(default, rename = "type")]
    obj_type: i32,
}

#[derive(Debug, Deserialize)]
struct MeData {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    username: String,
    #[serde(default)]
    base_path: String,
    #[serde(default)]
    role: i32,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    otp: bool,
}

#[derive(Clone)]
pub struct OpenListClient {
    http: Client,
    download_http: Client,
    base_url: String,
    auth: AuthMode,
    token: Arc<RwLock<Option<String>>>,
}

impl OpenListClient {
    pub fn new(base_url: &str, auth: AuthMode) -> Result<Self, OpenListError> {
        let base_url = normalize_base_url(base_url);
        if base_url.is_empty() {
            return Err(OpenListError::InvalidUrl("vacía".into()));
        }
        Url::parse(&base_url).map_err(|e| OpenListError::InvalidUrl(e.to_string()))?;
        let http = Client::builder()
            .timeout(Duration::from_secs(45))
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        let download_http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60 * 60 * 12))
            .redirect(reqwest::redirect::Policy::limited(12))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        Ok(Self {
            http,
            download_http,
            base_url,
            auth,
            token: Arc::new(RwLock::new(None)),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth(&self) -> &AuthMode {
        &self.auth
    }

    pub fn download_http(&self) -> &Client {
        &self.download_http
    }

    pub async fn current_token(&self) -> Option<String> {
        self.token.read().await.clone()
    }

    pub async fn ping(&self) -> Result<(), OpenListError> {
        let url = format!("{}/ping", self.base_url);
        let resp = self.http.get(url).send().await?;
        if !resp.status().is_success() {
            return Err(OpenListError::Other(format!(
                "ping HTTP {}",
                resp.status()
            )));
        }
        Ok(())
    }

    pub async fn authenticate(&self) -> Result<CurrentUser, OpenListError> {
        match &self.auth {
            AuthMode::Guest => {
                *self.token.write().await = None;
            }
            AuthMode::Token { token } => {
                *self.token.write().await = Some(token.clone());
            }
            AuthMode::Password {
                username,
                password,
                otp_code,
            } => {
                let token = self.login(username, password, otp_code).await?;
                *self.token.write().await = Some(token);
            }
        }
        self.me().await
    }

    pub async fn login(
        &self,
        username: &str,
        password: &str,
        otp_code: &str,
    ) -> Result<String, OpenListError> {
        let url = format!("{}/api/auth/login", self.base_url);
        let mut body = json!({
            "username": username,
            "password": password,
        });
        if !otp_code.is_empty() {
            body["otp_code"] = json!(otp_code);
        }
        let resp = self.http.post(url).json(&body).send().await?;
        let data: LoginData = parse_api(resp).await?;
        Ok(data.token)
    }

    pub async fn me(&self) -> Result<CurrentUser, OpenListError> {
        let url = format!("{}/api/me", self.base_url);
        let resp = self
            .http
            .get(url)
            .headers(self.auth_headers().await)
            .send()
            .await?;
        let data: MeData = parse_api(resp).await?;
        Ok(CurrentUser {
            id: data.id,
            username: data.username,
            base_path: data.base_path,
            role: data.role,
            disabled: data.disabled,
            otp: data.otp,
        })
    }

    pub async fn list(
        &self,
        path: &str,
        password: &str,
        refresh: bool,
    ) -> Result<ListResult, OpenListError> {
        self.list_page(path, password, refresh, 1, 0).await
    }

    pub async fn list_all(
        &self,
        path: &str,
        password: &str,
        refresh: bool,
    ) -> Result<ListResult, OpenListError> {
        let first = self.list_page(path, password, refresh, 1, 0).await?;
        if first.entries.len() as i64 >= first.total || first.total == 0 {
            return Ok(first);
        }
        // Algunas versiones paginan aunque se pida per_page=0. Hay que volver a
        // recorrer desde la página 1 con un tamaño explícito: si el servidor
        // aplicó su propio tope, la página 2 con per_page=200 ya no coincide.
        let mut entries = Vec::new();
        let mut page = 1;
        let per_page = 200;
        let total = first.total;
        while (entries.len() as i64) < total {
            let next = self
                .list_page(path, password, false, page, per_page)
                .await?;
            if next.entries.is_empty() {
                break;
            }
            entries.extend(next.entries);
            page += 1;
            if page > 10_000 {
                break;
            }
        }
        Ok(ListResult {
            entries,
            total,
            provider: first.provider,
            write: first.write,
        })
    }

    async fn list_page(
        &self,
        path: &str,
        password: &str,
        refresh: bool,
        page: i32,
        per_page: i32,
    ) -> Result<ListResult, OpenListError> {
        let url = format!("{}/api/fs/list", self.base_url);
        let body = json!({
            "path": path,
            "password": password,
            "page": page,
            "per_page": per_page,
            "refresh": refresh,
        });
        let resp = self
            .http
            .post(url)
            .headers(self.auth_headers().await)
            .json(&body)
            .send()
            .await?;
        let data: ListData = parse_api(resp).await.map_err(map_list_error)?;
        let parent = if path.is_empty() { "/" } else { path };
        let entries = data
            .content
            .unwrap_or_default()
            .into_iter()
            .map(|obj| obj_to_entry(parent, obj))
            .collect();
        Ok(ListResult {
            entries,
            total: data.total,
            provider: data.provider,
            write: data.write,
        })
    }

    pub async fn get(&self, path: &str, password: &str) -> Result<FileInfo, OpenListError> {
        let url = format!("{}/api/fs/get", self.base_url);
        let body = json!({
            "path": path,
            "password": password,
        });
        let resp = self
            .http
            .post(url)
            .headers(self.auth_headers().await)
            .json(&body)
            .send()
            .await?;
        let data: ObjResp = parse_api(resp).await.map_err(map_list_error)?;
        let parent = crate::models::parent_remote(path);
        let raw_url = data.raw_url.clone().unwrap_or_default();
        let sign = data.sign.clone();
        Ok(FileInfo {
            entry: obj_to_entry(&parent, data),
            raw_url,
            sign,
            provider: String::new(),
        })
    }

    pub async fn search(
        &self,
        parent: &str,
        keywords: &str,
        password: &str,
    ) -> Result<Vec<RemoteEntry>, OpenListError> {
        let url = format!("{}/api/fs/search", self.base_url);
        let body = json!({
            "parent": parent,
            "keywords": keywords,
            "scope": 0,
            "page": 1,
            "per_page": 100,
            "password": password,
        });
        let resp = self
            .http
            .post(url)
            .headers(self.auth_headers().await)
            .json(&body)
            .send()
            .await?;
        match parse_api::<SearchData>(resp).await {
            Ok(data) => {
                let _ = data.total;
                Ok(data
                    .content
                    .unwrap_or_default()
                    .into_iter()
                    .map(|n| {
                        let path = crate::models::join_remote(&n.parent, &n.name);
                        RemoteEntry {
                            name: n.name,
                            path,
                            size: n.size.max(0) as u64,
                            is_dir: n.is_dir,
                            modified: None,
                            created: None,
                            sign: String::new(),
                            obj_type: n.obj_type,
                            resource_key: String::new(),
                            mime_type: String::new(),
                            export_ext: String::new(),
                            locked: false,
                        }
                    })
                    .collect())
            }
            Err(_) => Ok(Vec::new()),
        }
    }

    /// Construye URL de descarga de respaldo `/d/ruta?sign=`.
    pub fn fallback_download_url(&self, path: &str, sign: &str) -> String {
        let encoded = encode_remote_path(path);
        if sign.is_empty() {
            format!("{}/d{}", self.base_url, encoded)
        } else {
            format!(
                "{}/d{}?sign={}",
                self.base_url,
                encoded,
                urlencoding::encode(sign)
            )
        }
    }

    pub fn proxy_download_url(&self, path: &str, sign: &str) -> String {
        let encoded = encode_remote_path(path);
        if sign.is_empty() {
            format!("{}/p{}", self.base_url, encoded)
        } else {
            format!(
                "{}/p{}?sign={}",
                self.base_url,
                encoded,
                urlencoding::encode(sign)
            )
        }
    }

    pub fn resolve_download_url(&self, info: &FileInfo) -> String {
        if !info.raw_url.is_empty() {
            absolutize(&self.base_url, &info.raw_url)
        } else if !info.sign.is_empty() || !info.entry.sign.is_empty() {
            let sign = if !info.sign.is_empty() {
                &info.sign
            } else {
                &info.entry.sign
            };
            self.fallback_download_url(&info.entry.path, sign)
        } else {
            self.fallback_download_url(&info.entry.path, "")
        }
    }

    pub async fn download_headers_for(&self, url: &str, range_from: Option<u64>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        if self.should_send_auth(url) {
            if let Some(token) = self.current_token().await {
                if let Ok(value) = HeaderValue::from_str(&token) {
                    headers.insert(AUTHORIZATION, value);
                }
            }
        }
        if let Some(from) = range_from {
            if from > 0 {
                if let Ok(value) = HeaderValue::from_str(&format!("bytes={from}-")) {
                    headers.insert(RANGE, value);
                }
            }
        }
        headers
    }

    pub fn should_send_auth(&self, url: &str) -> bool {
        let Ok(target) = Url::parse(url) else {
            return false;
        };
        let Ok(base) = Url::parse(&self.base_url) else {
            return false;
        };
        target.host_str() == base.host_str() && target.port_or_known_default() == base.port_or_known_default()
    }

    async fn auth_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(token) = self.current_token().await {
            if !token.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&token) {
                    headers.insert(AUTHORIZATION, value);
                }
            }
        }
        headers
    }
}

fn obj_to_entry(parent: &str, obj: ObjResp) -> RemoteEntry {
    let path = crate::models::join_remote(parent, &obj.name);
    RemoteEntry {
        name: obj.name,
        path,
        size: obj.size.max(0) as u64,
        is_dir: obj.is_dir,
        modified: obj.modified,
        created: obj.created,
        sign: obj.sign,
        obj_type: obj.obj_type,
        resource_key: String::new(),
        mime_type: String::new(),
        export_ext: String::new(),
        locked: false,
    }
}

fn encode_remote_path(path: &str) -> String {
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    path.split('/')
        .map(|seg| {
            if seg.is_empty() {
                String::new()
            } else {
                urlencoding::encode(seg).into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn absolutize(base: &str, raw: &str) -> String {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with('/') {
        if let Ok(url) = Url::parse(base) {
            format!(
                "{}://{}{}",
                url.scheme(),
                url.host_str().unwrap_or(""),
                match url.port() {
                    Some(p) => format!(":{p}{raw}"),
                    None => raw.to_string(),
                }
            )
        } else {
            format!("{base}{raw}")
        }
    } else {
        format!("{base}/{raw}")
    }
}

fn map_list_error(err: OpenListError) -> OpenListError {
    if err.is_folder_password() {
        OpenListError::FolderPassword
    } else if err.is_auth() {
        match err {
            OpenListError::Api { message, .. } => OpenListError::AuthRequired(message),
            other => other,
        }
    } else {
        err
    }
}

async fn parse_api<T: for<'de> Deserialize<'de>>(
    resp: reqwest::Response,
) -> Result<T, OpenListError> {
    let status = resp.status();
    let bytes = resp.bytes().await?;
    if bytes.is_empty() {
        return Err(OpenListError::InvalidResponse(format!(
            "cuerpo vacío (HTTP {status})"
        )));
    }
    let envelope: ApiEnvelope<T> = serde_json::from_slice(&bytes).map_err(|e| {
        OpenListError::InvalidResponse(format!(
            "{e}; HTTP {status}; cuerpo: {}",
            String::from_utf8_lossy(&bytes)
                .chars()
                .take(180)
                .collect::<String>()
        ))
    })?;
    if envelope.code == 401 || status == StatusCode::UNAUTHORIZED {
        return Err(OpenListError::AuthRequired(envelope.message));
    }
    if envelope.code == 403 {
        return Err(OpenListError::Api {
            code: 403,
            message: envelope.message,
        });
    }
    if envelope.code != 200 {
        return Err(OpenListError::Api {
            code: envelope.code,
            message: envelope.message,
        });
    }
    envelope
        .data
        .ok_or_else(|| OpenListError::InvalidResponse("data nula".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_path_conserva_diagonales() {
        assert_eq!(encode_remote_path("/a b/c"), "/a%20b/c");
    }

    #[test]
    fn auth_solo_al_mismo_host() {
        let client = OpenListClient::new("http://127.0.0.1:5244", AuthMode::Guest).unwrap();
        assert!(client.should_send_auth("http://127.0.0.1:5244/d/x"));
        assert!(!client.should_send_auth("https://cdn.example.com/file"));
    }
}
