use openlist_descargas::engine::DownloadManager;
use openlist_descargas::media::keyframe_at_or_before;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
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
    let token = "token-webos".to_string();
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

fn write_clip(path: &std::path::Path) -> bool {
    Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            "16",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "20",
            "-c:a",
            "aac",
        ])
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_webos_no_cambia_el_camino_por_defecto() {
    if !ffmpeg_ok() {
        return;
    }
    let (base, token, dir) = spawn().await;
    let clip = dir.path().join("hdds/disco1/webos.mkv");
    assert!(write_clip(&clip), "ffmpeg debía crear el clip");

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(40))
        .build()
        .unwrap();

    let normal = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/webos.mkv&audio=0&mode=remux&start=0&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(normal.status(), 200);
    assert_eq!(normal.headers().get("x-media-mode").unwrap(), "remux");
    assert_eq!(normal.headers().get("accept-ranges").unwrap(), "none");
    assert!(normal.headers().get("x-kitsu-actual-start").is_none());
    let normal_bytes = normal.bytes().await.unwrap();
    assert!(normal_bytes.len() > 32);

    let webos = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/webos.mkv&audio=0&mode=remux&start=0&client=webos&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(webos.status(), 200);
    assert_eq!(webos.headers().get("x-media-mode").unwrap(), "remux");
    assert!(webos.headers().get("accept-ranges").is_none());
    assert_eq!(webos.headers().get("x-kitsu-actual-start").unwrap(), "0.000");
    let webos_bytes = webos.bytes().await.unwrap();
    assert!(webos_bytes.len() > 32);

    let jumped = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/webos.mkv&audio=0&mode=remux&start=10&token={token}"
        ))
        .send()
        .await
        .unwrap();
    let jumped_mode = jumped
        .headers()
        .get("x-media-mode")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        jumped_mode == "vaapi" || jumped_mode == "software",
        "el salto normal sigue recodificando: {jumped_mode}"
    );
    let _ = jumped.bytes().await.unwrap();

    let key = keyframe_at_or_before(&clip, 10.0);
    assert!(key <= 10.05, "el fotograma clave no puede quedar después de 10: {key}");
    assert!(key >= 0.0);

    let resolved: serde_json::Value = http
        .get(format!(
            "{base}/api/v1/nas/media/keyframe?path=disco1/webos.mkv&at=10&token={token}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let resolved_start = resolved["start"].as_f64().unwrap();
    assert!((resolved_start - key).abs() < 0.05, "{resolved_start} vs {key}");

    let resumed = http
        .get(format!(
            "{base}/api/v1/nas/media/stream?path=disco1/webos.mkv&audio=0&mode=remux&start=10&client=webos&remux_resume=1&token={token}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resumed.status(), 200);
    assert_eq!(resumed.headers().get("x-media-mode").unwrap(), "remux");
    let actual = resumed
        .headers()
        .get("x-kitsu-actual-start")
        .unwrap()
        .to_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((actual - key).abs() < 0.05, "actual {actual} key {key}");
    let resumed_bytes = resumed.bytes().await.unwrap();
    assert!(resumed_bytes.len() > 32);
}
