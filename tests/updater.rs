use openlist_descargas::engine::DownloadManager;
use openlist_descargas::models::{DownloadQueue, DownloadTask, TaskStatus};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::server::{router, ServerState};
use openlist_descargas::updater::{self, ASSET_GZ, ASSET_SUMS};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use tempfile::tempdir;

fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

struct EnvGuard {
    keys: Vec<(String, Option<String>)>,
}

impl EnvGuard {
    fn set(pairs: &[(&str, &str)]) -> Self {
        let mut keys = Vec::new();
        for (key, value) in pairs {
            keys.push(((*key).to_string(), std::env::var(key).ok()));
            std::env::set_var(key, value);
        }
        Self { keys }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, previous) in self.keys.drain(..) {
            match previous {
                Some(value) => std::env::set_var(&key, value),
                None => std::env::remove_var(&key),
            }
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sample_elf() -> Vec<u8> {
    let mut header = vec![0u8; 64];
    header[0..4].copy_from_slice(b"\x7fELF");
    header[4] = 2;
    header[5] = 1;
    header[18] = 0x3E;
    header
}

fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).unwrap();
    encoder.finish().unwrap()
}

async fn spawn_github_mock(commit: &str, gz: Vec<u8>, sums: String, bad_hash: bool) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let gz_hash = if bad_hash {
        "0".repeat(64)
    } else {
        sha256_hex(&gz)
    };
    let sums_body = if sums.is_empty() {
        format!("{gz_hash}  {ASSET_GZ}\n")
    } else {
        sums
    };
    let commit = commit.to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let gz = gz.clone();
            let sums_body = sums_body.clone();
            let commit = commit.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let (status, ctype, body): (&str, &str, Vec<u8>) = if path.ends_with("/releases/latest")
                {
                    let payload = serde_json::json!({
                        "tag_name": "latest",
                        "name": format!("kitsuDrive {}", &commit[..commit.len().min(7)]),
                        "body": format!("commit: {commit}\n\n- build de prueba"),
                        "published_at": "2026-12-29T00:00:00Z",
                        "target_commitish": "main",
                        "assets": [
                            {
                                "name": ASSET_GZ,
                                "browser_download_url": format!("http://{addr}/download/{ASSET_GZ}")
                            },
                            {
                                "name": ASSET_SUMS,
                                "browser_download_url": format!("http://{addr}/download/{ASSET_SUMS}")
                            }
                        ]
                    });
                    ("200 OK", "application/json", payload.to_string().into_bytes())
                } else if path.ends_with(ASSET_GZ) {
                    ("200 OK", "application/gzip", gz)
                } else if path.ends_with(ASSET_SUMS) {
                    ("200 OK", "text/plain", sums_body.into_bytes())
                } else {
                    ("404 Not Found", "text/plain", b"missing".to_vec())
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });
    format!("http://{addr}")
}

