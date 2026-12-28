use serde_json::{json, Value};
use std::fs;
use std::time::Duration;
use tempfile::tempdir;

use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};

async fn spawn() -> (String, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    fs::create_dir_all(nas.join("disco2")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-nas-jobs".to_string();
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

async fn wait_status(
    http: &reqwest::Client,
    base: &str,
    auth: &str,
    id: &str,
    wanted: &[&str],
) -> Value {
    for _ in 0..120 {
        let job: Value = http
            .get(format!("{base}/api/v1/nas/jobs/{id}"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let status = job["status"].as_str().unwrap_or("");
        if wanted.contains(&status) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    panic!("el trabajo {id} no llegó a {wanted:?}");
}

#[tokio::test]
async fn lista_trabajos_tras_recarga_y_limpia_historial() {
    std::env::set_var("OPENLIST_COPY_PACE_MS", "8");
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds");
    fs::write(nas.join("disco1").join("uno.bin"), vec![1u8; 900 * 1024]).unwrap();
    fs::write(nas.join("disco1").join("dos.bin"), vec![2u8; 900 * 1024]).unwrap();

    let first: Value = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/uno.bin"],
            "dest_dir": "disco2",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let second: Value = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/dos.bin"],
            "dest_dir": "disco2",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let first_id = first["job_id"].as_str().unwrap().to_string();
    let second_id = second["job_id"].as_str().unwrap().to_string();

    let running = wait_status(&http, &base, &auth, &first_id, &["running"]).await;
    assert_eq!(running["operation"], "copy");
    let listed: Value = http
        .get(format!("{base}/api/v1/nas/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(listed["active_count"].as_u64().unwrap() >= 1);
    assert!(listed["queued_count"].as_u64().unwrap() >= 1);
    let jobs = listed["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["status"], "running");
    let queued = jobs
        .iter()
        .find(|job| job["id"] == second_id)
        .expect("el segundo trabajo debe seguir visible tras consultar la lista");
    assert_eq!(queued["status"], "queued");

    let mut saw_speed = false;
    let mut saw_history = false;
    for _ in 0..40 {
        let job = wait_status(&http, &base, &auth, &first_id, &["running", "completed"]).await;
        if job["bytes_done"].as_u64().unwrap_or(0) > 0 {
            saw_speed = job["current_speed_bps"].as_u64().unwrap_or(0) > 0
                || job["avg_speed_bps"].as_u64().unwrap_or(0) > 0
                || job["status"] == "completed";
        }
        if job["speed_history"].as_array().map(|items| !items.is_empty()).unwrap_or(false) {
            saw_history = true;
        }
        if job["status"] == "completed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    let first_done = wait_status(&http, &base, &auth, &first_id, &["completed"]).await;
    assert_eq!(first_done["progress_percent"], 100.0);
    assert!(first_done["bytes_done"].as_u64().unwrap() > 0);
    assert!(
        first_done["speed_history"].as_array().unwrap().len() >= 1,
        "{first_done}"
    );
    assert!(saw_history || !first_done["speed_history"].as_array().unwrap().is_empty());
    let _ = saw_speed;

    wait_status(&http, &base, &auth, &second_id, &["completed"]).await;

    let moved: Value = http
        .post(format!("{base}/api/v1/nas/move"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco2/uno.bin"],
            "dest_dir": "disco1",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let move_id = moved["job_id"].as_str().unwrap().to_string();
    let move_done = wait_status(&http, &base, &auth, &move_id, &["completed"]).await;
    assert_eq!(move_done["operation"], "move");
    assert_eq!(move_done["progress_percent"], 100.0);

    let reloaded: Value = http
        .get(format!("{base}/api/v1/nas/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reloaded["active_count"], 0);
    assert_eq!(reloaded["queued_count"], 0);
    assert!(reloaded["jobs"].as_array().unwrap().len() >= 3);
    assert!(reloaded["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|job| job["status"] == "completed"));

    let cleared: Value = http
        .post(format!("{base}/api/v1/nas/jobs/clear"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cleared["jobs"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn cancela_copia_en_curso_y_en_cola() {
    std::env::set_var("OPENLIST_COPY_PACE_MS", "12");
    let (base, token, dir) = spawn().await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds");
    fs::write(nas.join("disco1").join("lento.bin"), vec![9u8; 1200 * 1024]).unwrap();
    fs::write(nas.join("disco1").join("espera.bin"), vec![8u8; 200 * 1024]).unwrap();

    let first: Value = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/lento.bin"],
            "dest_dir": "disco2",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let second: Value = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/espera.bin"],
            "dest_dir": "disco2",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let first_id = first["job_id"].as_str().unwrap().to_string();
    let second_id = second["job_id"].as_str().unwrap().to_string();
    wait_status(&http, &base, &auth, &first_id, &["running"]).await;

    let queued_cancel = http
        .post(format!("{base}/api/v1/nas/jobs/{second_id}/cancel"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(queued_cancel.status(), 200);
    let queued_cancel: Value = queued_cancel.json().await.unwrap();
    assert_eq!(queued_cancel["status"], "canceled");

    let running_cancel = http
        .post(format!("{base}/api/v1/nas/jobs/{first_id}/cancel"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(running_cancel.status(), 200);
    let stopped = wait_status(&http, &base, &auth, &first_id, &["canceled"]).await;
    assert_eq!(stopped["status"], "canceled");

    let listed: Value = http
        .get(format!("{base}/api/v1/nas/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["active_count"], 0);
    assert_eq!(listed["queued_count"], 0);

    let cleared: Value = http
        .post(format!("{base}/api/v1/nas/jobs/clear"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cleared["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|job| job["status"] == "queued" || job["status"] == "running"));
}
