//! OAuth 2.0 de escritorio con PKCE y redirección loopback.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

pub const DRIVE_READONLY_SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";
pub const DEFAULT_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

#[derive(Debug, Error)]
pub enum OAuthError {
    #[error("No se pudo iniciar el servidor local de OAuth: {0}")]
    Bind(String),
    #[error("La autorización de Google falló: {0}")]
    Denied(String),
    #[error("No se recibió el código de autorización")]
    MissingCode,
    #[error("El estado OAuth no coincide")]
    StateMismatch,
    #[error("Error de red OAuth: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Respuesta de token inválida: {0}")]
    Token(String),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub token_type: String,
}

impl TokenSet {
    pub fn is_expired(&self) -> bool {
        let now = now_secs();
        self.access_token.is_empty() || self.expires_at <= now + 60
    }
}

#[derive(Debug, Clone)]
pub struct OAuthClientConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_url: String,
    pub token_url: String,
}

impl OAuthClientConfig {
    pub fn google(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            auth_url: DEFAULT_AUTH_URL.into(),
            token_url: DEFAULT_TOKEN_URL.into(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct CredentialsFile {
    installed: Option<CredentialsInner>,
    web: Option<CredentialsInner>,
}

#[derive(Debug, Deserialize)]
struct CredentialsInner {
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedDriveAuth {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uris: Vec<String>,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
    pub folder: String,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    token_type: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

pub fn parse_credentials_json(text: &str) -> Result<(String, String), OAuthError> {
    let imported = parse_drive_import_json(text)?;
    Ok((imported.client_id, imported.client_secret))
}

pub fn parse_drive_import_json(text: &str) -> Result<ImportedDriveAuth, OAuthError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|e| OAuthError::Other(format!("JSON de Google Drive inválido: {e}")))?;
    let mut imported = ImportedDriveAuth::default();
    if let Ok(parsed) = serde_json::from_value::<CredentialsFile>(value.clone()) {
        if let Some(inner) = parsed.installed.or(parsed.web) {
            imported.client_id = inner.client_id;
            imported.client_secret = inner.client_secret;
            imported.redirect_uris = inner.redirect_uris;
        }
    }
    collect_drive_fields(&value, &mut imported);
    imported.client_id = imported.client_id.trim().to_string();
    imported.client_secret = imported.client_secret.trim().to_string();
    imported.access_token = imported.access_token.trim().to_string();
    imported.refresh_token = imported.refresh_token.trim().to_string();
    imported.folder = imported.folder.trim().to_string();
    if imported.client_id.is_empty()
        && imported.access_token.is_empty()
        && imported.refresh_token.is_empty()
    {
        return Err(OAuthError::Other(
            "El JSON no contiene client_id, access_token ni refresh_token".into(),
        ));
    }
    if imported.client_id.is_empty() {
        return Err(OAuthError::Other("Falta client_id en el JSON de Google Drive".into()));
    }
    Ok(imported)
}

fn collect_drive_fields(value: &Value, out: &mut ImportedDriveAuth) {
    match value {
        Value::Object(map) => {
            take_string(map, &["client_id", "drive_client_id"], &mut out.client_id);
            take_string(
                map,
                &["client_secret", "drive_client_secret"],
                &mut out.client_secret,
            );
            take_string(map, &["access_token"], &mut out.access_token);
            take_string(map, &["refresh_token"], &mut out.refresh_token);
            take_string(
                map,
                &["folder", "folder_id", "drive_folder"],
                &mut out.folder,
            );
            if out.expires_at == 0 {
                if let Some(expires) = map.get("expires_at").and_then(|v| v.as_u64()) {
                    out.expires_at = expires;
                }
            }
            if out.redirect_uris.is_empty() {
                if let Some(uris) = map.get("redirect_uris").and_then(|v| v.as_array()) {
                    out.redirect_uris = uris
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .filter(|s| !s.is_empty())
                        .collect();
                }
            }
            for child in map.values() {
                collect_drive_fields(child, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_drive_fields(child, out);
            }
        }
        _ => {}
    }
}

fn take_string(map: &serde_json::Map<String, Value>, keys: &[&str], slot: &mut String) {
    if !slot.is_empty() {
        return;
    }
    for key in keys {
        if let Some(value) = map.get(*key).and_then(|v| v.as_str()) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                *slot = trimmed.to_string();
                return;
            }
        }
    }
}

pub fn extract_oauth_code(input: &str) -> Result<(String, Option<String>), OAuthError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(OAuthError::MissingCode);
    }
    let candidate = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Some(trimmed.to_string())
    } else if trimmed.starts_with('/') {
        Some(format!("http://127.0.0.1{trimmed}"))
    } else if trimmed.starts_with('?') || trimmed.contains("code=") {
        let query = trimmed.trim_start_matches('?');
        Some(format!("http://127.0.0.1/?{query}"))
    } else {
        None
    };
    if let Some(candidate) = candidate {
        let url = Url::parse(&candidate)
            .map_err(|_| OAuthError::Other("La URL de redirección no es válida".into()))?;
        let params: HashMap<_, _> = url.query_pairs().into_owned().collect();
        if let Some(err) = params.get("error") {
            return Err(OAuthError::Denied(err.clone()));
        }
        if let Some(code) = params.get("code").filter(|code| !code.is_empty()) {
            return Ok((code.clone(), params.get("state").cloned()));
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.contains("code=")
        {
            return Err(OAuthError::MissingCode);
        }
    }
    Ok((trimmed.to_string(), None))
}

