mod common;

use common::drive_mock::{spawn_drive_mock, DriveMockConfig};
use openlist_descargas::engine::DownloadManager;
use openlist_descargas::gdrive::DriveEndpoints;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

async fn spawn_with_drive() -> (
    String,
    String,
    tempfile::TempDir,
    common::drive_mock::DriveMockHandle,
) {
    let mock = spawn_drive_mock(DriveMockConfig::with_shared_tree()).await;
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(&nas).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-de-prueba".to_string();
    let state = ServerState::new(paths, manager, nas, token.clone());
    state.set_drive_endpoints(DriveEndpoints {
        api_base: mock.api_base.clone(),
        token_url: mock.token_url.clone(),
        auth_url: format!("{}/auth", mock.base_url),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    state.set_listen_port(addr.port());
    let app = router(state);
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (format!("http://{addr}"), token, dir, mock)
}

fn assert_no_secrets(raw: &str) {
    for secret in [
        "secreto-installed",
        "secreto-web",
        "secreto-sesion",
        "refresh-secreto",
        "access-secreto",
        "drive-refresh",
        "drive-access",
    ] {
        assert!(
            !raw.contains(secret),
            "la respuesta filtró un secreto: {raw}"
        );
    }
}

#[tokio::test]
async fn importa_json_installed_web_y_sesion_sin_filtrar_secretos() {
    let (base, token, _dir, _mock) = spawn_with_drive().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let denied = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .json(&json!({"installed":{"client_id":"a","client_secret":"b"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let installed = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "installed": {
                "client_id": "installed.apps.googleusercontent.com",
                "client_secret": "secreto-installed",
                "redirect_uris": ["http://localhost"]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(installed.status(), 200);
    let installed_raw = installed.text().await.unwrap();
    assert_no_secrets(&installed_raw);
    let installed_body: Value = serde_json::from_str(&installed_raw).unwrap();
    assert_eq!(
        installed_body["client_id"],
        "installed.apps.googleusercontent.com"
    );
    assert_eq!(installed_body["has_client_secret"], true);
    assert_eq!(installed_body["connected"], false);

    let web = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "json": "{\"web\":{\"client_id\":\"web.apps.googleusercontent.com\",\"client_secret\":\"secreto-web\",\"redirect_uris\":[\"http://localhost\"]}}"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(web.status(), 200);
    let web_raw = web.text().await.unwrap();
    assert_no_secrets(&web_raw);
    let web_body: Value = serde_json::from_str(&web_raw).unwrap();
    assert_eq!(web_body["client_id"], "web.apps.googleusercontent.com");

    let session = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "google_drive": {
                "client_id": "sesion.apps.googleusercontent.com",
                "client_secret": "secreto-sesion",
                "refresh_token": "drive-refresh",
                "access_token": "drive-access",
                "folder_id": "1A2B3C4D5E6F7G8H9I0J"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 200);
    let session_raw = session.text().await.unwrap();
    assert_no_secrets(&session_raw);
    let session_body: Value = serde_json::from_str(&session_raw).unwrap();
    assert_eq!(session_body["client_id"], "sesion.apps.googleusercontent.com");
    assert_eq!(session_body["has_refresh_token"], true);
    assert_eq!(session_body["folder"], "1A2B3C4D5E6F7G8H9I0J");
    assert_eq!(session_body["connected"], true);
    assert_eq!(session_body["user"], "Usuario Drive");

    let status = http
        .get(format!("{base}/api/v1/providers"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_no_secrets(&status);
    assert!(status.contains("sesion.apps.googleusercontent.com"));

    let bad = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({ "json": "{no" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
}

#[tokio::test]
async fn oauth_exchange_acepta_url_y_codigo_directo() {
    let (base, token, _dir, _mock) = spawn_with_drive().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let imported = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "installed": {
                "client_id": "oauth.apps.googleusercontent.com",
                "client_secret": "secreto-oauth",
                "redirect_uris": ["http://localhost"]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(imported.status(), 200);

    let started: Value = http
        .post(format!("{base}/api/v1/gdrive/oauth/start"))
        .header("Authorization", &auth)
        .json(&json!({ "redirect_uri": "http://127.0.0.1:8090" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let auth_url = started["auth_url"].as_str().unwrap();
    assert!(auth_url.contains("access_type=offline"));
    assert!(auth_url.contains("prompt=consent"));
    assert!(auth_url.contains("code_challenge="));
    let state = auth_url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();

    let exchanged = http
        .post(format!("{base}/api/v1/gdrive/oauth/exchange"))
        .header("Authorization", &auth)
        .json(&json!({
            "redirect_url": format!("http://127.0.0.1:8090/?code=codigo-ok&state={state}")
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(exchanged.status(), 200);
    let raw = exchanged.text().await.unwrap();
    assert!(!raw.contains("secreto-oauth"));
    assert!(!raw.contains("drive-refresh"));
    assert!(!raw.contains("drive-access"));
    let body: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(body["connected"], true);

    let restarted: Value = http
        .post(format!("{base}/api/v1/gdrive/oauth/start"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(restarted["auth_url"].as_str().unwrap().contains("oauth.apps.googleusercontent.com"));

    let direct = http
        .post(format!("{base}/api/v1/gdrive/oauth/exchange"))
        .header("Authorization", &auth)
        .json(&json!({ "code": "codigo-ok" }))
        .send()
        .await
        .unwrap();
    assert_eq!(direct.status(), 200);
    let direct_body: Value = direct.json().await.unwrap();
    assert_eq!(direct_body["connected"], true);

    let tested = http
        .post(format!("{base}/api/v1/gdrive/test"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(tested.status(), 200);
    let tested_body: Value = tested.json().await.unwrap();
    assert_eq!(tested_body["connected"], true);

    let browse = http
        .get(format!(
            "{base}/api/v1/providers/google_drive/browse?path=my_drive"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(browse.status(), 200);
    let browse_body: Value = browse.json().await.unwrap();
    assert!(browse_body["entries"].as_array().is_some());

    let shared = http
        .get(format!(
            "{base}/api/v1/providers/google_drive/browse?path=shared_with_me"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(shared.status(), 200);
    let shared_body: Value = shared.json().await.unwrap();
    let shared_names: Vec<&str> = shared_body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(shared_names.iter().any(|name| *name == "Carpeta compartida"));

    let drives = http
        .get(format!(
            "{base}/api/v1/providers/google_drive/browse?path=shared_drives"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(drives.status(), 200);
    let drives_body: Value = drives.json().await.unwrap();
    let drive_names: Vec<&str> = drives_body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(drive_names.iter().any(|name| *name == "Unidad del equipo"));

    let custom = http
        .post(format!("{base}/api/v1/providers/google_drive/open-link"))
        .header("Authorization", &auth)
        .json(&json!({ "url": "shared-root" }))
        .send()
        .await
        .unwrap();
    assert_eq!(custom.status(), 200);
    let custom_body: Value = custom.json().await.unwrap();
    let custom_names: Vec<&str> = custom_body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(custom_names.iter().any(|name| *name == "guia.txt"));

    let search = http
        .get(format!(
            "{base}/api/v1/providers/google_drive/search?q=guia"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);
    let search_body: Value = search.json().await.unwrap();
    let search_names: Vec<&str> = search_body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(search_names.iter().any(|name| *name == "guia.txt"));

    let disconnected = http
        .post(format!("{base}/api/v1/gdrive/disconnect"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(disconnected.status(), 200);
    let disconnected_body: Value = disconnected.json().await.unwrap();
    assert_eq!(disconnected_body["connected"], false);
    assert_eq!(disconnected_body["has_refresh_token"], false);
}

#[tokio::test]
async fn oauth_start_usa_callback_oob_y_callback_http_completa() {
    let (base, token, _dir, _mock) = spawn_with_drive().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let imported = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "web": {
                "client_id": "callback.apps.googleusercontent.com",
                "client_secret": "secreto-web",
                "redirect_uris": ["http://127.0.0.1:8090/api/v1/gdrive/oauth/callback"]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(imported.status(), 200);

    let started: Value = http
        .post(format!("{base}/api/v1/gdrive/oauth/start"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        started["redirect_uri"],
        "http://127.0.0.1:8090/api/v1/gdrive/oauth/callback"
    );
    let state = started["auth_url"]
        .as_str()
        .unwrap()
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_string();

    let callback = http
        .get(format!(
            "{base}/api/v1/gdrive/oauth/callback?code=codigo-ok&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), 200);
    let callback_html = callback.text().await.unwrap();
    assert!(callback_html.contains("Autorización recibida"));
    assert!(!callback_html.contains("secreto-web"));
    assert!(!callback_html.contains("drive-access"));

    let status = http
        .get(format!("{base}/api/v1/gdrive/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_no_secrets(&status);
    let status_body: Value = serde_json::from_str(&status).unwrap();
    assert_eq!(status_body["connected"], true);

    let oob_import = http
        .post(format!("{base}/api/v1/gdrive/import-json"))
        .header("Authorization", &auth)
        .json(&json!({
            "installed": {
                "client_id": "oob.apps.googleusercontent.com",
                "client_secret": "secreto-installed",
                "redirect_uris": ["urn:ietf:wg:oauth:2.0:oob"]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(oob_import.status(), 200);
    let oob_started: Value = http
        .post(format!("{base}/api/v1/gdrive/oauth/start"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oob_started["redirect_uri"], "urn:ietf:wg:oauth:2.0:oob");
}
