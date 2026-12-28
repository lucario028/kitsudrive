use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use std::process::Command;
use std::time::Duration;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-pretranscode".to_string();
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

fn ffmpeg_ok() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn write_clip(path: &std::path::Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x120:rate=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=22050",
            "-t",
            "1.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

async fn wait_status(
    http: &reqwest::Client,
    base: &str,
    auth: &str,
    id: &str,
    wanted: &[&str],
) -> Value {
    for _ in 0..80 {
        let job: Value = http
            .get(format!("{base}/api/v1/stream/pretranscode/{id}"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if wanted.contains(&job["status"].as_str().unwrap_or("")) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("el trabajo {id} no llegó a {wanted:?}");
}

#[tokio::test]
async fn pretranscode_completa_sirve_y_cancela() {
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    let missing = http
        .post(format!("{base}/api/v1/stream/pretranscode"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/no-existe.mkv", "audio": 0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 400);

    if !ffmpeg_ok() {
        return;
    }
    let clip = dir.path().join("hdds").join("disco1").join("clip.mp4");
    write_clip(&clip);

    let started = http
        .post(format!("{base}/api/v1/stream/pretranscode"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/clip.mp4", "audio": 0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), 202);
    let started: Value = started.json().await.unwrap();
    let id = started["id"].as_str().unwrap().to_string();
    let done = wait_status(&http, &base, &auth, &id, &["completed", "failed"]).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["progress_percent"], 100.0);
    assert!(done["bytes"].as_u64().unwrap() > 0);

    let file = http
        .get(format!(
            "{base}/api/v1/stream/pretranscode/{id}/file?token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    let bytes = file.bytes().await.unwrap();
    assert!(bytes.len() > 32);
    assert_eq!(&bytes[4..8], b"ftyp");

    let range = http
        .get(format!(
            "{base}/api/v1/stream/pretranscode/{id}/file?token={token}"
        ))
        .header("Range", "bytes=0-15")
        .send()
        .await
        .unwrap();
    assert_eq!(range.status(), 206);

    let slow = dir.path().join("hdds").join("disco1").join("largo.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x360:rate=24",
            "-t",
            "8",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&slow)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let second: Value = http
        .post(format!("{base}/api/v1/stream/pretranscode"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/largo.mp4", "audio": 0 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let second_id = second["id"].as_str().unwrap().to_string();
    wait_status(&http, &base, &auth, &second_id, &["running", "completed"]).await;
    let canceled = http
        .post(format!(
            "{base}/api/v1/stream/pretranscode/{second_id}/cancel"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(canceled.status(), 200);
    let canceled: Value = canceled.json().await.unwrap();
    assert_eq!(canceled["status"], "canceled");
    let after = http
        .get(format!(
            "{base}/api/v1/stream/pretranscode/{second_id}/file?token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), 400);
}
