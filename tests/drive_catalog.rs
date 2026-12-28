use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use tempfile::tempdir;

fn write_seed_catalog(config_dir: &std::path::Path, serial: &str) {
    let catalog_dir = config_dir.join("drive-catalog");
    fs::create_dir_all(&catalog_dir).unwrap();
    fs::write(
        catalog_dir.join("catalog-index.json"),
        serde_json::to_vec_pretty(&json!({
            "drives": [
                {
                    "serial": "inode-45826-251989",
                    "model": "",
                    "last_label": "HGST_1TB",
                    "last_mount_name": "HGST_1TB",
                    "total_bytes": 15032385536u64,
                    "free_bytes": 12884901888u64,
                    "file_count": 0,
                    "dir_count": 0,
                    "indexed_at": 1,
                    "last_seen": 1
                },
                {
                    "serial": serial,
                    "model": "HGST",
                    "last_label": "HGST_1TB",
                    "last_mount_name": "HGST_1TB",
                    "total_bytes": 1000,
                    "free_bytes": 400,
                    "file_count": 1,
                    "dir_count": 2,
                    "indexed_at": 9,
                    "last_seen": 9
                }
            ]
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
    let file = fs::File::create(catalog_dir.join(format!("{serial}.tree.json.gz"))).unwrap();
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
        b"hola catalogo",
    )
    .unwrap();
    fs::create_dir_all(nas.join("HGST_1TB")).unwrap();
    write_seed_catalog(&paths.config_dir, "JR1000REAL");
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-drive-catalog".to_string();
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
async fn catalogo_offline_conserva_el_arbol_y_el_serial() {
    let (base, token, _dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let listed: Value = http
        .get(format!("{base}/api/v1/nas/catalog"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let drives = listed["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{listed}");
    assert_eq!(drives[0]["serial"], "JR1000REAL");
    assert_eq!(drives[0]["online"], false);
    let serial = "JR1000REAL";
    let nested: Value = http
        .get(format!(
            "{base}/api/v1/nas/catalog/{serial}/list?path=Peliculas/Anime"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        nested["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "capitulo.txt"),
        "{nested}"
    );

    let drives_listed: Value = http
        .get(format!("{base}/api/v1/nas/drives"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<_> = drives_listed["drives"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|drive| drive["path"].as_str().or_else(|| drive["name"].as_str()))
        .collect();
    assert!(
        names.iter().any(|name| name.contains("disco1")),
        "{drives_listed}"
    );
    assert!(
        !names.iter().any(|name| name.contains("HGST_1TB")),
        "la carpeta vacía desmontada no debe listarse: {drives_listed}"
    );

    let search: Value = http
        .get(format!("{base}/api/v1/nas/catalog/{serial}/search?q=capitulo"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        search["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "capitulo.txt"),
        "{search}"
    );
}
