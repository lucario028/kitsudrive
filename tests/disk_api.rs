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
    fs::create_dir_all(nas.join("disco1")).unwrap();
    fs::write(nas.join("disco1").join("nota.txt"), b"hola").unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-disk-api".to_string();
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
async fn listado_de_discos_incluye_energia_y_temperatura_opcionales() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let listed: Value = http
        .get(format!("{base}/api/v1/nas/drives"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let drives = listed["drives"].as_array().expect("drives");
    assert!(!drives.is_empty());
    let drive = &drives[0];
    let power = drive["power_state"].as_str().unwrap_or("");
    assert!(
        power == "active" || power == "standby" || power == "unknown",
        "power_state inesperado: {power}"
    );
    assert!(drive.get("temperature_c").is_some());
    if !drive["temperature_c"].is_null() {
        assert!(drive["temperature_c"].as_i64().is_some());
    }

    let again: Value = http
        .get(format!("{base}/api/v1/nas/drives"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let again_power = again["drives"][0]["power_state"].as_str().unwrap_or("");
    assert!(
        again_power == "active" || again_power == "standby" || again_power == "unknown",
        "power_state inesperado en la segunda lectura: {again_power}"
    );
}

#[tokio::test]
async fn acciones_de_disco_rechazan_nombres_inseguros_y_el_disco_del_sistema() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let bad = http
        .get(format!("{base}/api/v1/nas/drives/../smart"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert!(bad.status() == 400 || bad.status() == 404);

    let nested = http
        .get(format!("{base}/api/v1/nas/drives/disco1/extra/smart"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert!(nested.status() == 400 || nested.status() == 404);

    let smart: Value = http
        .get(format!("{base}/api/v1/nas/drives/disco1/smart"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(smart.get("health").is_some());
    assert!(smart.get("power_state").is_some());
    assert!(smart.get("available").is_some());

    for action in ["standby", "wake", "unmount"] {
        let response = http
            .post(format!("{base}/api/v1/nas/drives/disco1/{action}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{action} no debe tocar el disco del sistema");
        let body: Value = response.json().await.unwrap();
        let error = body["error"].as_str().unwrap_or("");
        assert!(
            error.contains("independiente") || error.contains("sistema") || error.contains("disco"),
            "{action}: {error}"
        );
    }
}