pub fn pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = pkce_challenge(&verifier);
    (verifier, challenge)
}

pub fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub fn random_state() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn authorization_url(
    cfg: &OAuthClientConfig,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> String {
    let mut url = Url::parse(&cfg.auth_url).unwrap_or_else(|_| Url::parse(DEFAULT_AUTH_URL).unwrap());
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", DRIVE_READONLY_SCOPE)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");
    url.to_string()
}

pub async fn exchange_code(
    http: &reqwest::Client,
    cfg: &OAuthClientConfig,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<TokenSet, OAuthError> {
    let resp = http
        .post(&cfg.token_url)
        .form(&[
            ("code", code),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier),
        ])
        .send()
        .await?;
    parse_token_response(resp, None).await
}

pub async fn refresh_access_token(
    http: &reqwest::Client,
    cfg: &OAuthClientConfig,
    refresh_token: &str,
) -> Result<TokenSet, OAuthError> {
    let resp = http
        .post(&cfg.token_url)
        .form(&[
            ("refresh_token", refresh_token),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await?;
    parse_token_response(resp, Some(refresh_token.to_string())).await
}

async fn parse_token_response(
    resp: reqwest::Response,
    keep_refresh: Option<String>,
) -> Result<TokenSet, OAuthError> {
    let status = resp.status();
    let body: TokenResponse = resp
        .json()
        .await
        .map_err(|e| OAuthError::Token(format!("HTTP {status}: {e}")))?;
    if let Some(err) = body.error {
        let detail = body.error_description.unwrap_or_default();
        return Err(OAuthError::Token(format!("{err} {detail}")));
    }
    let access = body
        .access_token
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OAuthError::Token("sin access_token".into()))?;
    let refresh = body
        .refresh_token
        .filter(|s| !s.is_empty())
        .or(keep_refresh)
        .unwrap_or_default();
    let expires_in = body.expires_in.unwrap_or(3600);
    Ok(TokenSet {
        access_token: access,
        refresh_token: refresh,
        expires_at: now_secs() + expires_in,
        token_type: body.token_type.unwrap_or_else(|| "Bearer".into()),
    })
}

pub struct PendingOAuth {
    pub redirect_uri: String,
    pub auth_url: String,
    pub state: String,
    verifier: String,
    listener: TcpListener,
}

/// Prepara el servidor loopback y la URL de autorización.
pub async fn begin_desktop_oauth(cfg: &OAuthClientConfig) -> Result<PendingOAuth, OAuthError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| OAuthError::Bind(e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| OAuthError::Bind(e.to_string()))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}");
    let (verifier, challenge) = pkce_pair();
    let state = random_state();
    let auth_url = authorization_url(cfg, &redirect_uri, &challenge, &state);
    Ok(PendingOAuth {
        redirect_uri,
        auth_url,
        state,
        verifier,
        listener,
    })
}

pub async fn finish_desktop_oauth(
    http: &reqwest::Client,
    cfg: &OAuthClientConfig,
    pending: PendingOAuth,
) -> Result<TokenSet, OAuthError> {
    let (code, returned_state) = wait_for_callback(pending.listener).await?;
    if returned_state != pending.state {
        return Err(OAuthError::StateMismatch);
    }
    exchange_code(http, cfg, &code, &pending.redirect_uri, &pending.verifier).await
}

