//! Cliente de KumoYami API v1 (Archivos y Biblioteca).

use crate::models::{join_remote, RemoteEntry};
use chrono::{TimeZone, Utc};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT_LANGUAGE, AUTHORIZATION, RANGE, USER_AGENT};
use reqwest::redirect::Policy;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;
use url::Url;

const USER_AGENT_VALUE: &str = "OpenListDescargas/1.0 (Linux; es-MX)";
pub const DEFAULT_DIRECTORY: &str = "https://licenses.kumoyami.com";

#[derive(Debug, Error)]
pub enum KumoError {
    #[error("URL de KumoYami inválida: {0}")]
    InvalidUrl(String),
    #[error("Error de red con KumoYami: {0}")]
    Network(#[from] reqwest::Error),
    #[error("{message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("Esta carpeta o biblioteca pide contraseña")]
    Password,
    #[error("{0}")]
    Other(String),
}

impl KumoError {
    pub fn is_password(&self) -> bool {
        matches!(self, Self::Password)
            || matches!(self, Self::Api { code, .. } if code == "password")
    }

    pub fn is_auth(&self) -> bool {
        match self {
            Self::Api { status: 401, .. } => true,
            Self::Api { code, .. } if code == "auth" => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct KumoEndpoints {
    pub directory_base: String,
}

impl Default for KumoEndpoints {
    fn default() -> Self {
        Self {
            directory_base: DEFAULT_DIRECTORY.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KumoInfo {
    pub name: String,
    pub version: String,
    pub files: bool,
    pub library: bool,
    pub anonymous: String,
    pub device: bool,
    pub patreon: bool,
    pub password: bool,
}

#[derive(Debug, Clone)]
pub struct DirectoryInfo {
    pub name: String,
    pub files_url: String,
    pub library_url: String,
}

#[derive(Debug, Clone)]
pub struct DeviceStart {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub interval: u64,
}

#[derive(Debug, Clone)]
pub enum DevicePoll {
    Pending,
    Approved { token: String },
    Denied(String),
}

#[derive(Debug, Clone)]
pub struct DownloadTarget {
    pub url: String,
    pub send_auth: bool,
    pub size: u64,
}

#[derive(Clone)]
pub struct KumoClient {
    http: reqwest::Client,
    resolve_http: reqwest::Client,
    download_http: reqwest::Client,
    files_base: String,
    library_base: String,
    token: Arc<RwLock<String>>,
}

impl KumoClient {
    pub fn new(files_base: &str, library_base: &str, token: impl Into<String>) -> Result<Self, KumoError> {
        let files_base = normalize_server_url(files_base)?;
        let library_base = if library_base.trim().is_empty() {
            files_base.clone()
        } else {
            normalize_server_url(library_base)?
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .connect_timeout(Duration::from_secs(15))
            .redirect(Policy::limited(8))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        let resolve_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .connect_timeout(Duration::from_secs(15))
            .redirect(Policy::none())
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        let download_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60 * 60 * 12))
            .redirect(Policy::limited(8))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        Ok(Self {
            http,
            resolve_http,
            download_http,
            files_base,
            library_base,
            token: Arc::new(RwLock::new(token.into())),
        })
    }

    pub fn files_base(&self) -> &str {
        &self.files_base
    }

    pub fn library_base(&self) -> &str {
        &self.library_base
    }

    pub fn download_http(&self) -> &reqwest::Client {
        &self.download_http
    }

    pub async fn token(&self) -> String {
        self.token.read().await.clone()
    }

    pub async fn set_token(&self, token: String) {
        *self.token.write().await = token;
    }

    pub async fn info(&self) -> Result<KumoInfo, KumoError> {
        let value = self.get_json(&self.files_base, "/info/", &[]).await?;
        Ok(KumoInfo {
            name: str_field(&value, &["name"]).unwrap_or_else(|| "KumoYami".into()),
            version: str_field(&value, &["version"]).unwrap_or_default(),
            files: bool_field(&value, &["files"]).unwrap_or(true),
            library: bool_field(&value, &["library"]).unwrap_or(false),
            anonymous: str_field(&value, &["anonymous"]).unwrap_or_default(),
            device: value
                .pointer("/signIn/device")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            patreon: value
                .pointer("/signIn/patreon")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            password: value
                .pointer("/signIn/password")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        })
    }

    pub async fn me_label(&self) -> Result<String, KumoError> {
        match self.get_json(&self.files_base, "/me/", &[]).await {
            Ok(value) => Ok(str_field(&value, &["name", "username", "displayName", "email"])
                .unwrap_or_else(|| "KumoYami".into())),
            Err(_) => {
                let info = self.info().await?;
                Ok(info.name)
            }
        }
    }

    pub async fn start_device_login(&self) -> Result<DeviceStart, KumoError> {
        let value = self
            .post_json(
                &self.files_base,
                "/auth/device/",
                json!({
                    "action": "start",
                    "device": { "name": "Descargas OpenList", "platform": "linux" }
                }),
            )
            .await?;
        let user_code = str_field(&value, &["userCode", "user_code", "code"])
            .ok_or_else(|| KumoError::Other("KumoYami no devolvió userCode".into()))?;
        let device_code = str_field(&value, &["deviceCode", "device_code"])
            .ok_or_else(|| KumoError::Other("KumoYami no devolvió deviceCode".into()))?;
        let verification_uri = str_field(&value, &["verificationUri", "verification_uri", "url"])
            .unwrap_or_default();
        let verification_uri_complete = str_field(
            &value,
            &["verificationUriComplete", "verification_uri_complete"],
        )
        .unwrap_or_else(|| verification_uri.clone());
        let interval = value
            .get("interval")
            .and_then(|v| v.as_u64())
            .unwrap_or(5)
            .max(1);
        Ok(DeviceStart {
            user_code,
            device_code,
            verification_uri,
            verification_uri_complete,
            interval,
        })
    }

    pub async fn poll_device_login(&self, device_code: &str) -> Result<DevicePoll, KumoError> {
        let value = self
            .post_json(
                &self.files_base,
                "/auth/device/",
                json!({ "action": "poll", "deviceCode": device_code }),
            )
            .await?;
        let status = str_field(&value, &["status"]).unwrap_or_default().to_lowercase();
        if status == "approved" || value.get("token").is_some() {
            let token = extract_token(&value)
                .ok_or_else(|| KumoError::Other("La aprobación no trajo token".into()))?;
            self.set_token(token.clone()).await;
            return Ok(DevicePoll::Approved { token });
        }
        if matches!(status.as_str(), "denied" | "expired" | "error") {
            return Ok(DevicePoll::Denied(
                str_field(&value, &["error", "message"]).unwrap_or(status),
            ));
        }
        Ok(DevicePoll::Pending)
    }

    pub async fn login_password(&self, username: &str, password: &str) -> Result<String, KumoError> {
        let body = json!({ "username": username, "password": password, "user": username });
        let value = match self
            .post_json(&self.files_base, "/auth/password/", body.clone())
            .await
        {
            Ok(v) => v,
            Err(KumoError::Api { status: 404, .. }) => {
                self.post_json(&self.files_base, "/auth/login/", body).await?
            }
            Err(e) => return Err(e),
        };
        let token = extract_token(&value)
            .ok_or_else(|| KumoError::Other("El inicio de sesión no devolvió token".into()))?;
        self.set_token(token.clone()).await;
        Ok(token)
    }

    pub async fn logout(&self) -> Result<(), KumoError> {
        let _ = self
            .post_json(&self.files_base, "/auth/logout/", json!({}))
            .await;
        self.set_token(String::new()).await;
        Ok(())
    }

    pub async fn list_files(&self, path: &str) -> Result<Vec<RemoteEntry>, KumoError> {
        let path = normalize_remote_path(path);
        let value = self
            .get_json(&self.files_base, "/files/list/", &[("path", path.as_str())])
            .await?;
        Ok(parse_entries(&value, &path, false))
    }

    pub async fn search_files(&self, query: &str) -> Result<Vec<RemoteEntry>, KumoError> {
        let value = self
            .get_json(
                &self.files_base,
                "/files/search/",
                &[("q", query), ("query", query)],
            )
            .await?;
        Ok(parse_entries(&value, "/", false))
    }

    pub async fn search_library(&self, query: &str) -> Result<Vec<RemoteEntry>, KumoError> {
        let value = self
            .get_json(
                &self.library_base,
                "/search/",
                &[("q", query), ("query", query)],
            )
            .await?;
        Ok(parse_entries(&value, "library:", true))
    }

    pub async fn unlock_files(&self, path: &str, password: &str) -> Result<(), KumoError> {
        self.post_json(
            &self.files_base,
            "/files/unlock/",
            json!({ "path": path, "password": password }),
        )
        .await?;
        Ok(())
    }

    pub async fn list_libraries(&self) -> Result<Vec<RemoteEntry>, KumoError> {
        let value = self.get_json(&self.library_base, "/libraries/", &[]).await?;
        let mut entries = parse_entries(&value, "library:", true);
        for entry in &mut entries {
            if !entry.path.starts_with("library:") {
                entry.path = format!("library:{}", entry.path);
            }
            entry.is_dir = true;
        }
        Ok(entries)
    }

    pub async fn browse_library(
        &self,
        library: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<RemoteEntry>, Option<String>), KumoError> {
        let mut all = Vec::new();
        let mut next = cursor.map(|s| s.to_string());
        loop {
            let mut params = vec![("library", library.to_string())];
            if let Some(c) = &next {
                params.push(("cursor", c.clone()));
            }
            let borrowed: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let value = self
                .get_json(&self.library_base, "/browse/", &borrowed)
                .await?;
            all.extend(parse_entries(&value, "library:", true));
            next = str_field(&value, &["cursor", "next", "nextCursor"]);
            if next.as_deref().unwrap_or("").is_empty() {
                break;
            }
            if cursor.is_some() {
                break;
            }
        }
        Ok((all, next.filter(|s| !s.is_empty())))
    }

    pub async fn title(&self, path: &str) -> Result<(RemoteEntry, Vec<RemoteEntry>), KumoError> {
        let value = self
            .get_json(&self.library_base, "/title/", &[("path", path)])
            .await?;
        let mut children = parse_entries(&value, path, true);
        if children.is_empty() {
            if let Some(versions) = value.get("versions").and_then(|v| v.as_array()) {
                children = versions
                    .iter()
                    .map(|v| value_to_entry(v, path, true))
                    .collect();
            }
        }
        let entry = value_to_entry(&value, parent_path(path), true);
        Ok((entry, children))
    }

    pub async fn unlock_library(&self, library: &str, password: &str) -> Result<(), KumoError> {
        self.post_json(
            &self.library_base,
            "/unlock/",
            json!({ "library": library, "password": password }),
        )
        .await?;
        Ok(())
    }

    pub async fn resolve_download(&self, remote_path: &str) -> Result<DownloadTarget, KumoError> {
        if remote_path.starts_with("library:") || remote_path.starts_with("title:") {
            let path = remote_path
                .trim_start_matches("library:")
                .trim_start_matches("title:");
            return self
                .resolve_from_endpoint(&self.library_base, "/downloads/", path)
                .await;
        }
        self.resolve_from_endpoint(&self.files_base, "/files/download/", remote_path)
            .await
    }

    async fn resolve_from_endpoint(
        &self,
        base: &str,
        route: &str,
        path: &str,
    ) -> Result<DownloadTarget, KumoError> {
        let url = api_url(base, route, &[("path", path)])?;
        let resp = self
            .resolve_http
            .get(&url)
            .headers(self.headers(true).await)
            .send()
            .await?;
        let status = resp.status();
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                let loc = loc.to_str().unwrap_or("").to_string();
                let abs = absolutize(base, &loc);
                return Ok(DownloadTarget {
                    send_auth: !is_signed_media(&abs),
                    url: abs,
                    size: 0,
                });
            }
        }
        if ctype.contains("application/json") || ctype.contains("text/json") {
            let value: Value = resp.json().await.unwrap_or(Value::Null);
            if let Some(err) = api_error(status.as_u16(), &value) {
                return Err(err);
            }
            if let Some(found) = extract_download_url(&value) {
                let abs = absolutize(base, &found);
                return Ok(DownloadTarget {
                    send_auth: !is_signed_media(&abs),
                    size: u64_field(&value, &["size", "bytes"]).unwrap_or(0),
                    url: abs,
                });
            }
            return Err(KumoError::Other(
                "KumoYami no devolvió una URL de descarga".into(),
            ));
        }
        if !status.is_success() {
            return Err(KumoError::Api {
                status: status.as_u16(),
                code: String::new(),
                message: format!("HTTP {status} al pedir la descarga"),
            });
        }
        Ok(DownloadTarget {
            url,
            send_auth: true,
            size: resp.content_length().unwrap_or(0),
        })
    }

    pub async fn download_headers(&self, url: &str, send_auth: bool, range_from: Option<u64>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("es"));
        if send_auth && !is_signed_media(url) {
            let token = self.token().await;
            if !token.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) {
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

    async fn get_json(
        &self,
        base: &str,
        route: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, KumoError> {
        let url = api_url(base, route, query)?;
        let resp = self
            .http
            .get(url)
            .headers(self.headers(true).await)
            .send()
            .await?;
        parse_response(resp).await
    }

    async fn post_json(&self, base: &str, route: &str, body: Value) -> Result<Value, KumoError> {
        let url = api_url(base, route, &[])?;
        let resp = self
            .http
            .post(url)
            .headers(self.headers(true).await)
            .json(&body)
            .send()
            .await?;
        parse_response(resp).await
    }

    async fn headers(&self, with_auth: bool) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("es"));
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("application/json"),
        );
        if with_auth {
            let token = self.token().await;
            if !token.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) {
                    headers.insert(AUTHORIZATION, value);
                }
            }
        }
        headers
    }
}

pub async fn lookup_directory(
    code: &str,
    endpoints: &KumoEndpoints,
) -> Result<DirectoryInfo, KumoError> {
    let code = code.trim();
    if code.is_empty() {
        return Err(KumoError::Other("Escribe el código del servidor".into()));
    }
    let url = format!(
        "{}/v1/directory/{}",
        endpoints.directory_base.trim_end_matches('/'),
        urlencoding::encode(code)
    );
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(USER_AGENT_VALUE)
        .build()?;
    let resp = http
        .get(url)
        .header(ACCEPT_LANGUAGE, "es")
        .send()
        .await?;
    let value = parse_response(resp).await?;
    let files_url = value
        .pointer("/urls/files")
        .and_then(|v| v.as_str())
        .or_else(|| value.get("files").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let library_url = value
        .pointer("/urls/library")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if files_url.is_empty() && library_url.is_empty() {
        return Err(KumoError::Other(
            "El directorio no devolvió direcciones del servidor".into(),
        ));
    }
    Ok(DirectoryInfo {
        name: str_field(&value, &["name"]).unwrap_or_else(|| "KumoYami".into()),
        files_url: if files_url.is_empty() {
            library_url.clone()
        } else {
            files_url
        },
        library_url,
    })
}

pub fn api_url(base: &str, route: &str, query: &[(&str, &str)]) -> Result<String, KumoError> {
    let base = normalize_server_url(base)?;
    let mut route = route.trim().to_string();
    if !route.starts_with('/') {
        route.insert(0, '/');
    }
    if !route.starts_with("/api/v1") {
        route = format!("/api/v1{route}");
    }
    if !route.ends_with('/') {
        route.push('/');
    }
    let mut url = Url::parse(&format!("{base}{route}")).map_err(|e| KumoError::InvalidUrl(e.to_string()))?;
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in query {
            if !v.is_empty() {
                pairs.append_pair(k, v);
            }
        }
    }
    Ok(url.to_string())
}

pub fn normalize_server_url(raw: &str) -> Result<String, KumoError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(KumoError::InvalidUrl("vacía".into()));
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    Url::parse(&with_scheme).map_err(|e| KumoError::InvalidUrl(e.to_string()))?;
    Ok(with_scheme)
}

