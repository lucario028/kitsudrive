use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-tv-oled".to_string();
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

fn write_clip(dir: &Path) -> std::path::PathBuf {
    let srt = dir.join("embedded.srt");
    fs::write(
        &srt,
        "1\n00:00:00,000 --> 00:00:08,000\nSubtitulo LG OLED\n",
    )
    .unwrap();
    let out = dir.join("disco1").join("oled.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x360:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-i",
        ])
        .arg(&srt)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:s:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "srt",
            "-metadata:s:s:0",
            "language=spa",
            "-t",
            "8",
        ])
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg");
    assert!(status.success());
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn layout_preplay_y_subtitulos_tv() {
    let chrome = Path::new("/usr/local/bin/google-chrome");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tv_oled.py");
    if !chrome.is_file() || !script.is_file() {
        eprintln!("Chrome o el script de Playwright no están disponibles");
        return;
    }
    let (base, token, dir) = spawn().await;
    write_clip(dir.path().join("hdds").as_path());
    let artifacts = "/opt/cursor/artifacts";
    let status = Command::new("python3")
        .arg(&script)
        .arg(&base)
        .arg(&token)
        .arg("disco1/oled.mkv")
        .arg(artifacts)
        .status()
        .expect("python3");
    assert!(status.success(), "la verificación OLED de TV falló");
}
