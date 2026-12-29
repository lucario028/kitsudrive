mod common;

use common::mock::{spawn_mock, MockConfig};
use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

async fn spawn_with_openlist() -> (String, String, tempfile::TempDir, common::mock::MockHandle) {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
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
    (format!("http://{addr}"), token, dir, mock)
}

#[tokio::test]
async fn openlist_busca_en_toda_la_cuenta() {
    let (base, token, _dir, mock) = spawn_with_openlist().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let connected = http
        .post(format!("{base}/api/v1/providers/openlist/connect"))
        .header("Authorization", &auth)
        .json(&json!({ "base_url": mock.base_url }))
        .send()
        .await
        .unwrap();
    assert_eq!(connected.status(), 200);

    let search = http
        .get(format!(
            "{base}/api/v1/cloud/search?source=openlist&q=guia&path=/"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);
    let body: Value = search.json().await.unwrap();
    let names: Vec<&str> = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(names.iter().any(|name| *name == "guia.txt"), "{names:?}");

    let folder = http
        .get(format!(
            "{base}/api/v1/providers/openlist/search?q=docs&path=/"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(folder.status(), 200);
    let folder_body: Value = folder.json().await.unwrap();
    let folder_names: Vec<&str> = folder_body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(
        folder_names.iter().any(|name| *name == "docs"),
        "{folder_names:?}"
    );
}
