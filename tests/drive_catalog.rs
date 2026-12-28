use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::Value;
use std::fs;
use std::time::Duration;
use tempfile::tempdir;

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

async fn wait_catalog(http: &reqwest::Client, base: &str, auth: &str) -> Value {
    for _ in 0..40 {
        let listed: Value = http
            .get(format!("{base}/api/v1/nas/catalog"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if listed["drives"]
            .as_array()
            .map(|drives| drives.iter().any(|drive| drive["indexed_at"].as_u64().unwrap_or(0) > 0))
            .unwrap_or(false)
        {
            return listed;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("el catálogo no terminó de indexar");
}

#[tokio::test]
async fn catalogo_offline_conserva_el_arbol_y_el_serial() {
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let listed = wait_catalog(&http, &base, &auth).await;
    let serial = listed["drives"][0]["serial"].as_str().unwrap().to_string();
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

    fs::rename(dir.path().join("hdds/disco1"), dir.path().join("hdds/disco-renombrado")).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let again = wait_catalog(&http, &base, &auth).await;
    let drives = again["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{again}");
    assert_eq!(drives[0]["serial"], serial);

    fs::rename(
        dir.path().join("hdds/disco-renombrado"),
        dir.path().join("fuera"),
    )
    .unwrap();
    let mut offline = Value::Null;
    for _ in 0..20 {
        offline = http
            .get(format!("{base}/api/v1/nas/catalog"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if offline["drives"][0]["online"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert_eq!(offline["drives"][0]["online"], false, "{offline}");
    let browsed: Value = http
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
        browsed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "capitulo.txt"),
        "{browsed}"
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
