use openlist_descargas::engine::DownloadManager;
use openlist_descargas::extract::{parse_7z_progress, parse_unrar_progress};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn parsea_salida_unrar_y_7z() {
    let (percent, name) = parse_unrar_progress("Extracting  temporada/cap01.mkv  42%");
    assert_eq!(percent, Some(42.0));
    assert_eq!(name.as_deref(), Some("temporada/cap01.mkv"));
    let (percent, name) = parse_7z_progress(" 18% 4 - disco/archivo.bin");
    assert_eq!(percent, Some(18.0));
    assert_eq!(name.as_deref(), Some("disco/archivo.bin"));
    let (percent, _) = parse_unrar_progress("  42%");
    assert_eq!(percent, Some(42.0));
    let (percent, name) = parse_7z_progress(" 28% - big.bin");
    assert_eq!(percent, Some(28.0));
    assert_eq!(name.as_deref(), Some("big.bin"));
}

fn write_slow_tools(dir: &std::path::Path) -> std::path::PathBuf {
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    let log = dir.join("concurrency.log");
    let script = format!(
        r#"#!/bin/sh
log="{log}"
lock="{lock}"
trap 'rm -f "$lock"; exit 143' TERM INT
if [ "$1" = "lb" ]; then
  echo hola.txt
  exit 0
fi
if [ "$1" = "l" ]; then
  echo "Path = hola.txt"
  exit 0
fi
if [ -f "$lock" ]; then
  echo overlap >> "$log"
  exit 2
fi
echo start >> "$log"
echo $$ > "$lock"
echo " 12% 1 - hola.txt"
sleep 2
dest=""
for arg in "$@"; do
  case "$arg" in
    -o*) dest="${{arg#-o}}" ;;
  esac
done
if [ -z "$dest" ]; then
  for arg in "$@"; do dest="$arg"; done
fi
dest="${{dest%/}}"
mkdir -p "$dest"
echo ok > "$dest/hola.txt"
echo "100%"
rm -f "$lock"
echo done >> "$log"
exit 0
"#,
        log = log.display(),
        lock = dir.join("running.lock").display(),
    );
    for name in ["unrar", "7z", "unzip", "unar"] {
        let path = tools.join(name);
        fs::write(&path, &script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    tools
}

async fn spawn_with_tools(tools: &std::path::Path) -> (String, String, tempfile::TempDir) {
    std::env::set_var("OPENLIST_EXTRACT_TOOLS", tools);
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-cola".to_string();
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

async fn wait_status(http: &reqwest::Client, base: &str, auth: &str, id: &str, wanted: &[&str]) -> Value {
    for _ in 0..80 {
        let listed: Value = http
            .get(format!("{base}/api/v1/extractions"))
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
            .find(|job| job["id"] == id)
        {
            let status = job["status"].as_str().unwrap_or("");
            if wanted.contains(&status) {
                return job.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("el trabajo {id} no llegó a {wanted:?}");
}

#[tokio::test]
async fn cola_estricta_cancelar_y_limpiar() {
    let tools_dir = tempdir().unwrap();
    let tools = write_slow_tools(tools_dir.path());
    let (base, token, dir) = spawn_with_tools(&tools).await;
    let http = reqwest::Client::new();
    let auth = format!("Bearer {token}");
    let nas = dir.path().join("hdds").join("disco1");
    fs::write(nas.join("uno.zip"), b"zip").unwrap();
    fs::write(nas.join("dos.zip"), b"zip").unwrap();
    fs::write(nas.join("tres.zip"), b"zip").unwrap();

    let first: Value = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/uno.zip", "dest_dir": "disco1/uno" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let second: Value = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "paths": ["disco1/dos.zip", "disco1/tres.zip"], "dest_dir": "disco1/lote" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let first_id = first["job_id"].as_str().unwrap().to_string();
    let second_id = second["jobs"][0]["id"].as_str().unwrap().to_string();
    let third_id = second["jobs"][1]["id"].as_str().unwrap().to_string();

    let running = wait_status(&http, &base, &auth, &first_id, &["running"]).await;
    assert_eq!(running["status"], "running");
    let listed: Value = http
        .get(format!("{base}/api/v1/extractions"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["max_concurrent"], 1);
    assert_eq!(listed["active_count"], 1);
    assert!(listed["queued_count"].as_u64().unwrap() >= 1);
    let second_now = listed["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["id"] == second_id)
        .unwrap();
    assert_eq!(second_now["status"], "queued");

    let canceled = http
        .post(format!("{base}/api/v1/extractions/{third_id}/cancel"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(canceled.status(), 200);
    let canceled: Value = canceled.json().await.unwrap();
    assert_eq!(canceled["status"], "canceled");

    let done = wait_status(&http, &base, &auth, &first_id, &["completed"]).await;
    assert_eq!(done["status"], "completed");
    let second_done = wait_status(&http, &base, &auth, &second_id, &["completed", "running"]).await;
    assert!(
        second_done["status"] == "running" || second_done["status"] == "completed",
        "{second_done}"
    );
    wait_status(&http, &base, &auth, &second_id, &["completed"]).await;

    let log = fs::read_to_string(tools_dir.path().join("concurrency.log")).unwrap_or_default();
    assert!(!log.contains("overlap"), "{log}");

    let fourth: Value = http
        .post(format!("{base}/api/v1/nas/extract"))
        .header("Authorization", &auth)
        .json(&json!({ "path": "disco1/uno.zip", "dest_dir": "disco1/uno-otra" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fourth_id = fourth["job_id"].as_str().unwrap().to_string();
    wait_status(&http, &base, &auth, &fourth_id, &["running"]).await;
    let stop = http
        .post(format!("{base}/api/v1/extractions/{fourth_id}/cancel"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), 200);
    let stopped = wait_status(&http, &base, &auth, &fourth_id, &["canceled"]).await;
    assert_eq!(stopped["status"], "canceled");

    let cleared: Value = http
        .post(format!("{base}/api/v1/extractions/clear"))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let leftover = cleared["jobs"].as_array().unwrap();
    assert!(leftover.iter().all(|job| {
        job["status"] == "queued" || job["status"] == "running"
    }));
    std::env::remove_var("OPENLIST_EXTRACT_TOOLS");
}
