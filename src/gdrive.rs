//! Cliente de Google Drive API v3.

use crate::gdrive_oauth::{refresh_access_token, OAuthClientConfig, TokenSet};
use crate::models::RemoteEntry;
use crate::persist::{self, StorePaths};
use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, RANGE, USER_AGENT};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;
use uuid::Uuid;

pub const DEFAULT_API_BASE: &str = "https://www.googleapis.com/drive/v3";
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
const USER_AGENT_VALUE: &str = "OpenListDescargas/1.0 (Linux; es-MX)";
const FILE_FIELDS: &str = "nextPageToken,files(id,name,mimeType,size,modifiedTime,createdTime,resourceKey,shortcutDetails)";
const GET_FIELDS: &str =
    "id,name,mimeType,size,modifiedTime,createdTime,resourceKey,shortcutDetails,parents";

#[derive(Debug, Error)]
pub enum DriveError {
    #[error("Error de red con Google Drive: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Google Drive respondió {status}: {message}")]
    Api { status: u16, message: String },
    #[error("La sesión de Google Drive expiró; vuelve a iniciar sesión")]
    Auth,
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone)]
pub struct DriveEndpoints {
    pub api_base: String,
    pub token_url: String,
    pub auth_url: String,
}

impl Default for DriveEndpoints {
    fn default() -> Self {
        Self {
            api_base: DEFAULT_API_BASE.into(),
            token_url: crate::gdrive_oauth::DEFAULT_TOKEN_URL.into(),
            auth_url: crate::gdrive_oauth::DEFAULT_AUTH_URL.into(),
        }
    }
}

#[derive(Clone)]
pub struct DriveClient {
    http: reqwest::Client,
    download_http: reqwest::Client,
    endpoints: DriveEndpoints,
    oauth: OAuthClientConfig,
    tokens: Arc<RwLock<TokenSet>>,
    profile_key: String,
    paths: Option<StorePaths>,
}

#[derive(Debug, Clone)]
pub struct DriveList {
    pub entries: Vec<RemoteEntry>,
}

#[derive(Debug, Deserialize)]
struct FileListResponse {
    #[serde(default, rename = "nextPageToken")]
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<DriveFile>,
}

#[derive(Debug, Deserialize)]
struct DriveListResponse {
    #[serde(default, rename = "nextPageToken")]
    next_page_token: Option<String>,
    #[serde(default)]
    drives: Vec<SharedDrive>,
}

#[derive(Debug, Deserialize)]
struct SharedDrive {
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct DriveFile {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "mimeType")]
    mime_type: String,
    #[serde(default)]
    size: Option<String>,
    #[serde(default, rename = "modifiedTime")]
    modified_time: Option<DateTime<Utc>>,
    #[serde(default, rename = "createdTime")]
    created_time: Option<DateTime<Utc>>,
    #[serde(default, rename = "resourceKey")]
    resource_key: Option<String>,
    #[serde(default, rename = "shortcutDetails")]
    shortcut_details: Option<ShortcutDetails>,
}

