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
    let token = "token-resilience".to_string();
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

fn write_clip(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x360:rate=12",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "18",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "24",
            "-c:a",
            "aac",
        ])
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg");
    assert!(status.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn el_reproductor_se_reconecta_si_el_stream_se_corta() {
    let chrome = Path::new("/usr/local/bin/google-chrome");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/player_resilience.py");
    if !chrome.is_file() || !script.is_file() {
        eprintln!("Chrome o el script de Playwright no están disponibles");
        return;
    }
    let (base, token, dir) = spawn().await;
    let clip = dir.path().join("hdds/disco1/corte.mp4");
    write_clip(&clip);
    let status = Command::new("python3")
        .arg(&script)
        .arg(&base)
        .arg(&token)
        .arg("disco1/corte.mp4")
        .status()
        .expect("python3");
    assert!(status.success(), "la recuperación automática del reproductor falló");
}
