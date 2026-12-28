use openlist_descargas::engine::DownloadManager;
use openlist_descargas::models::{DownloadQueue, DownloadTask, TaskStatus};
use openlist_descargas::persist::{self, StorePaths};
use tempfile::tempdir;

fn task(name: &str, status: TaskStatus) -> DownloadTask {
    let mut task = DownloadTask::new(
        format!("/{name}"),
        name.into(),
        32,
        String::new(),
        String::new(),
    );
    task.status = status;
    if status == TaskStatus::Failed {
        task.error = Some("falló".into());
    }
    if status == TaskStatus::Completed {
        task.downloaded = 32;
    }
    task
}

#[tokio::test]
async fn crud_de_cola_pausa_edita_limpia_reintenta_y_borra() {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path());
    paths.ensure_dirs().unwrap();
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();

    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let mut queue = DownloadQueue::new("HDD Archivo", dest.clone());
    queue.max_parallel = 2;
    queue.paused = true;
    queue.tasks = vec![
        task("listo.txt", TaskStatus::Completed),
        task("roto.txt", TaskStatus::Failed),
        task("sigue.txt", TaskStatus::Paused),
    ];
    let id = manager.create_queue(queue);

    manager.set_max_parallel(id, 5);
    manager.rename_queue(id, "HDD Editada".into());
    manager.update_queue(id, |q| {
        q.dest_dir = dest.join("nueva");
        q.max_parallel = 4;
    });
    manager.clear_completed(id);
    manager.retry_failed(id);
    manager.pause_queue(id);

    let paused = manager.queue(id).unwrap();
    assert_eq!(paused.name, "HDD Editada");
    assert_eq!(paused.max_parallel, 4);
    assert_eq!(paused.dest_dir, dest.join("nueva"));
    assert!(paused.paused);
    assert_eq!(paused.tasks.len(), 2);
    assert!(paused
        .tasks
        .iter()
        .all(|t| t.status == TaskStatus::Paused || t.status == TaskStatus::Pending));
    assert!(paused.tasks.iter().any(|t| t.relative_path == "roto.txt"));

    manager.resume_queue(id);
    let resumed = manager.queue(id).unwrap();
    assert!(!resumed.paused);
    assert!(resumed
        .tasks
        .iter()
        .all(|t| t.status == TaskStatus::Pending));

    let stored = persist::load_queues(&paths);
    let saved = stored.queues.iter().find(|q| q.id == id).unwrap();
    assert_eq!(saved.name, "HDD Editada");
    assert_eq!(saved.max_parallel, 4);
    assert!(!saved.paused);

    manager.delete_queue(id);
    assert!(manager.queue(id).is_none());
    assert!(persist::load_queues(&paths)
        .queues
        .iter()
        .all(|q| q.id != id));
}

#[tokio::test]
async fn controles_por_archivo_pausan_reanudan_cancelan_y_reintentan() {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path());
    paths.ensure_dirs().unwrap();
    let dest = dir.path().join("usb");
    std::fs::create_dir_all(&dest).unwrap();

    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    let mut queue = DownloadQueue::new("USB", dest);
    queue.paused = true;
    let pending = task("uno.txt", TaskStatus::Pending);
    let failed = task("dos.txt", TaskStatus::Failed);
    let pending_id = pending.id;
    let failed_id = failed.id;
    queue.tasks = vec![pending, failed];
    let id = manager.create_queue(queue);

    manager.pause_task(id, pending_id);
    assert_eq!(
        manager.queue(id).unwrap().tasks[0].status,
        TaskStatus::Paused
    );

    manager.resume_task(id, pending_id);
    assert_eq!(
        manager.queue(id).unwrap().tasks[0].status,
        TaskStatus::Pending
    );

    manager.cancel_task(id, pending_id);
    assert_eq!(
        manager.queue(id).unwrap().tasks[0].status,
        TaskStatus::Cancelled
    );

    manager.retry_task(id, failed_id);
    let retried = manager
        .queue(id)
        .unwrap()
        .tasks
        .into_iter()
        .find(|t| t.id == failed_id)
        .unwrap();
    assert_eq!(retried.status, TaskStatus::Pending);
    assert!(retried.error.is_none());

    let stored = persist::load_queues(&paths);
    let saved = stored.queues.iter().find(|q| q.id == id).unwrap();
    assert_eq!(
        saved
            .tasks
            .iter()
            .find(|t| t.id == pending_id)
            .unwrap()
            .status,
        TaskStatus::Cancelled
    );
    assert_eq!(
        saved
            .tasks
            .iter()
            .find(|t| t.id == failed_id)
            .unwrap()
            .status,
        TaskStatus::Pending
    );
}
