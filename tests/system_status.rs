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
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-system-status".to_string();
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
async fn estado_del_mini_pc_lee_cpu_ram_y_disco() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let first: Value = http
        .get(format!("{base}/api/v1/system/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    let status: Value = http
        .get(format!("{base}/api/v1/system/status"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status["cpu"]["core_count"].as_u64().unwrap_or(0) >= 1, "{status}");
    assert!(status["cpu"]["model"].as_str().unwrap_or("").len() > 0, "{status}");
    assert!(status["cpu"]["usage_percent"].as_f64().unwrap_or(-1.0) >= 0.0);
    assert!(status["cpu"]["cores"].as_array().map(|cores| cores.len()).unwrap_or(0) >= 1, "{status}");
    assert!(status["cpu"]["history"].as_array().is_some(), "{status}");
    assert!(status["cpu"]["loadavg"]["1m"].as_f64().is_some(), "{status}");
    assert!(status["cpu"]["loadavg"]["5m"].as_f64().is_some(), "{status}");
    assert!(status["cpu"]["loadavg"]["15m"].as_f64().is_some(), "{status}");
    assert!(status["memory"]["total_bytes"].as_u64().unwrap_or(0) > 0, "{status}");
    assert!(status["memory"]["available_bytes"].as_u64().is_some(), "{status}");
    assert!(status["memory"]["cached_bytes"].as_u64().is_some(), "{status}");
    assert!(status["memory"]["swap_total_bytes"].as_u64().is_some(), "{status}");
    assert!(status["storage"]["total_bytes"].as_u64().unwrap_or(0) > 0, "{status}");
    assert!(status["storage"]["free_bytes"].as_u64().is_some(), "{status}");
    assert_eq!(status["storage"]["mount_point"], "/");
    assert!(status["temperatures"].as_array().is_some(), "{status}");
    assert!(status["uptime_secs"].as_u64().unwrap_or(0) > 0, "{status}");
    assert!(status["hostname"].as_str().unwrap_or("").len() > 0, "{status}");
    assert!(status["kernel"].as_str().unwrap_or("").len() > 0, "{status}");
    assert!(status["arch"].as_str().unwrap_or("").len() > 0, "{status}");
    assert!(status.get("wireguard_up").and_then(Value::as_bool).is_some());
    let hdds = status["hdds"].as_array().expect("hdds");
    assert!(!hdds.is_empty(), "{status}");
    let hdd = &hdds[0];
    assert_eq!(hdd["id"], "disco1");
    assert!(hdd["label"].as_str().unwrap_or("").len() > 0, "{hdd}");
    assert!(hdd["used_bytes"].as_u64().is_some(), "{hdd}");
    assert!(hdd["free_bytes"].as_u64().is_some(), "{hdd}");
    assert!(hdd["total_bytes"].as_u64().unwrap_or(0) > 0, "{hdd}");
    assert!(hdd["used_percent"].as_f64().unwrap_or(-1.0) >= 0.0, "{hdd}");
    assert!(hdd["read_bytes_per_sec"].as_f64().is_some(), "{hdd}");
    assert!(hdd["write_bytes_per_sec"].as_f64().is_some(), "{hdd}");
    assert!(hdd["io_util_percent"].as_f64().unwrap_or(-1.0) >= 0.0, "{hdd}");
    assert!(hdd["power_state"].as_str().unwrap_or("").len() > 0, "{hdd}");
    assert!(hdd.get("temperature_c").is_some(), "{hdd}");
    let _ = first;
}