pub fn is_signed_media(url: &str) -> bool {
    url.contains("/api/v1/media/") && url.contains("ks=")
}

pub fn parse_kumo_link(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('/') || raw.starts_with("library:") {
        return Some(raw.to_string());
    }
    if let Ok(url) = Url::parse(raw) {
        if let Some(path) = url.query_pairs().find(|(k, _)| k == "path").map(|(_, v)| v.to_string()) {
            return Some(path);
        }
        let path = url.path();
        if !path.is_empty() && path != "/" {
            return Some(path.to_string());
        }
    }
    None
}

async fn parse_response(resp: reqwest::Response) -> Result<Value, KumoError> {
    let status = resp.status();
    let bytes = resp.bytes().await?;
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if let Some(err) = api_error(status.as_u16(), &value) {
        return Err(err);
    }
    if !status.is_success() {
        return Err(KumoError::Api {
            status: status.as_u16(),
            code: String::new(),
            message: format!("HTTP {status}"),
        });
    }
    Ok(value)
}

fn api_error(status: u16, value: &Value) -> Option<KumoError> {
    let code = str_field(value, &["code"]).unwrap_or_default();
    let message = str_field(value, &["error", "message"]).unwrap_or_default();
    if code == "password" || (status == 403 && message.to_lowercase().contains("password")) {
        return Some(KumoError::Password);
    }
    if status >= 400 || (!code.is_empty() && !message.is_empty() && status >= 400) {
        return Some(KumoError::Api {
            status,
            code,
            message: if message.is_empty() {
                format!("KumoYami respondió {status}")
            } else {
                message
            },
        });
    }
    None
}

