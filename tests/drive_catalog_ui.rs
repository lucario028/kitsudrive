use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn seed_offline_catalog(config_dir: &Path) {
    let catalog_dir = config_dir.join("drive-catalog");
    fs::create_dir_all(&catalog_dir).unwrap();
    fs::write(
        catalog_dir.join("catalog-index.json"),
        serde_json::to_vec_pretty(&json!({
            "drives": [{
                "serial": "JR1000REAL",
                "model": "HGST",
                "last_label": "HGST_1TB",
                "last_mount_name": "HGST_1TB",
                "total_bytes": 1000,
                "free_bytes": 400,
                "file_count": 1,
                "dir_count": 2,
                "indexed_at": 9,
                "last_seen": 9
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let tree = json!({
        "name": "HGST_1TB",
        "is_dir": true,
        "size": 4,
        "modified": 1,
        "children": [{
            "name": "Peliculas",
            "is_dir": true,
            "size": 4,
            "modified": 1,
            "children": [{
                "name": "Anime",
                "is_dir": true,
                "size": 4,
                "modified": 1,
                "children": [{
                    "name": "capitulo.txt",
                    "is_dir": false,
                    "size": 4,
                    "modified": 1
                }]
            }]
        }]
    });
    let file = fs::File::create(catalog_dir.join("JR1000REAL.tree.json.gz")).unwrap();
    let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    encoder.write_all(&serde_json::to_vec(&tree).unwrap()).unwrap();
    encoder.finish().unwrap();
}

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1").join("Peliculas").join("Anime")).unwrap();
    fs::write(
        nas.join("disco1").join("Peliculas").join("Anime").join("capitulo.txt"),
        b"hola",
    )
    .unwrap();
    fs::create_dir_all(nas.join("HGST_1TB")).unwrap();
    seed_offline_catalog(&paths.config_dir);
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-drive-catalog-ui".to_string();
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
async fn menu_de_disco_catalogo_offline_y_estado_del_mini_pc() {
    let chrome = Path::new("/usr/local/bin/google-chrome");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/drive_catalog_ui.py");
    if !chrome.is_file() || !script.is_file() {
        eprintln!("Chrome o el script de Playwright no están disponibles");
        return;
    }
    let (base, token, dir) = spawn().await;
    let status = Command::new("python3")
        .arg(&script)
        .arg(&base)
        .arg(&token)
        .arg(dir.path().join("hdds"))
        .arg("/opt/cursor/artifacts")
        .status()
        .expect("python3");
    assert!(status.success(), "la UI de discos, catálogo offline o estado del mini PC falló");
}
