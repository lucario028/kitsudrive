mod common;

use common::mock::{spawn_mock, MockConfig};
use openlist_descargas::engine::{wait_until_idle, DownloadManager};
use openlist_descargas::models::{AuthMode, DownloadQueue, TaskStatus};
use openlist_descargas::openlist::OpenListClient;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::recursive::QueuedFile;
use std::time::Duration;
use tempfile::tempdir;

#[tokio::test]
async fn reanuda_con_range_desde_archivo_part() {
    let mut cfg = MockConfig::with_sample_tree();
    cfg.chunk_delay_ms = 0;
    let mock = spawn_mock(cfg).await;
    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();

    let original = vec![9u8; 32 * 1024];
    let part = dest.join("grande.bin.part");
    std::fs::write(&part, &original[..10_000]).unwrap();

    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        false,
        tokio::runtime::Handle::current(),
    );
    let mut queue = DownloadQueue::new("Resume", dest.clone());
    queue.max_parallel = 1;
    queue.base_url = mock.base_url.clone();
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        vec![QueuedFile::openlist(
            "/grande.bin",
            "grande.bin",
            original.len() as u64,
            "firma-_grande.bin",
        )],
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(15)).await);
    let snap = manager.queue(qid).unwrap();
    assert_eq!(snap.tasks[0].status, TaskStatus::Completed, "{:?}", snap.tasks[0].error);
    let downloaded = std::fs::read(dest.join("grande.bin")).unwrap();
    assert_eq!(downloaded, original);
    assert!(!part.exists(), "el .part debía renombrarse al terminar");
    assert!(
        mock.range_hits() >= 1,
        "debía usarse HTTP Range para reanudar"
    );
}

#[tokio::test]
async fn reintenta_tras_error_y_sigue_redirecciones() {
    let mut cfg = MockConfig::with_sample_tree();
    cfg.redirect_downloads = true;
    let mock = spawn_mock(cfg).await;
    let client = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    client.authenticate().await.unwrap();
    let info = client.get("/readme.txt", "").await.unwrap();
    assert!(info.raw_url.contains("/cdn/"));

    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        false,
        tokio::runtime::Handle::current(),
    );
    let mut queue = DownloadQueue::new("Redirect", dest.clone());
    queue.base_url = mock.base_url.clone();
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        vec![QueuedFile::openlist("/readme.txt", "readme.txt", 13, "")],
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(10)).await);
    let snap = manager.queue(qid).unwrap();
    assert_eq!(
        snap.tasks[0].status,
        TaskStatus::Completed,
        "{:?}",
        snap.tasks[0].error
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("readme.txt")).unwrap(),
        "hola openlist"
    );
}

#[tokio::test]
async fn omite_archivo_ya_completo() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("readme.txt"), b"hola openlist").unwrap();
    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        false,
        tokio::runtime::Handle::current(),
    );
    let mut queue = DownloadQueue::new("Skip", dest.clone());
    queue.base_url = mock.base_url.clone();
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        vec![QueuedFile::openlist("/readme.txt", "readme.txt", 13, "")],
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(10)).await);
    let snap = manager.queue(qid).unwrap();
    assert_eq!(snap.tasks[0].status, TaskStatus::Skipped);
}
