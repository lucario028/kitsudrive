mod common;

use common::mock::{spawn_mock, MockConfig};
use openlist_descargas::engine::{wait_until_idle, DownloadManager};
use openlist_descargas::models::{AuthMode, DownloadQueue, TaskStatus};
use openlist_descargas::openlist::OpenListClient;
use openlist_descargas::persist::StorePaths;
use openlist_descargas::recursive::expand_selection;
use std::collections::HashMap;
use std::time::Duration;
use tempfile::tempdir;

#[tokio::test]
async fn encola_carpeta_conservando_estructura() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let client = OpenListClient::new(&mock.base_url, AuthMode::Guest).unwrap();
    client.authenticate().await.unwrap();
    let listing = client.list_all("/", "", false).await.unwrap();
    let docs = listing
        .entries
        .iter()
        .find(|e| e.name == "docs")
        .cloned()
        .unwrap();
    let files = expand_selection(&client, "/", &[docs], &HashMap::new())
        .await
        .unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.relative_path.as_str()).collect();
    assert!(rels.contains(&"docs/guia.txt"), "{rels:?}");
    assert!(rels.contains(&"docs/nested/nota.txt"), "{rels:?}");

    let dir = tempdir().unwrap();
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let handle = tokio::runtime::Handle::current();
    let manager = DownloadManager::new(StorePaths::from_root(dir.path().join("store")), false, handle);
    let mut queue = DownloadQueue::new("HDD", dest.clone());
    queue.max_parallel = 2;
    queue.base_url = mock.base_url.clone();
    queue.auth = AuthMode::Guest;
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        files,
        String::new(),
        mock.base_url.clone(),
        AuthMode::Guest,
        None,
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(15)).await);
    let snap = manager.queue(qid).unwrap();
    assert!(
        snap.tasks
            .iter()
            .all(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped)),
        "{:?}",
        snap.tasks
            .iter()
            .map(|t| (&t.relative_path, t.status, &t.error))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("docs/guia.txt")).unwrap(),
        "guia de usuario"
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("docs/nested/nota.txt")).unwrap(),
        "nota anidada"
    );
}
