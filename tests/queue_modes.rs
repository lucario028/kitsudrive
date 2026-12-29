mod common;

use chrono::TimeZone;
use common::mock::{spawn_mock, MockConfig, MockFile};
use openlist_descargas::engine::{wait_until, wait_until_idle, DownloadManager};
use openlist_descargas::models::{AuthMode, DownloadQueue, QueueStartMode, TaskStatus};
use openlist_descargas::persist::{self, StorePaths};
use openlist_descargas::recursive::QueuedFile;
use serde_json::json;
use std::time::Duration;
use tempfile::tempdir;

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> chrono::DateTime<chrono::Local> {
    chrono::Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("hora local válida")
}

async fn manager_and_mock() -> (DownloadManager, common::mock::MockHandle, tempfile::TempDir) {
    let mut cfg = MockConfig::default();
    cfg.files = vec![MockFile {
        path: "/docs/nota.txt".into(),
        data: b"hola cola".to_vec(),
        sign: "s-nota".into(),
    }];
    let mock = spawn_mock(cfg).await;
    let dir = tempdir().unwrap();
    let manager = DownloadManager::new(
        StorePaths::from_root(dir.path().join("store")),
        true,
        tokio::runtime::Handle::current(),
    );
    (manager, mock, dir)
}

fn file() -> QueuedFile {
    QueuedFile::openlist(
        "/docs/nota.txt".to_string(),
        "nota.txt".to_string(),
        9,
        "s-nota".to_string(),
    )
}

#[tokio::test]
async fn auto_empieza_al_encolar() {
    let (manager, mock, dir) = manager_and_mock().await;
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let mut queue = DownloadQueue::new("Auto", dest);
    queue.base_url = mock.base_url.clone();
    queue.auth = AuthMode::Guest;
    let id = manager.create_queue(queue);
    assert_eq!(manager.queue(id).unwrap().start_mode, QueueStartMode::Auto);
    manager.enqueue_files(id, vec![file()], String::new(), mock.base_url.clone(), AuthMode::Guest, None);
    assert!(
        wait_until(&manager, id, Duration::from_secs(8), |queue| {
            queue.tasks.iter().any(|task| task.status != TaskStatus::Pending)
        })
        .await,
        "la cola automática debía arrancar al recibir el archivo"
    );
    assert!(wait_until_idle(&manager, id, Duration::from_secs(8)).await);
}

#[tokio::test]
async fn manual_espera_continuar_y_vuelve_a_esperar() {
    let (manager, mock, dir) = manager_and_mock().await;
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let mut queue = DownloadQueue::new("Manual", dest);
    queue.start_mode = QueueStartMode::Manual;
    queue.base_url = mock.base_url.clone();
    queue.auth = AuthMode::Guest;
    let id = manager.create_queue(queue);
    assert!(manager.queue(id).unwrap().paused);
    manager.enqueue_files(id, vec![file()], String::new(), mock.base_url.clone(), AuthMode::Guest, None);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let held = manager.queue(id).unwrap();
    assert!(held.paused);
    assert_eq!(held.tasks.len(), 1);
    assert_eq!(held.tasks[0].status, TaskStatus::Pending);

    manager.resume_queue(id);
    assert!(wait_until_idle(&manager, id, Duration::from_secs(8)).await);
    let drained = manager.queue(id).unwrap();
    assert!(drained.paused, "al terminar, la cola manual vuelve a esperar");

    manager.enqueue_files(id, vec![file()], String::new(), mock.base_url.clone(), AuthMode::Guest, None);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let again = manager.queue(id).unwrap();
    assert!(again.paused);
    assert!(again
        .tasks
        .iter()
        .any(|task| task.status == TaskStatus::Pending));
}

#[tokio::test]
async fn scheduled_pausa_fuera_y_reanuda_dentro() {
    let (manager, mock, dir) = manager_and_mock().await;
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let mut queue = DownloadQueue::new("Horario", dest);
    queue.start_mode = QueueStartMode::Scheduled;
    queue.schedule_start = "23:00".into();
    queue.schedule_end = "07:00".into();
    queue.schedule_days = vec![1, 2, 3, 4, 5, 6, 7];
    queue.base_url = mock.base_url.clone();
    queue.auth = AuthMode::Guest;
    let id = manager.create_queue(queue);
    manager.apply_queue_schedules_at(at(2026, 12, 29, 12, 0));
    assert!(manager.queue(id).unwrap().paused);
    manager.enqueue_files(id, vec![file()], String::new(), mock.base_url.clone(), AuthMode::Guest, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(manager.queue(id).unwrap().tasks[0].status, TaskStatus::Pending);

    manager.apply_queue_schedules_at(at(2026, 12, 29, 23, 15));
    assert!(!manager.queue(id).unwrap().paused);
    assert!(wait_until_idle(&manager, id, Duration::from_secs(8)).await);

    manager.apply_queue_schedules_at(at(2026, 12, 30, 12, 0));
    let outside = manager.queue(id).unwrap();
    assert!(outside.paused);
    assert!(!outside.schedule_user_hold);
    assert!(!outside.schedule_override);

    manager.apply_queue_schedules_at(at(2026, 12, 29, 23, 15));
    manager.pause_queue(id);
    assert!(manager.queue(id).unwrap().schedule_user_hold);
    manager.apply_queue_schedules_at(at(2026, 12, 29, 23, 40));
    assert!(manager.queue(id).unwrap().paused, "pausar durante la ventana se respeta");

    manager.apply_queue_schedules_at(at(2026, 12, 30, 12, 0));
    manager.resume_queue(id);
    let forced = manager.queue(id).unwrap();
    assert!(!forced.paused);
    assert!(forced.schedule_override);
}

#[test]
fn cola_antigua_sin_modo_sigue_siendo_automatica() {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path());
    paths.ensure_dirs().unwrap();
    let raw = json!({
        "queues": [{
            "id": "11111111-1111-1111-1111-111111111111",
            "name": "Vieja",
            "dest_dir": "/tmp/vieja",
            "max_parallel": 2,
            "paused": false,
            "existing_policy": "skip_if_complete",
            "profile_id": null,
            "base_url": "",
            "auth": { "kind": "guest" },
            "tasks": []
        }]
    });
    std::fs::write(paths.queues_file(), serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    let loaded = persist::load_queues(&paths);
    assert_eq!(loaded.queues[0].start_mode, QueueStartMode::Auto);
    assert_eq!(loaded.queues[0].schedule_start, "00:00");
    assert_eq!(loaded.queues[0].schedule_end, "07:00");
    assert_eq!(loaded.queues[0].schedule_days, vec![1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(loaded.queues[0].speed_limit_kbps, 0);
}
