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
    let token = "token-upload-jobs".to_string();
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
async fn subida_grande_desactiva_el_limite_y_aparece_en_trabajos() {
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let payload = vec![7u8; 3 * 1024 * 1024 + 512];
    let boundary = "----kitsuUploadBoundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"grande.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&payload);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let upload = http
        .post(format!(
            "{base}/api/v1/nas/upload?path=disco1&size={}",
            payload.len()
        ))
        .header("Authorization", &auth)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(upload.status(), 200, "una subida de más de 3 MiB debe aceptarse");
    let saved: Value = upload.json().await.unwrap();
    assert_eq!(saved["saved"][0], "disco1/grande.bin");

    let written = fs::read(dir.path().join("hdds/disco1/grande.bin")).unwrap();
    assert_eq!(written.len(), payload.len());
    assert_eq!(written[0], 7);

    let jobs: Value = http
        .get(format!("{base}/api/v1/nas/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let upload_job = jobs["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["operation"] == "upload")
        .expect("la subida debe aparecer en Transferencias");
    assert_eq!(upload_job["status"], "completed");
    assert_eq!(upload_job["bytes_total"].as_u64().unwrap(), payload.len() as u64);
    assert_eq!(upload_job["bytes_done"].as_u64().unwrap(), payload.len() as u64);
    assert!(upload_job["speed_history"].as_array().is_some());
}