async fn spawn_app() -> (String, String, tempfile::TempDir, std::sync::Arc<ServerState>) {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();
    let nas = dir.path().join("hdds");
    fs::create_dir_all(nas.join("disco1")).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let token = "token-updater".to_string();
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

#[tokio::test]
async fn check_informa_version_y_detecta_release_nueva() {
    let _guard = env_lock().lock().unwrap();
    let gz = gzip_bytes(&sample_elf());
    let api = spawn_github_mock("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", gz, String::new(), false).await;
    let update_dir = tempdir().unwrap();
    let _env = EnvGuard::set(&[
        ("KITSUDRIVE_GITHUB_API", &api),
        ("KITSUDRIVE_UPDATE_DIR", update_dir.path().to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_RESTART", "0"),
    ]);
    let (base, token, _dir, _state) = spawn_app().await;
    let http = reqwest::Client::new();
    let denied = http
        .get(format!("{base}/api/v1/system/update/check"))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    let check: Value = http
        .get(format!("{base}/api/v1/system/update/check"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(check["current_commit"].as_str().unwrap_or("").len() > 0, "{check}");
    assert_eq!(check["current_version"], "1.0.0");
    assert!(check["build_date"].as_str().unwrap_or("").len() > 0, "{check}");
    assert_eq!(check["latest_tag"], "latest");
    assert_eq!(
        check["latest_commit"],
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(check["update_available"], true);
    assert_eq!(check["can_update_now"], true);
    assert!(check["asset_url"].as_str().unwrap_or("").contains(ASSET_GZ));
    assert!(check["sha256_url"].as_str().unwrap_or("").contains(ASSET_SUMS));
}

#[tokio::test]
async fn apply_verifica_sha256_reemplaza_el_binario_y_no_reinicia_en_pruebas() {
    let _guard = env_lock().lock().unwrap();
    let raw = sample_elf();
    let gz = gzip_bytes(&raw);
    let api = spawn_github_mock("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", gz, String::new(), false).await;
    let work = tempdir().unwrap();
    let target = work.path().join("openlist-descargas");
    fs::write(&target, b"old-binary").unwrap();
    let update_dir = work.path().join("update");
    let _env = EnvGuard::set(&[
        ("KITSUDRIVE_GITHUB_API", &api),
        ("KITSUDRIVE_UPDATE_DIR", update_dir.to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_TARGET", target.to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_RESTART", "0"),
    ]);
    let (base, token, _dir, _state) = spawn_app().await;
    let http = reqwest::Client::new();
    let applied: Value = http
        .post(format!("{base}/api/v1/system/update/apply"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(applied["restarting"], false, "{applied}");
    assert_eq!(applied["target_tag"], "latest");
    assert_eq!(fs::read(&target).unwrap(), raw);
    assert_eq!(
        fs::read(format!("{}.bak-prev", target.display())).unwrap(),
        b"old-binary"
    );
    updater::verify_elf_x86_64(&target).unwrap();
}

#[tokio::test]
async fn apply_aborta_si_el_sha256_no_coincide() {
    let _guard = env_lock().lock().unwrap();
    let gz = gzip_bytes(&sample_elf());
    let api = spawn_github_mock("cccccccccccccccccccccccccccccccccccccccc", gz, String::new(), true).await;
    let work = tempdir().unwrap();
    let target = work.path().join("openlist-descargas");
    fs::write(&target, b"keep-me").unwrap();
    let _env = EnvGuard::set(&[
        ("KITSUDRIVE_GITHUB_API", &api),
        ("KITSUDRIVE_UPDATE_DIR", work.path().join("update").to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_TARGET", target.to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_RESTART", "0"),
    ]);
    let (base, token, _dir, _state) = spawn_app().await;
    let http = reqwest::Client::new();
    let response = http
        .post(format!("{base}/api/v1/system/update/apply"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    let error = body["error"].as_str().unwrap_or("");
    assert!(error.contains("SHA-256"), "{body}");
    assert_eq!(fs::read(&target).unwrap(), b"keep-me");
}

#[tokio::test]
async fn apply_rechaza_si_hay_una_descarga_activa() {
    let _guard = env_lock().lock().unwrap();
    let gz = gzip_bytes(&sample_elf());
    let api = spawn_github_mock("dddddddddddddddddddddddddddddddddddddddd", gz, String::new(), false).await;
    let work = tempdir().unwrap();
    let target = work.path().join("openlist-descargas");
    fs::write(&target, b"keep-me").unwrap();
    let _env = EnvGuard::set(&[
        ("KITSUDRIVE_GITHUB_API", &api),
        ("KITSUDRIVE_UPDATE_DIR", work.path().join("update").to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_TARGET", target.to_str().unwrap()),
        ("KITSUDRIVE_UPDATE_RESTART", "0"),
    ]);
    let (base, token, dir, state) = spawn_app().await;
    let mut queue = DownloadQueue::new("Activa", dir.path().join("hdds"));
    queue.paused = true;
    let mut task = DownloadTask::new("/activo.bin".into(), "activo.bin".into(), 32, String::new(), String::new());
    task.status = TaskStatus::Downloading;
    queue.tasks.push(task);
    state.manager.create_queue(queue);
    let http = reqwest::Client::new();
    let check: Value = http
        .get(format!("{base}/api/v1/system/update/check"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(check["can_update_now"], false, "{check}");
    assert!(
        check["busy_reason"]
            .as_str()
            .unwrap_or("")
            .contains("descarga"),
        "{check}"
    );
    let response = http
        .post(format!("{base}/api/v1/system/update/apply"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409);
    let body: Value = response.json().await.unwrap();
    assert!(
        body["error"].as_str().unwrap_or("").contains("descarga"),
        "{body}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"keep-me");
}
