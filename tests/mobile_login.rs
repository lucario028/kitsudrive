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
    fs::write(nas.join("disco1").join("nota.txt"), b"hola").unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-mobile-login".to_string();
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_movil_muestra_archivos_y_descargas() {
    let chrome = Path::new("/usr/local/bin/google-chrome");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mobile_login.py");
    if !chrome.is_file() || !script.is_file() {
        eprintln!("Chrome o el script de Playwright no están disponibles");
        return;
    }
    let (base, token, _dir) = spawn().await;
    let artifacts = "/opt/cursor/artifacts";
    let status = Command::new("python3")
        .arg(&script)
        .arg(&base)
        .arg(&token)
        .arg(artifacts)
        .status()
        .expect("python3");
    assert!(status.success(), "la verificación móvil falló");
}
