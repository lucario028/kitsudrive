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
    fs::create_dir_all(nas.join("disco1").join("Anime")).unwrap();
    fs::write(nas.join("disco1").join("Anime").join("cap.mkv"), b"video").unwrap();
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
async fn perfiles_historial_y_presencia_en_vivo() {
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let created: Value = http
        .post(format!("{base}/api/v1/users"))
        .header("Authorization", &auth)
        .json(&json!({ "name": "LG TV", "client_id": "tv-1" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["name"], "LG TV");
    assert!(created["avatar_color"].as_str().unwrap().starts_with('#'));

    let listed: Value = http
        .get(format!("{base}/api/v1/users?client_id=tv-1"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["current"]["id"], id);

    let folder: Value = http
        .post(format!("{base}/api/v1/users/{id}/history/folder"))
        .header("Authorization", &auth)
        .json(&json!({
            "drive_id": "disco1",
            "drive_label": "HGST",
            "path": "disco1/Anime",
            "folder_name": "Anime"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(folder["folders"][0]["path"], "disco1/Anime");
    assert_eq!(folder["last_location"]["path"], "disco1/Anime");

    let playback: Value = http
        .post(format!("{base}/api/v1/users/{id}/history/playback"))
        .header("Authorization", &auth)
        .json(&json!({
            "drive_id": "disco1",
            "path": "disco1/Anime/cap.mkv",
            "file_name": "cap.mkv",
            "position_sec": 872.0,
            "duration_sec": 2530.0
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(playback["position_sec"], 872.0);

    let history: Value = http
        .get(format!("{base}/api/users/{id}/history?token={token}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(history["last_location"]["last_file"], "cap.mkv");
    assert_eq!(history["playback"][0]["file_name"], "cap.mkv");

    let users_path = dir.path().join("store").join("config").join("users.json");
    assert!(users_path.exists());

    let beat = http
        .post(format!("{base}/api/v1/presence/heartbeat?token={token}"))
        .json(&json!({
            "client_id": "tv-1",
            "user_id": id,
            "user_name": "LG TV",
            "device_label": "LG TV · Chromium",
            "state": "browsing",
            "section": "Archivos",
            "current_path": "disco1/Anime"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(beat.status(), 200);

    let stream = http
        .post(format!("{base}/api/presence/heartbeat"))
        .header("Authorization", &auth)
        .json(&json!({
            "client_id": "pc-1",
            "user_name": "Luk",
            "device_label": "PC · Firefox",
            "state": "streaming",
            "section": "Archivos",
            "current_path": "disco1/Anime",
            "media_title": "cap.mkv",
            "media_path": "disco1/Anime/cap.mkv",
            "position_sec": 12.0,
            "duration_sec": 100.0,
            "stream_mode": "Remux"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);

    let live: Value = http
        .get(format!("{base}/api/v1/presence/live"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(live["streaming_count"], 1);
    assert_eq!(live["browsing_count"], 1);
    assert_eq!(live["users"][0]["user_name"], "Luk");
    assert_eq!(live["users"][0]["streaming"], true);

    let cleared: Value = http
        .delete(format!("{base}/api/v1/users/{id}/history"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["folders"].as_array().unwrap().len(), 0);
    assert_eq!(cleared["playback"].as_array().unwrap().len(), 0);

    let painted: Value = http
        .patch(format!("{base}/api/v1/users/{id}"))
        .header("Authorization", &auth)
        .json(&json!({ "name": "Sala", "avatar_color": "#2E7D6F", "avatar_icon": "movie" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(painted["name"], "Sala");
    assert_eq!(painted["avatar_color"], "#2E7D6F");
    assert_eq!(painted["avatar_icon"], "movie");

    let deleted = http
        .delete(format!("{base}/api/v1/users/{id}"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
}