#[derive(Debug, Clone, Deserialize)]
struct ShortcutDetails {
    #[serde(default, rename = "targetId")]
    target_id: Option<String>,
    #[serde(default, rename = "targetMimeType")]
    target_mime_type: Option<String>,
    #[serde(default, rename = "targetResourceKey")]
    target_resource_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedItem {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    pub is_dir: bool,
    pub resource_key: String,
    pub modified: Option<DateTime<Utc>>,
    pub created: Option<DateTime<Utc>>,
}

impl DriveClient {
    pub fn new(
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        tokens: TokenSet,
        profile_key: impl Into<String>,
        endpoints: DriveEndpoints,
        paths: Option<StorePaths>,
    ) -> Result<Self, DriveError> {
        let client_id = client_id.into();
        let client_secret = client_secret.into();
        let oauth = OAuthClientConfig {
            client_id,
            client_secret,
            auth_url: endpoints.auth_url.clone(),
            token_url: endpoints.token_url.clone(),
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(15))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        let download_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60 * 60 * 12))
            .redirect(reqwest::redirect::Policy::limited(8))
            .user_agent(USER_AGENT_VALUE)
            .build()?;
        Ok(Self {
            http,
            download_http,
            endpoints,
            oauth,
            tokens: Arc::new(RwLock::new(tokens)),
            profile_key: profile_key.into(),
            paths,
        })
    }

    pub fn download_http(&self) -> &reqwest::Client {
        &self.download_http
    }

    pub fn endpoints(&self) -> &DriveEndpoints {
        &self.endpoints
    }

    pub async fn tokens(&self) -> TokenSet {
        self.tokens.read().await.clone()
    }

    pub async fn set_tokens(&self, tokens: TokenSet) {
        *self.tokens.write().await = tokens.clone();
        self.persist_tokens(&tokens);
    }

    pub async fn ensure_token(&self) -> Result<String, DriveError> {
        let current = self.tokens.read().await.clone();
        if !current.is_expired() {
            return Ok(current.access_token);
        }
        self.refresh().await
    }

    pub async fn refresh(&self) -> Result<String, DriveError> {
        let refresh = self.tokens.read().await.refresh_token.clone();
        if refresh.is_empty() {
            return Err(DriveError::Auth);
        }
        let updated = refresh_access_token(&self.http, &self.oauth, &refresh)
            .await
            .map_err(|e| DriveError::Other(e.to_string()))?;
        let access = updated.access_token.clone();
        self.set_tokens(updated).await;
        Ok(access)
    }

    pub async fn about_user(&self) -> Result<String, DriveError> {
        let url = format!(
            "{}/about?fields=user(displayName,emailAddress)",
            self.endpoints.api_base.trim_end_matches('/')
        );
        let value: serde_json::Value = self.get_json(&url, None).await?;
        let name = value
            .pointer("/user/displayName")
            .and_then(|v| v.as_str())
            .or_else(|| value.pointer("/user/emailAddress").and_then(|v| v.as_str()))
            .unwrap_or("Google Drive");
        Ok(name.to_string())
    }

    pub async fn list_my_drive(&self) -> Result<DriveList, DriveError> {
        self.list_query("'root' in parents and trashed = false", None, None)
            .await
    }

    pub async fn list_shared_with_me(&self) -> Result<DriveList, DriveError> {
        self.list_query("sharedWithMe = true and trashed = false", None, None)
            .await
    }

    pub async fn list_shared_drives(&self) -> Result<DriveList, DriveError> {
        let mut entries = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut url = format!(
                "{}/drives?pageSize=100&fields=nextPageToken,drives(id,name)",
                self.endpoints.api_base.trim_end_matches('/')
            );
            if let Some(token) = &page {
                url.push_str("&pageToken=");
                url.push_str(&urlencoding::encode(token));
            }
            let data: DriveListResponse = self.get_json(&url, None).await?;
            for drive in data.drives {
                entries.push(RemoteEntry {
                    name: drive.name,
                    path: format!("drive:{}", drive.id),
                    size: 0,
                    is_dir: true,
                    modified: None,
                    created: None,
                    sign: String::new(),
                    obj_type: 0,
                    resource_key: String::new(),
                    mime_type: FOLDER_MIME.into(),
                    export_ext: String::new(),
                    locked: false,
                });
            }
            match data.next_page_token {
                Some(token) if !token.is_empty() => page = Some(token),
                _ => break,
            }
        }
        Ok(DriveList { entries })
    }

    pub async fn list_folder(
        &self,
        folder_id: &str,
        resource_key: Option<&str>,
    ) -> Result<DriveList, DriveError> {
        if folder_id == "root" || folder_id == "/" || folder_id.is_empty() {
            return self.list_my_drive().await;
        }
        if folder_id == "sharedWithMe" {
            return self.list_shared_with_me().await;
        }
        if folder_id == "drives" {
            return self.list_shared_drives().await;
        }
        if let Some(drive_id) = folder_id.strip_prefix("drive:") {
            let q = format!("'{drive_id}' in parents and trashed = false");
            return self.list_query(&q, Some(drive_id), None).await;
        }
        let resolved = self.resolve_item(folder_id, resource_key).await?;
        if !resolved.is_dir {
            return Err(DriveError::Other(format!(
                "{} no es una carpeta",
                resolved.name
            )));
        }
        let q = format!("'{}' in parents and trashed = false", resolved.id);
        let key = if resolved.resource_key.is_empty() {
            None
        } else {
            Some((resolved.id.as_str(), resolved.resource_key.as_str()))
        };
        self.list_query(&q, None, key).await
    }

    pub async fn resolve_item(
        &self,
        file_id: &str,
        resource_key: Option<&str>,
    ) -> Result<ResolvedItem, DriveError> {
        let file = self.get_file(file_id, resource_key).await?;
        self.resolve_file(file).await
    }

    pub async fn search(&self, keywords: &str) -> Result<DriveList, DriveError> {
        let escaped = keywords.replace('\\', "\\\\").replace('\'', "\\'");
        let q = format!("name contains '{escaped}' and trashed = false");
        self.list_query(&q, None, None).await
    }

    pub fn download_url(&self, item: &ResolvedItem) -> (String, bool) {
        let base = self.endpoints.api_base.trim_end_matches('/');
        if let Some(export) = export_target(&item.mime_type) {
            (
                format!(
                    "{base}/files/{}/export?mimeType={}&supportsAllDrives=true",
                    urlencoding::encode(&item.id),
                    urlencoding::encode(export.mime)
                ),
                true,
            )
        } else {
            (
                format!(
                    "{base}/files/{}?alt=media&supportsAllDrives=true&acknowledgeAbuse=true",
                    urlencoding::encode(&item.id)
                ),
                false,
            )
        }
    }

    pub async fn download_headers(
        &self,
        resource_key: &str,
        file_id: &str,
        range_from: Option<u64>,
    ) -> Result<HeaderMap, DriveError> {
        let token = self.ensure_token().await?;
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        let bearer = format!("Bearer {token}");
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&bearer).map_err(|e| DriveError::Other(e.to_string()))?,
        );
        if !resource_key.is_empty() {
            let value = format!("{file_id}/{resource_key}");
            if let Ok(hv) = HeaderValue::from_str(&value) {
                headers.insert("X-Goog-Drive-Resource-Keys", hv);
            }
        }
        if let Some(from) = range_from {
            if from > 0 {
                if let Ok(hv) = HeaderValue::from_str(&format!("bytes={from}-")) {
                    headers.insert(RANGE, hv);
                }
            }
        }
        Ok(headers)
    }

    async fn resolve_file(&self, file: DriveFile) -> Result<ResolvedItem, DriveError> {
        if file.mime_type == SHORTCUT_MIME {
            let details = file.shortcut_details.clone().unwrap_or(ShortcutDetails {
                target_id: None,
                target_mime_type: None,
                target_resource_key: None,
            });
            let target_id = details.target_id.ok_or_else(|| {
                DriveError::Other(format!("El acceso directo {} no tiene destino", file.name))
            })?;
            let target_key = details.target_resource_key.clone();
            let target = self
                .get_file(&target_id, target_key.as_deref())
                .await
                .unwrap_or(DriveFile {
                    id: target_id.clone(),
                    name: file.name.clone(),
                    mime_type: details
                        .target_mime_type
                        .clone()
                        .unwrap_or_else(|| "application/octet-stream".into()),
                    size: None,
                    modified_time: file.modified_time,
                    created_time: file.created_time,
                    resource_key: target_key.clone(),
                    shortcut_details: None,
                });
            let mut resolved = file_to_resolved(target);
            if resolved.name.is_empty() {
                resolved.name = file.name;
            }
            if resolved.resource_key.is_empty() {
                resolved.resource_key = target_key.unwrap_or_default();
            }
            return Ok(resolved);
        }
        Ok(file_to_resolved(file))
    }

    async fn get_file(
        &self,
        file_id: &str,
        resource_key: Option<&str>,
    ) -> Result<DriveFile, DriveError> {
        let url = format!(
            "{}/files/{}?supportsAllDrives=true&fields={}",
            self.endpoints.api_base.trim_end_matches('/'),
            urlencoding::encode(file_id),
            urlencoding::encode(GET_FIELDS)
        );
        self.get_json(&url, resource_key.map(|k| (file_id, k)))
            .await
    }

    async fn list_query(
        &self,
        q: &str,
        drive_id: Option<&str>,
        resource: Option<(&str, &str)>,
    ) -> Result<DriveList, DriveError> {
        let mut entries = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut url = format!(
                "{}/files?pageSize=1000&supportsAllDrives=true&includeItemsFromAllDrives=true&fields={}&q={}",
                self.endpoints.api_base.trim_end_matches('/'),
                urlencoding::encode(FILE_FIELDS),
                urlencoding::encode(q)
            );
            if let Some(drive_id) = drive_id {
                url.push_str("&corpora=drive&driveId=");
                url.push_str(&urlencoding::encode(drive_id));
            }
            if let Some(token) = &page {
                url.push_str("&pageToken=");
                url.push_str(&urlencoding::encode(token));
            }
            let data: FileListResponse = self.get_json(&url, resource).await?;
            for file in data.files {
                let resolved = self.resolve_file(file).await?;
                entries.push(resolved_to_entry(resolved));
            }
            match data.next_page_token {
                Some(token) if !token.is_empty() => page = Some(token),
                _ => break,
            }
        }
        Ok(DriveList { entries })
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        url: &str,
        resource: Option<(&str, &str)>,
    ) -> Result<T, DriveError> {
        let mut refreshed = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.ensure_token().await?;
            let mut req = self.http.get(url).bearer_auth(token);
            if let Some((id, key)) = resource {
                if !key.is_empty() {
                    req = req.header("X-Goog-Drive-Resource-Keys", format!("{id}/{key}"));
                }
            }
            let resp = req.send().await?;
            let status = resp.status();
            if status.as_u16() == 401 && !refreshed {
                self.refresh().await?;
                refreshed = true;
                continue;
            }
            if matches!(status.as_u16(), 429 | 503) && attempt < 6 {
                let wait = retry_after(&resp).unwrap_or(Duration::from_millis(300 * attempt as u64));
                tokio::time::sleep(wait).await;
                continue;
            }
            if !status.is_success() {
                let message = resp.text().await.unwrap_or_default();
                return Err(DriveError::Api {
                    status: status.as_u16(),
                    message: message.chars().take(240).collect(),
                });
            }
            return resp.json::<T>().await.map_err(DriveError::from);
        }
    }

    fn persist_tokens(&self, tokens: &TokenSet) {
        if let Some(paths) = &self.paths {
            let _ = persist::save_drive_token(paths, &self.profile_key, tokens);
        }
    }
}

