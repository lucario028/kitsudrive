use openlist_descargas::engine::DownloadManager;
use openlist_descargas::models::{DownloadQueue, DownloadTask, TaskStatus};
use openlist_descargas::persist::StorePaths;
use tempfile::tempdir;

#[tokio::test]
async fn colas_sobreviven_al_reinicio() {
    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path());
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();

    let id = {
        let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
        let mut queue = DownloadQueue::new("HDD Archivo", dest.clone());
        queue.max_parallel = 4;
        queue.paused = true;
        let mut task = DownloadTask::new(
            "/docs/guia.txt".into(),
            "docs/guia.txt".into(),
            20,
            String::new(),
            String::new(),
        );
        task.status = TaskStatus::Paused;
        task.downloaded = 8;
        queue.tasks.push(task);
        let id = manager.create_queue(queue);
        manager.persist_now();
        id
    };

    let restored = DownloadManager::new(paths, true, tokio::runtime::Handle::current());
    let queue = restored.queue(id).expect("la cola debía persistir");
    assert_eq!(queue.name, "HDD Archivo");
    assert_eq!(queue.max_parallel, 4);
    assert!(queue.paused);
    assert_eq!(queue.tasks.len(), 1);
    assert_eq!(queue.tasks[0].relative_path, "docs/guia.txt");
    assert_eq!(queue.tasks[0].downloaded, 8);
    assert_eq!(queue.tasks[0].status, TaskStatus::Paused);
}