/// Ejecuta el flujo de escritorio: loopback, navegador y canje del código.
pub async fn run_desktop_oauth(
    http: &reqwest::Client,
    cfg: &OAuthClientConfig,
    open_browser: bool,
) -> Result<TokenSet, OAuthError> {
    let pending = begin_desktop_oauth(cfg).await?;
    if open_browser {
        open_system_browser(&pending.auth_url)?;
    }
    finish_desktop_oauth(http, cfg, pending).await
}

pub fn open_system_browser(url: &str) -> Result<(), OAuthError> {
    let status = std::process::Command::new("xdg-open")
        .arg(url)
        .status()
        .map_err(|e| OAuthError::Other(format!("No se pudo abrir el navegador: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(OAuthError::Other(
            "xdg-open no pudo abrir el navegador".into(),
        ))
    }
}

async fn wait_for_callback(listener: TcpListener) -> Result<(String, String), OAuthError> {
    let accept = tokio::time::timeout(Duration::from_secs(300), listener.accept())
        .await
        .map_err(|_| OAuthError::Other("Tiempo de espera de OAuth agotado".into()))?
        .map_err(|e| OAuthError::Other(e.to_string()))?;
    let (mut socket, _) = accept;
    let mut buf = vec![0u8; 8192];
    let n = socket
        .read(&mut buf)
        .await
        .map_err(|e| OAuthError::Other(e.to_string()))?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let first = req.lines().next().unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("/");
    let parsed = Url::parse(&format!("http://127.0.0.1{path}"))
        .map_err(|e| OAuthError::Other(e.to_string()))?;
    let params: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
    let html = if params.contains_key("code") {
        "<html><body><h1>Autorización recibida</h1><p>Ya puedes volver a Descargas OpenList.</p></body></html>"
    } else {
        "<html><body><h1>No se completó la autorización</h1></body></html>"
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    );
    let _ = socket.write_all(response.as_bytes()).await;
    if let Some(err) = params.get("error") {
        return Err(OAuthError::Denied(err.clone()));
    }
    let code = params
        .get("code")
        .cloned()
        .ok_or(OAuthError::MissingCode)?;
    let state = params.get("state").cloned().unwrap_or_default();
    Ok((code, state))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn importa_credentials_json() {
        let text = r#"{"installed":{"client_id":"abc.apps.googleusercontent.com","client_secret":"secreto"}}"#;
        let (id, secret) = parse_credentials_json(text).unwrap();
        assert_eq!(id, "abc.apps.googleusercontent.com");
        assert_eq!(secret, "secreto");
    }

    #[test]
    fn importa_web_y_sesion_exportada() {
        let web = parse_drive_import_json(
            r#"{"web":{"client_id":"web.apps.googleusercontent.com","client_secret":"s","redirect_uris":["http://localhost"]}}"#,
        )
        .unwrap();
        assert_eq!(web.client_id, "web.apps.googleusercontent.com");
        assert_eq!(web.redirect_uris, vec!["http://localhost"]);

        let session = parse_drive_import_json(
            r#"{"google_drive":{"client_id":"sesion.apps.googleusercontent.com","client_secret":"oculto","refresh_token":"renovar","access_token":"acceso","folder_id":"1A2B3C4D5E6F7G8H9I0J"}}"#,
        )
        .unwrap();
        assert_eq!(session.client_id, "sesion.apps.googleusercontent.com");
        assert_eq!(session.refresh_token, "renovar");
        assert_eq!(session.access_token, "acceso");
        assert_eq!(session.folder, "1A2B3C4D5E6F7G8H9I0J");
    }

    #[test]
    fn extrae_code_de_url_o_codigo_directo() {
        let (code, state) = extract_oauth_code(
            "http://localhost:8090/?code=4/0Aabc&state=xyz&scope=drive",
        )
        .unwrap();
        assert_eq!(code, "4/0Aabc");
        assert_eq!(state.as_deref(), Some("xyz"));
        let (plain, _) = extract_oauth_code("4/0Aplain").unwrap();
        assert_eq!(plain, "4/0Aplain");
        assert!(extract_oauth_code("http://localhost:8090/?error=access_denied").is_err());
    }

    #[test]
    fn pkce_s256_es_estable() {
        let challenge = pkce_challenge("verifier-de-prueba-1234567890");
        assert!(!challenge.contains('+'));
        assert!(!challenge.contains('/'));
        assert_eq!(challenge, pkce_challenge("verifier-de-prueba-1234567890"));
    }
}