pub fn parse_entries(value: &Value, parent: &str, library: bool) -> Vec<RemoteEntry> {
    extract_list(value)
        .iter()
        .map(|item| value_to_entry(item, parent, library))
        .collect()
}

fn extract_list(value: &Value) -> Vec<Value> {
    if let Some(arr) = value.as_array() {
        return arr.clone();
    }
    for key in [
        "items", "entries", "files", "list", "data", "children", "results", "libraries", "titles",
        "content",
    ] {
        if let Some(found) = value.get(key) {
            if let Some(arr) = found.as_array() {
                return arr.clone();
            }
            let nested = extract_list(found);
            if !nested.is_empty() {
                return nested;
            }
        }
    }
    Vec::new()
}

fn value_to_entry(value: &Value, parent: &str, library: bool) -> RemoteEntry {
    let name = str_field(value, &["name", "title", "filename", "label"]).unwrap_or_else(|| "elemento".into());
    let mut path = str_field(value, &["path", "id", "href", "key"]).unwrap_or_else(|| {
        if parent.starts_with("library:") {
            format!("library:{name}")
        } else {
            join_remote(parent, &name)
        }
    });
    if library && !path.starts_with("library:") && !path.starts_with('/') && !path.starts_with("title:") {
        path = format!("library:{path}");
    }
    let kind = str_field(value, &["type", "kind", "mime", "mimeType"]).unwrap_or_default();
    let is_dir = bool_field(value, &["isDir", "is_dir", "dir", "folder", "directory"]).unwrap_or_else(|| {
        matches!(
            kind.to_lowercase().as_str(),
            "folder" | "dir" | "directory" | "library" | "series" | "season" | "collection" | "show"
        ) || value.get("children").is_some()
    });
    let locked = match value.get("locked") {
        Some(Value::Bool(v)) => *v,
        Some(Value::String(s)) => !s.is_empty(),
        _ => bool_field(value, &["password", "needsPassword"]).unwrap_or(false),
    };
    RemoteEntry {
        name,
        path,
        size: u64_field(value, &["size", "bytes", "length"]).unwrap_or(0),
        is_dir,
        modified: time_field(value, &["modified", "mtime", "updated", "modifiedAt", "updatedAt"]),
        created: time_field(value, &["created", "createdAt"]),
        sign: String::new(),
        obj_type: 0,
        resource_key: String::new(),
        mime_type: kind,
        export_ext: String::new(),
        locked,
    }
}