fn file_to_resolved(file: DriveFile) -> ResolvedItem {
    let mime = file.mime_type.clone();
    ResolvedItem {
        id: file.id,
        name: file.name,
        is_dir: mime == FOLDER_MIME,
        size: file.size.and_then(|s| s.parse().ok()).unwrap_or(0),
        mime_type: mime,
        resource_key: file.resource_key.unwrap_or_default(),
        modified: file.modified_time,
        created: file.created_time,
    }
}

pub fn resolved_to_entry(item: ResolvedItem) -> RemoteEntry {
    let export = export_target(&item.mime_type);
    let mut name = item.name.clone();
    if let Some(export) = export {
        if !name.to_lowercase().ends_with(&format!(".{}", export.ext)) {
            name = format!("{name}.{}", export.ext);
        }
    }
    RemoteEntry {
        name,
        path: item.id,
        size: item.size,
        is_dir: item.is_dir,
        modified: item.modified,
        created: item.created,
        sign: String::new(),
        obj_type: 0,
        resource_key: item.resource_key,
        mime_type: item.mime_type,
        export_ext: export.map(|e| e.ext.to_string()).unwrap_or_default(),
        locked: false,
    }
}

#[derive(Clone, Copy)]
pub struct ExportTarget {
    pub mime: &'static str,
    pub ext: &'static str,
}

pub fn export_target(mime: &str) -> Option<ExportTarget> {
    match mime {
        "application/vnd.google-apps.document" => Some(ExportTarget {
            mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            ext: "docx",
        }),
        "application/vnd.google-apps.spreadsheet" => Some(ExportTarget {
            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ext: "xlsx",
        }),
        "application/vnd.google-apps.presentation" => Some(ExportTarget {
            mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            ext: "pptx",
        }),
        "application/vnd.google-apps.drawing" => Some(ExportTarget {
            mime: "application/pdf",
            ext: "pdf",
        }),
        mime if mime.starts_with("application/vnd.google-apps.")
            && mime != FOLDER_MIME
            && mime != SHORTCUT_MIME =>
        {
            Some(ExportTarget {
                mime: "application/pdf",
                ext: "pdf",
            })
        }
        _ => None,
    }
}

fn retry_after(resp: &reqwest::Response) -> Option<Duration> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_secs)
}

pub fn profile_key(id: Option<Uuid>) -> String {
    id.map(|v| v.to_string())
        .unwrap_or_else(|| "default".into())
}
