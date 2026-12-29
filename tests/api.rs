use openlist_descargas::engine::DownloadManager;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;

async fn spawn() -> (String, String, tempfile::TempDir) {
    let (base, token, dir, _) = spawn_state().await;
    (base, token, dir)
}

async fn spawn_state() -> (
    String,
    String,
    tempfile::TempDir,
    std::sync::Arc<ServerState>,
) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    fs::write(nas.join("disco1").join("nota.txt"), b"hola nas").unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-de-prueba".to_string();
    let state = ServerState::new(paths, manager, nas, token.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    state.set_listen_port(addr.port());
    let app = router(state.clone());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (format!("http://{addr}"), token, dir, state)
}

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

#[tokio::test]
async fn salud_openapi_y_token() {
    let (base, token, _dir) = spawn().await;
    let http = client();
    let health = http
        .get(format!("{base}/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    let openapi = http
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(openapi.status(), 200);
    let spec: Value = openapi.json().await.unwrap();
    assert_eq!(spec["openapi"], "3.0.3");
    assert!(spec["paths"]["/api/v1/queues"].is_object());

    let denied = http
        .get(format!("{base}/api/v1/queues"))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let ok = http
        .get(format!("{base}/api/v1/queues"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);

    let page = http.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(page.status(), 200);
    let html = page.text().await.unwrap();
    assert!(html.contains("manifest.webmanifest"));
    assert!(html.contains("apple-mobile-web-app-capable"));
    let manifest = http
        .get(format!("{base}/manifest.webmanifest"))
        .send()
        .await
        .unwrap();
    assert_eq!(manifest.status(), 200);
}

#[tokio::test]
async fn nas_lista_crea_sube_range_borra_y_bloquea_traversal() {
    let (base, token, _dir) = spawn().await;
    let http = client();
    let auth = format!("Bearer {token}");

    let list = http
        .get(format!("{base}/api/v1/nas/list?path=disco1"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), 200);
    let body: Value = list.json().await.unwrap();
    assert!(body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == "nota.txt"));
    assert!(!body["drives"].as_array().unwrap().is_empty());

    let mkdir = http
        .post(format!("{base}/api/v1/nas/mkdir"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/nueva" }))
        .send()
        .await
        .unwrap();
    assert_eq!(mkdir.status(), 200);

    let upload = http
        .post(format!(
            "{base}/api/v1/nas/upload?path=disco1/nueva&name=subido.txt"
        ))
        .header("Authorization", &auth)
        .body("archivo subido")
        .send()
        .await
        .unwrap();
    assert_eq!(upload.status(), 200);

    let full = http
        .get(format!("{base}/api/v1/nas/file?path=disco1/nota.txt"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(full.status(), 200);
    assert_eq!(full.bytes().await.unwrap().as_ref(), b"hola nas");

    let range = http
        .get(format!(
            "{base}/api/v1/nas/file?path=disco1/nota.txt&token={token}"
        ))
        .header("Range", "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(range.status(), 206);
    assert_eq!(range.bytes().await.unwrap().as_ref(), b"hola");

    let traversal = http
        .get(format!("{base}/api/v1/nas/list?path=../"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), 400);

    let delete = http
        .delete(format!(
            "{base}/api/v1/nas/entry?path=disco1/nueva/subido.txt"
        ))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(delete.status(), 200);
}

async fn wait_fs_job(http: &reqwest::Client, base: &str, auth: &str, job_id: &str) -> Value {
    for _ in 0..80 {
        let response = http
            .get(format!("{base}/api/v1/nas/jobs/{job_id}"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let job: Value = response.json().await.unwrap();
        let status = job["status"].as_str().unwrap_or("");
        if status == "done"
            || status == "error"
            || status == "cancelled"
            || status == "completed"
            || status == "failed"
            || status == "canceled"
        {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("el trabajo {job_id} no terminó");
}

#[tokio::test]
async fn nas_copia_mueve_renombra_y_trabajos_entre_rutas() {
    let (base, token, dir) = spawn().await;
    let http = client();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco2")).unwrap();
    fs::create_dir_all(nas.join("disco1").join("origen")).unwrap();
    fs::write(nas.join("disco1").join("origen").join("dato.txt"), b"copia nas").unwrap();

    let rename = http
        .post(format!("{base}/api/v1/nas/rename"))
        .header("Authorization", &auth)
        .json(&json!({ "from": "disco1/nota.txt", "to": "disco1/nota-renombrada.txt" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rename.status(), 200);
    assert!(nas.join("disco1").join("nota-renombrada.txt").is_file());
    assert!(!nas.join("disco1").join("nota.txt").exists());

    let copy = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/origen"],
            "dest_dir": "disco2",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(copy.status(), 202);
    let copy_body: Value = copy.json().await.unwrap();
    let copy_id = copy_body["job_id"].as_str().unwrap().to_string();
    let copy_job = wait_fs_job(&http, &base, &auth, &copy_id).await;
    assert_eq!(copy_job["status"], "completed");
    assert_eq!(
        fs::read(nas.join("disco2").join("origen").join("dato.txt")).unwrap(),
        b"copia nas"
    );
    assert!(nas.join("disco1").join("origen").join("dato.txt").is_file());

    let copy_again = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/origen/dato.txt"],
            "dest_dir": "disco2/origen",
            "conflict": "rename"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(copy_again.status(), 202);
    let again_id = copy_again.json::<Value>().await.unwrap()["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let again_job = wait_fs_job(&http, &base, &auth, &again_id).await;
    assert_eq!(again_job["status"], "completed");
    assert!(nas.join("disco2").join("origen").join("dato (2).txt").is_file());

    let moved = http
        .post(format!("{base}/api/v1/nas/move"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["disco1/nota-renombrada.txt"],
            "dest_dir": "disco2",
            "conflict": "overwrite"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), 202);
    let move_id = moved.json::<Value>().await.unwrap()["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let move_job = wait_fs_job(&http, &base, &auth, &move_id).await;
    assert_eq!(move_job["status"], "completed");
    assert_eq!(
        fs::read(nas.join("disco2").join("nota-renombrada.txt")).unwrap(),
        b"hola nas"
    );
    assert!(!nas.join("disco1").join("nota-renombrada.txt").exists());

    let listed = http
        .get(format!("{base}/api/v1/nas/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 200);
    let jobs: Value = listed.json().await.unwrap();
    assert!(jobs["jobs"].as_array().unwrap().len() >= 3);

    let missing = http
        .get(format!("{base}/api/v1/nas/jobs/no-existe"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let traversal = http
        .post(format!("{base}/api/v1/nas/copy"))
        .header("Authorization", &auth)
        .json(&json!({
            "sources": ["../secreto.txt"],
            "dest_dir": "disco2",
            "conflict": "skip"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), 400);

    let openapi: Value = http
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(openapi["paths"]["/api/v1/nas/copy"].is_object());
    assert!(openapi["paths"]["/api/v1/nas/move"].is_object());
    assert!(openapi["paths"]["/api/v1/nas/rename"].is_object());
    assert!(openapi["paths"]["/api/v1/nas/jobs/{id}"].is_object());
}

#[tokio::test]
async fn colas_y_boveda() {
    let (base, token, dir) = spawn().await;
    let http = client();
    let auth = format!("Bearer {token}");
    let dest = dir.path().join("hdds").join("disco1");

    let created = http
        .post(format!("{base}/api/v1/queues"))
        .header("Authorization", &auth)
        .json(&json!({
            "name": "NAS",
            "dest_dir": dest,
            "max_parallel": 2,
            "auto_extract": true,
            "extract_dir": dest.join("extraido"),
            "delete_archive_after_extract": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 200);
    let queue: Value = created.json().await.unwrap();
    assert_eq!(queue["auto_extract"], true);
    assert_eq!(queue["delete_archive_after_extract"], false);
    let id = queue["id"].as_str().unwrap().to_string();

    let patched = http
        .patch(format!("{base}/api/v1/queues/{id}"))
        .header("Authorization", &auth)
        .json(&json!({ "name": "NAS 2", "max_parallel": 3 }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let patched: Value = patched.json().await.unwrap();
    assert_eq!(patched["name"], "NAS 2");

    let pause = http
        .post(format!("{base}/api/v1/queues/{id}/pause"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(pause.status(), 200);

    let added = http
        .post(format!("{base}/api/v1/archive-passwords"))
        .header("Authorization", &auth)
        .json(&json!({ "label": "Series", "password": "secreto-zip" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 200);
    let added: Value = added.json().await.unwrap();
    assert_eq!(added["masked"], "••••••••");
    assert!(added.get("password").is_none());
    let pid = added["id"].as_str().unwrap().to_string();

    let listed = http
        .get(format!("{base}/api/v1/archive-passwords"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    let listed: Value = listed.json().await.unwrap();
    let text = listed.to_string();
    assert!(!text.contains("secreto-zip"));

    let deleted = http
        .delete(format!("{base}/api/v1/archive-passwords/{pid}"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);

    let settings = http
        .patch(format!("{base}/api/v1/settings"))
        .header("Authorization", &auth)
        .json(&json!({
            "default_auto_extract": true,
            "default_extract_dir": dest.join("salida"),
            "default_delete_archive_after_extract": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(settings.status(), 200);
}

fn write_zip(path: &std::path::Path, password: Option<&str>) {
    let dir = path.parent().unwrap();
    let payload = dir.join("hola.txt");
    fs::write(&payload, b"contenido nas").unwrap();
    let mut cmd = std::process::Command::new("zip");
    cmd.current_dir(dir).arg("-j");
    if let Some(password) = password {
        cmd.args(["-P", password]);
    }
    cmd.arg(path.file_name().unwrap()).arg("hola.txt");
    assert!(cmd.status().unwrap().success());
    let _ = fs::remove_file(payload);
}

async fn wait_job(http: &reqwest::Client, base: &str, auth: &str, job_id: &str) -> Value {
    for _ in 0..50 {
        let listed: Value = http
            .get(format!("{base}/api/v1/nas/extract/jobs"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(job) = listed["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|job| job["job_id"] == job_id || job["id"] == job_id)
        {
            let status = job["status"].as_str().unwrap_or("");
            if status == "done" || status == "error" || status == "completed" || status == "failed" || status == "canceled" {
                return job.clone();
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("el trabajo {job_id} no terminó");
}

#[tokio::test]
async fn nas_extract_zip_boveda_clave_y_traversal() {
    let (base, token, dir, state) = spawn_state().await;
    let http = client();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds").join("disco1");

    write_zip(&nas.join("plano.zip"), None);
    let plain = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/plano.zip", "dest_dir": "disco1/plano" }))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 202);
    let plain: Value = plain.json().await.unwrap();
    let job = wait_job(&http, &base, &auth, plain["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "completed");
    assert_eq!(
        fs::read_to_string(nas.join("plano").join("plano").join("hola.txt")).unwrap(),
        "contenido nas"
    );

    let added = http
        .post(format!("{base}/api/v1/archive-passwords"))
        .header("Authorization", &auth)
        .json(&json!({ "label": "Series", "password": "clave-boveda" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 200);
    write_zip(&nas.join("secreto.zip"), Some("clave-boveda"));
    let locked = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/secreto.zip", "dest_dir": "disco1/secreto" }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked.status(), 202);
    let locked: Value = locked.json().await.unwrap();
    let job = wait_job(&http, &base, &auth, locked["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "completed", "{}", job);
    assert_eq!(
        fs::read_to_string(nas.join("secreto").join("secreto").join("hola.txt")).unwrap(),
        "contenido nas"
    );

    write_zip(&nas.join("guardar.zip"), Some("nueva-clave"));
    let saved = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({
            "path": "disco1/guardar.zip",
            "dest_dir": "disco1/guardar",
            "password": "nueva-clave",
            "save_password": true,
            "save_password_label": "Guardada"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 202);
    let saved: Value = saved.json().await.unwrap();
    let job = wait_job(&http, &base, &auth, saved["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "completed", "{}", job);
    let vault = state.paths.archive_passwords_file();
    let mode = fs::metadata(&vault).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let listed: Value = http
        .get(format!("{base}/api/v1/archive-passwords"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(listed.to_string().contains("Guardada"));
    assert!(!listed.to_string().contains("nueva-clave"));

    let traversal = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "../plano.zip" }))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), 400);

    let outside = dir.path().join("fuera");
    let dest_escape = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({
            "path": "disco1/plano.zip",
            "dest_dir": outside.to_string_lossy()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(dest_escape.status(), 400);

    let jobs: Value = http
        .get(format!("{base}/api/v1/nas/extract/jobs"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(jobs["jobs"].as_array().unwrap().len() >= 3);

    if std::process::Command::new("rar")
        .arg("-iver")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        let payload = nas.join("hola-rar.txt");
        fs::write(&payload, b"rar nas").unwrap();
        let status = std::process::Command::new("rar")
            .current_dir(&nas)
            .args(["a", "-m0", "-ep", "-hpclave-rar", "obra.rar", "hola-rar.txt"])
            .status()
            .unwrap();
        assert!(status.success());
        let _ = fs::remove_file(payload);
        let started = http
            .post(format!("{base}/api/v1/nas/extract"))
            .header("Authorization", &auth)
            .json(&json!({
                "path": "disco1/obra.rar",
                "dest_dir": "disco1/obra-rar",
                "password": "clave-rar"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(started.status(), 202);
        let started: Value = started.json().await.unwrap();
        let job = wait_job(&http, &base, &auth, started["job_id"].as_str().unwrap()).await;
        assert_eq!(job["status"], "completed", "{}", job);
        assert_eq!(
            fs::read_to_string(nas.join("obra-rar").join("obra").join("hola-rar.txt")).unwrap(),
            "rar nas"
        );
    }
}

#[tokio::test]
async fn cast_stream_range_y_caducidad() {
    let (base, token, dir, state) = spawn_state().await;
    let http = client();
    let file = dir.path().join("hdds").join("disco1").join("peli.mp4");
    fs::write(&file, b"0123456789abcdef").unwrap();
    let cast_id = state
        .cast
        .open_stream(file.clone(), "peli.mp4".into());

    let denied = http
        .get(format!("{base}/api/v1/cast/devices"))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);

    let full = http
        .get(format!("{base}/api/v1/cast/stream/{cast_id}/peli.mp4"))
        .send()
        .await
        .unwrap();
    assert_eq!(full.status(), 200);
    assert_eq!(full.headers()["content-type"], "video/mp4");
    assert_eq!(full.headers()["accept-ranges"], "bytes");
    assert_eq!(full.headers()["transfermode.dlna.org"], "Streaming");
    assert!(full.headers().get("contentfeatures.dlna.org").is_some());
    assert_eq!(full.bytes().await.unwrap().as_ref(), b"0123456789abcdef");

    let range = http
        .get(format!("{base}/api/v1/cast/stream/{cast_id}/peli.mp4"))
        .header("Range", "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(range.status(), 206);
    assert_eq!(range.bytes().await.unwrap().as_ref(), b"0123");

    state.cast.expire_all_for_test();
    let expired = http
        .get(format!("{base}/api/v1/cast/stream/{cast_id}/peli.mp4"))
        .send()
        .await
        .unwrap();
    assert_eq!(expired.status(), 404);

    let cast_id = state.cast.open_stream(file, "peli.mp4".into());
    let stop = http
        .post(format!("{base}/api/v1/cast/control"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({ "action": "stop" }))
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), 200);
    let stopped = http
        .get(format!("{base}/api/v1/cast/stream/{cast_id}/peli.mp4"))
        .send()
        .await
        .unwrap();
    assert_eq!(stopped.status(), 404);

    let openapi: Value = http
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(openapi["paths"]["/api/v1/nas/extract"].is_object());
    assert!(openapi["paths"]["/api/v1/cast/play"].is_object());
    assert!(openapi["paths"]["/api/v1/cast/stream/{cast_id}/{filename}"].is_object());
}

fn write_named_zip(path: &std::path::Path, inner_name: &str, contents: &str) {
    let dir = path.parent().unwrap();
    let payload = dir.join(inner_name);
    fs::write(&payload, contents.as_bytes()).unwrap();
    let status = std::process::Command::new("zip")
        .current_dir(dir)
        .arg("-j")
        .arg(path.file_name().unwrap())
        .arg(inner_name)
        .status()
        .unwrap();
    assert!(status.success());
    let _ = fs::remove_file(payload);
}

#[tokio::test]
async fn nas_extract_subcarpeta_configurable() {
    let (base, token, dir, _state) = spawn_state().await;
    let http = client();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds").join("disco1");

    write_named_zip(&nas.join("uno.zip"), "uno.txt", "uno");
    write_named_zip(&nas.join("dos.zip"), "dos.txt", "dos");

    let omitted = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/uno.zip", "dest_dir": "disco1/con-carpeta" }))
        .send()
        .await
        .unwrap();
    assert_eq!(omitted.status(), 202);
    let omitted: Value = omitted.json().await.unwrap();
    let job = wait_job(&http, &base, &auth, omitted["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "completed", "{}", job);
    assert_eq!(job["create_subfolder"], true);
    assert_eq!(
        fs::read_to_string(nas.join("con-carpeta").join("uno").join("uno.txt")).unwrap(),
        "uno"
    );
    assert!(!nas.join("con-carpeta").join("uno.txt").exists());

    let flat = http
        .post(format!("{base}/api/v1/extractions"))
        .header("Authorization", &auth)
        .json(&json!({
            "paths": ["disco1/uno.zip", "disco1/dos.zip"],
            "dest_dir": "disco1/junto",
            "create_subfolder": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(flat.status(), 202);
    let flat: Value = flat.json().await.unwrap();
    for job in flat["jobs"].as_array().unwrap() {
        assert_eq!(job["create_subfolder"], false);
        let done = wait_job(&http, &base, &auth, job["id"].as_str().unwrap()).await;
        assert_eq!(done["status"], "completed", "{}", done);
        assert_eq!(done["create_subfolder"], false);
    }
    assert_eq!(
        fs::read_to_string(nas.join("junto").join("uno.txt")).unwrap(),
        "uno"
    );
    assert_eq!(
        fs::read_to_string(nas.join("junto").join("dos.txt")).unwrap(),
        "dos"
    );
    assert!(!nas.join("junto").join("uno").exists());
    assert!(!nas.join("junto").join("dos").exists());

    let explicit = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({
            "path": "disco1/dos.zip",
            "dest_dir": "disco1/explicito",
            "create_subfolder": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(explicit.status(), 202);
    let explicit: Value = explicit.json().await.unwrap();
    let job = wait_job(&http, &base, &auth, explicit["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "completed", "{}", job);
    assert_eq!(job["create_subfolder"], true);
    assert_eq!(
        fs::read_to_string(nas.join("explicito").join("dos").join("dos.txt")).unwrap(),
        "dos"
    );
}

#[tokio::test]
async fn cola_guarda_modo_horario_y_limite() {
    let (base, token, dir) = spawn().await;
    let http = client();
    let auth = format!("Bearer {token}");
    let dest = dir.path().join("hdds").join("disco1");

    let created = http
        .post(format!("{base}/api/v1/queues"))
        .header("Authorization", &auth)
        .json(&json!({
            "name": "Noche",
            "dest_dir": dest,
            "start_mode": "scheduled",
            "schedule_start": "23:00",
            "schedule_end": "07:00",
            "schedule_days": [1, 2, 3, 4, 5],
            "speed_limit_mbps": 1.5
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 200);
    let queue: Value = created.json().await.unwrap();
    assert_eq!(queue["start_mode"], "scheduled");
    assert_eq!(queue["schedule_start"], "23:00");
    assert_eq!(queue["schedule_end"], "07:00");
    assert_eq!(queue["schedule_days"], json!([1, 2, 3, 4, 5]));
    assert_eq!(queue["speed_limit_kbps"], 1500);
    assert_eq!(queue["speed_limit_mbps"], 1.5);
    assert!(queue["schedule_active"].is_boolean());
    assert!(queue["waiting_for_schedule"].is_boolean());
    assert!(queue["next_window_label"].as_str().unwrap().len() > 0);
    let id = queue["id"].as_str().unwrap().to_string();

    let patched = http
        .patch(format!("{base}/api/v1/queues/{id}"))
        .header("Authorization", &auth)
        .json(&json!({
            "start_mode": "manual",
            "speed_limit_kbps": 0
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let patched: Value = patched.json().await.unwrap();
    assert_eq!(patched["start_mode"], "manual");
    assert_eq!(patched["paused"], true);
    assert_eq!(patched["speed_limit_kbps"], 0);
}
