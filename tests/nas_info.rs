use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::Value;
use std::fs;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1").join("serie").join("temp")).unwrap();
    fs::write(nas.join("disco1").join("serie").join("a.bin"), vec![1u8; 1000]).unwrap();
    fs::write(
        nas.join("disco1").join("serie").join("temp").join("b.bin"),
        vec![2u8; 2500],
    )
    .unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-nas-info".to_string();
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
async fn info_de_carpeta_suma_el_peso_recursivo() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let info: Value = http
        .get(format!("{base}/api/v1/nas/info?path=disco1/serie"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["is_dir"], true);
    assert_eq!(info["size"], 3500);
    assert_eq!(info["files"], 2);
    assert_eq!(info["folders"], 1);
    assert_eq!(info["name"], "serie");

    let file: Value = http
        .get(format!("{base}/api/v1/nas/info?path=disco1/serie/a.bin"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(file["is_dir"], false);
    assert_eq!(file["size"], 1000);
    assert_eq!(file["files"], 1);

    let denied = http
        .get(format!("{base}/api/v1/nas/info?path=../secreto"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 400);
}
