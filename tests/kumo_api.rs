mod common;

use common::kumo_mock::{spawn_kumo_mock, KumoMockConfig};
use openlist_descargas::engine::DownloadManager;
use openlist_descargas::kumoyami::KumoEndpoints;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

async fn spawn_with_kumo() -> (
    String,
    String,
    tempfile::TempDir,
    common::kumo_mock::KumoMockHandle,
) {
    let mock = spawn_kumo_mock(KumoMockConfig::default()).await;
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(&nas).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-de-prueba".to_string();
    let state = ServerState::new(paths, manager, nas, token.clone());
    state.set_kumo_endpoints(KumoEndpoints {
        directory_base: mock.directory_base.clone(),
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
    for secret in ["kumo-token", "dev-1"] {
        assert!(
            !raw.contains(secret),
            "la respuesta filtró un secreto: {raw}"
        );
    }
}

#[tokio::test]
async fn patreon_start_devuelve_url_sin_secretos() {
    let (base, token, _dir, mock) = spawn_with_kumo().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let denied = http
        .post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .json(&json!({ "base_url": mock.base_url }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let started = http
        .post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .header("Authorization", &auth)
        .json(&json!({
            "base_url": mock.base_url,
            "library_url": mock.base_url,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), 200);
    let raw = started.text().await.unwrap();
    assert_no_secrets(&raw);
    let body: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(body["user_code"], "BCDF-GHJK");
    assert!(body["auth_url"]
        .as_str()
        .unwrap()
        .contains("kumoyami.example/device"));
    assert!(body["state"].as_str().unwrap().len() > 8);
    assert!(body.get("device_code").is_none());
    assert!(body.get("deviceCode").is_none());

    let openapi = http
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(openapi.contains("/api/v1/kumoyami/patreon/start"));
    assert!(openapi.contains("/api/v1/kumoyami/patreon/exchange"));
    assert!(openapi.contains("/api/v1/kumoyami/status"));
}

#[tokio::test]
async fn patreon_exchange_acepta_url_codigo_y_token() {
    let (base, token, dir, mock) = spawn_with_kumo().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let started: Value = http
        .post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .header("Authorization", &auth)
        .json(&json!({ "base_url": mock.base_url }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let state = started["state"].as_str().unwrap();

    let by_code = http
        .post(format!("{base}/api/v1/kumoyami/patreon/exchange"))
        .header("Authorization", &auth)
        .json(&json!({
            "redirect_url": format!(
                "http://127.0.0.1:9/api/v1/kumoyami/patreon/callback?code=BCDF-GHJK&state={state}"
            )
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(by_code.status(), 200, "{}", by_code.text().await.unwrap());
    let connected: Value = http
        .get(format!("{base}/api/v1/kumoyami/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(connected["connected"], true);
    assert_eq!(connected["has_token"], true);

    let browse = http
        .get(format!("{base}/api/v1/providers/kumoyami/browse?path=/"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(browse.status(), 200);
    let listing: Value = browse.json().await.unwrap();
    let names: Vec<_> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(names.contains(&"Anime"), "{names:?}");

    let search = http
        .get(format!(
            "{base}/api/v1/providers/kumoyami/search?q=readme"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);

    http.post(format!("{base}/api/v1/kumoyami/disconnect"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();

    let started_again: Value = http
        .post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .header("Authorization", &auth)
        .json(&json!({ "base_url": mock.base_url }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let state_again = started_again["state"].as_str().unwrap();
    let by_token_url = http
        .post(format!("{base}/api/v1/kumoyami/patreon/exchange"))
        .header("Authorization", &auth)
        .json(&json!({
            "redirect_url": format!(
                "http://localhost:9/callback?token=kumo-token&state={state_again}"
            )
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        by_token_url.status(),
        200,
        "{}",
        by_token_url.text().await.unwrap()
    );

    http.post(format!("{base}/api/v1/kumoyami/disconnect"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();

    http.post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .header("Authorization", &auth)
        .json(&json!({ "base_url": mock.base_url }))
        .send()
        .await
        .unwrap();
    let by_token = http
        .post(format!("{base}/api/v1/kumoyami/patreon/exchange"))
        .header("Authorization", &auth)
        .json(&json!({ "token": "kumo-token" }))
        .send()
        .await
        .unwrap();
    assert_eq!(by_token.status(), 200, "{}", by_token.text().await.unwrap());

    let tokens = fs::read_to_string(dir.path().join("store/config/kumoyami-tokens.json")).unwrap_or_default();
    assert!(tokens.contains("kumo-token"));
}

#[tokio::test]
async fn status_no_filtra_secretos_y_disconnect_borra() {
    let (base, token, _dir, mock) = spawn_with_kumo().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    http.post(format!("{base}/api/v1/providers/kumoyami/connect"))
        .header("Authorization", &auth)
        .json(&json!({
            "base_url": mock.base_url,
            "token": "kumo-token",
        }))
        .send()
        .await
        .unwrap();

    let status = http
        .get(format!("{base}/api/v1/kumoyami/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let raw = status.text().await.unwrap();
    assert_no_secrets(&raw);
    let body: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(body["connected"], true);
    assert_eq!(body["has_token"], true);
    assert!(body.get("token").is_none());

    let providers = http
        .get(format!("{base}/api/v1/providers"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_no_secrets(&providers);

    let tested = http
        .post(format!("{base}/api/v1/kumoyami/test"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(tested.status(), 200);
    assert_no_secrets(&tested.text().await.unwrap());

    let gone = http
        .post(format!("{base}/api/v1/kumoyami/disconnect"))
        .header("Authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 200);
    let after: Value = gone.json().await.unwrap();
    assert_eq!(after["connected"], false);
    assert_eq!(after["has_token"], false);

    let browse = http
        .get(format!("{base}/api/v1/providers/kumoyami/browse?path=/"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(browse.status(), 400);
}

#[tokio::test]
async fn callback_http_completa_con_token() {
    let (base, token, _dir, _mock) = spawn_with_kumo().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let started: Value = http
        .post(format!("{base}/api/v1/kumoyami/patreon/start"))
        .header("Authorization", &auth)
        .json(&json!({ "server_code": "BCDF-GHJK" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let state = started["state"].as_str().unwrap();
    let callback = http
        .get(format!(
            "{base}/api/v1/kumoyami/patreon/callback?token=kumo-token&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), 200);
    let status: Value = http
        .get(format!("{base}/api/v1/kumoyami/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["connected"], true);
    assert_no_secrets(&status.to_string());
}