fn extract_download_url(value: &Value) -> Option<String> {
    if let Some(url) = str_field(
        value,
        &["url", "downloadUrl", "signedUrl", "href", "download", "media", "src"],
    ) {
        return Some(url);
    }
    for key in ["data", "file", "result"] {
        if let Some(inner) = value.get(key) {
            if let Some(url) = extract_download_url(inner) {
                return Some(url);
            }
        }
    }
    None
}

fn extract_token(value: &Value) -> Option<String> {
    str_field(value, &["token", "accessToken", "access_token", "session", "bearer"]).or_else(|| {
        value
            .get("data")
            .and_then(extract_token)
    })
}

fn str_field(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = value.get(*key) {
            if let Some(s) = v.as_str() {
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

fn bool_field(value: &Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(v) = value.get(*key).and_then(|v| v.as_bool()) {
            return Some(v);
        }
    }
    None
}

fn u64_field(value: &Value, keys: &[&str]) -> Option<u64> {
    for key in keys {
        if let Some(v) = value.get(*key) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(n) = v.as_i64() {
                return Some(n.max(0) as u64);
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.parse() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn time_field(value: &Value, keys: &[&str]) -> Option<chrono::DateTime<Utc>> {
    for key in keys {
        if let Some(v) = value.get(*key) {
            if let Some(ms) = v.as_i64() {
                let secs = if ms > 10_000_000_000 { ms / 1000 } else { ms };
                return Utc.timestamp_opt(secs, 0).single();
            }
            if let Some(s) = v.as_str() {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
                    return Some(dt.with_timezone(&Utc));
                }
            }
        }
    }
    None
}

fn normalize_remote_path(path: &str) -> String {
    if path.is_empty() || path == "library:" {
        "/".into()
    } else {
        path.to_string()
    }
}

fn parent_path(path: &str) -> &str {
    path
}

fn absolutize(base: &str, raw: &str) -> String {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with('/') {
        format!("{}{raw}", base.trim_end_matches('/'))
    } else {
        format!("{}/{raw}", base.trim_end_matches('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rutas_api_llevan_barra_final() {
        let url = api_url("https://nube.example.com/", "/files/list", &[("path", "/Series")]).unwrap();
        assert!(url.contains("/api/v1/files/list/?"));
        assert!(url.contains("path=%2FSeries") || url.contains("path=/Series"));
    }

    #[test]
    fn parsea_listas_flexibles() {
        let value = json!({
            "data": {
                "files": [
                    {"title": "Anime", "path": "/Anime", "type": "folder"},
                    {"filename": "cap.mkv", "path": "/Anime/cap.mkv", "bytes": "2048", "isDir": false}
                ]
            }
        });
        let entries = parse_entries(&value, "/", false);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].size, 2048);
    }

    #[test]
    fn detecta_url_firmada() {
        assert!(is_signed_media(
            "https://nube.example.com/api/v1/media/file/?path=/a&ks=abc"
        ));
        assert!(!is_signed_media("https://nube.example.com/api/v1/files/download/?path=/a"));
    }
}
