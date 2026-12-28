use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(&nas).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-de-prueba".to_string();
    let state = ServerState::new(paths, manager, nas, token.clone());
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
    (format!("http://{addr}"), token, dir)
}

#[tokio::test]
async fn emparejar_tv_entrega_el_token_una_sola_vez() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let started: Value = http
        .post(format!("{base}/api/v1/auth/pair/start"))
        .header("User-Agent", "TV del salon")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device_id = started["device_id"].as_str().unwrap().to_string();
    let code = started["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 7);
    assert!(started["expires_in"].as_u64().unwrap() <= 300);

    let pending: Value = http
        .get(format!("{base}/api/v1/auth/pair/pending"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(pending["pending"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == code && item["device_label"] == "Televisor"));

    let waiting: Value = http
        .get(format!("{base}/api/v1/auth/pair/poll?device_id={device_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(waiting["status"], "pending");
    assert!(waiting.get("token").is_none());

    let denied = http
        .post(format!("{base}/api/v1/auth/pair/approve"))
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let approved = http
        .post(format!("{base}/api/v1/auth/pair/approve"))
        .header("Authorization", &auth)
        .json(&json!({ "code": code.to_ascii_lowercase().replace('-', "") }))
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status(), 200);

    let first: Value = http
        .get(format!("{base}/api/v1/auth/pair/poll?device_id={device_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["status"], "approved");
    assert_eq!(first["token"], token);

    let second: Value = http
        .get(format!("{base}/api/v1/auth/pair/poll?device_id={device_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second["status"], "expired");
    assert!(second.get("token").is_none());
}

#[tokio::test]
async fn rechazar_y_codigo_invalido() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let started: Value = http
        .post(format!("{base}/api/v1/auth/pair/start"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device_id = started["device_id"].as_str().unwrap().to_string();
    let code = started["code"].as_str().unwrap().to_string();

    let bad = http
        .post(format!("{base}/api/v1/auth/pair/approve"))
        .header("Authorization", &auth)
        .json(&json!({ "code": "ZZZ" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);

    let rejected = http
        .post(format!("{base}/api/v1/auth/pair/reject"))
        .header("Authorization", &auth)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 200);

    let poll: Value = http
        .get(format!("{base}/api/v1/auth/pair/poll?device_id={device_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(poll["status"], "expired");
    assert!(poll.get("token").is_none());
}
