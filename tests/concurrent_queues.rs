mod common;

use common::mock::{spawn_mock, MockConfig, MockFile};
use openlist_descargas::engine::{wait_until, wait_until_idle, DownloadManager};
use openlist_descargas::models::{AuthMode, DownloadQueue, TaskStatus};
use openlist_descargas::persist::StorePaths;
use openlist_descargas::recursive::QueuedFile;
use std::time::Duration;
use tempfile::tempdir;

fn many_files(prefix: &str, n: usize, size: usize) -> Vec<MockFile> {
    (0..n)
        .map(|i| MockFile {
            path: format!("/{prefix}/f{i}.bin"),
            data: vec![i as u8; size],
            sign: format!("s-{prefix}-{i}"),
        })
        .collect()
}

#[tokio::test]
async fn dos_colas_corren_en_paralelo_con_limites_propios() {
    let mut cfg = MockConfig::default();
    cfg.chunk_delay_ms = 25;
    cfg.folders = vec![
        common::mock::MockFolder {
            path: "/a".into(),
            password: None,
        },
        common::mock::MockFolder {
            path: "/b".into(),
            password: None,
        },
    ];
    cfg.files = many_files("a", 6, 8 * 1024);
    cfg.files.extend(many_files("b", 6, 8 * 1024));
    let mock = spawn_mock(cfg).await;

    let dir = tempdir().unwrap();
    let dest_a = dir.path().join("hdd-a");
    let dest_b = dir.path().join("hdd-b");
    std::fs::create_dir_all(&dest_a).unwrap();
    std::fs::create_dir_all(&dest_b).unwrap();

    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        false,
        tokio::runtime::Handle::current(),
    );

    let mut qa = DownloadQueue::new("Cola A", dest_a.clone());
    qa.max_parallel = 1;
    qa.base_url = mock.base_url.clone();
    qa.auth = AuthMode::Guest;
    let id_a = manager.create_queue(qa);

    let mut qb = DownloadQueue::new("Cola B", dest_b.clone());
    qb.max_parallel = 2;
    qb.base_url = mock.base_url.clone();
    qb.auth = AuthMode::Guest;
    let id_b = manager.create_queue(qb);

    let files_a: Vec<_> = (0..6)
        .map(|i| QueuedFile::openlist(format!("/a/f{i}.bin"), format!("f{i}.bin"), 8 * 1024, format!("s-a-{i}")))
        .collect();
    let files_b: Vec<_> = (0..6)
        .map(|i| QueuedFile::openlist(format!("/b/f{i}.bin"), format!("f{i}.bin"), 8 * 1024, format!("s-b-{i}")))
        .collect();

    mock.reset_max_inflight();
    let _ = mock.current_inflight();
    manager.enqueue_files(
        id_a,
        files_a,
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    manager.enqueue_files(
        id_b,
        files_b,
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );

    let both_running = wait_until(&manager, id_a, Duration::from_secs(5), |q| {
        q.active_count() >= 1
    })
    .await;
    assert!(both_running, "la cola A debía arrancar");
    assert!(
        wait_until(&manager, id_b, Duration::from_secs(5), |q| q.active_count() >= 1).await,
        "la cola B debía arrancar sin esperar a A"
    );

    // Observar el pico de concurrencia mientras ambas colas trabajan.
    let start = std::time::Instant::now();
    let mut saw_overlap = false;
    let mut max_a = 0usize;
    let mut max_b = 0usize;
    while start.elapsed() < Duration::from_secs(8) {
        let a = manager.queue(id_a).unwrap();
        let b = manager.queue(id_b).unwrap();
        max_a = max_a.max(a.active_count());
        max_b = max_b.max(b.active_count());
        if a.active_count() >= 1 && b.active_count() >= 1 {
            saw_overlap = true;
        }
        if a.tasks.iter().all(|t| t.status.is_terminal())
            && b.tasks.iter().all(|t| t.status.is_terminal())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(saw_overlap, "las dos colas debían descargar al mismo tiempo");
    assert!(max_a <= 1, "la cola A no debía superar 1 descarga, vio {max_a}");
    assert!(max_b <= 2, "la cola B no debía superar 2 descargas, vio {max_b}");

    assert!(wait_until_idle(&manager, id_a, Duration::from_secs(20)).await);
    assert!(wait_until_idle(&manager, id_b, Duration::from_secs(20)).await);

    let a = manager.queue(id_a).unwrap();
    let b = manager.queue(id_b).unwrap();
    assert!(a.tasks.iter().all(|t| t.status == TaskStatus::Completed));
    assert!(b.tasks.iter().all(|t| t.status == TaskStatus::Completed));
    assert!(dest_a.join("f0.bin").exists());
    assert!(dest_b.join("f5.bin").exists());
}

#[tokio::test]
async fn cambiar_limite_en_caliente() {
    let mut cfg = MockConfig::default();
    cfg.chunk_delay_ms = 30;
    cfg.folders = vec![common::mock::MockFolder {
        path: "/c".into(),
        password: None,
    }];
    cfg.files = many_files("c", 5, 6 * 1024);
    let mock = spawn_mock(cfg).await;
    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        false,
        tokio::runtime::Handle::current(),
    );
    let mut q = DownloadQueue::new("Dinamica", dest);
    q.max_parallel = 1;
    q.base_url = mock.base_url.clone();
    let id = manager.create_queue(q);
    let files: Vec<_> = (0..5)
        .map(|i| QueuedFile::openlist(format!("/c/f{i}.bin"), format!("f{i}.bin"), 6 * 1024, ""))
        .collect();
    manager.enqueue_files(
        id,
        files,
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    assert!(wait_until(&manager, id, Duration::from_secs(4), |q| q.active_count() == 1).await);
    manager.set_max_parallel(id, 3);
    let raised = wait_until(&manager, id, Duration::from_secs(4), |q| q.active_count() >= 2).await;
    assert!(raised, "al subir el límite debían arrancar más descargas");
    assert!(wait_until_idle(&manager, id, Duration::from_secs(20)).await);
}
