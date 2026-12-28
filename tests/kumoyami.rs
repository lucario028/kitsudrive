mod common;

use common::kumo_mock::{spawn_kumo_mock, KumoMockConfig};
use openlist_descargas::engine::{wait_until_idle, DownloadManager};
use openlist_descargas::kumoyami::{
    api_url, lookup_directory, DevicePoll, KumoClient, KumoEndpoints,
};
use openlist_descargas::models::{AuthMode, ConnectionProfile, DownloadQueue, SourceKind, TaskStatus};
use openlist_descargas::persist::{self, StorePaths};
use openlist_descargas::recursive::{expand_kumo_selection, QueuedFile};
use std::collections::HashMap;
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn rutas_exigen_barra_final() {
    let url = api_url("https://nube.example.com", "/files/list", &[("path", "/")]).unwrap();
    assert!(url.contains("/api/v1/files/list/?"), "{url}");
}

#[tokio::test]
async fn info_directorio_y_device_login() {
    let mock = spawn_kumo_mock(KumoMockConfig::default()).await;
    let client = KumoClient::new(&mock.base_url, &mock.base_url, "").unwrap();
    let info = client.info().await.unwrap();
    assert!(info.files);
    assert!(info.library);
    assert!(info.device);
    assert!(info.patreon);
    assert_eq!(mock.accept_language(), "es");

    let dir = lookup_directory(
        "BCDF-GHJK",
        &KumoEndpoints {
            directory_base: mock.directory_base.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(dir.files_url, mock.base_url);

    let start = client.start_device_login().await.unwrap();
    assert_eq!(start.user_code, "BCDF-GHJK");
    assert!(matches!(
        client.poll_device_login(&start.device_code).await.unwrap(),
        DevicePoll::Pending
    ));
    match client.poll_device_login(&start.device_code).await.unwrap() {
        DevicePoll::Approved { token } => assert_eq!(token, "kumo-token"),
        other => panic!("esperaba aprobación, llegó {other:?}"),
    }
}

#[tokio::test]
async fn lista_busca_desbloquea_y_navega_biblioteca() {
    let mock = spawn_kumo_mock(KumoMockConfig::default()).await;
    let client = KumoClient::new(&mock.base_url, &mock.base_url, "kumo-token").unwrap();
    let root = client.list_files("/").await.unwrap();
    let names: Vec<_> = root.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"Anime"), "{names:?}");
    assert!(names.contains(&"readme.txt"), "{names:?}");

    let found = client.search_files("readme").await.unwrap();
    assert!(found.iter().any(|e| e.name == "readme.txt"));

    let locked = client.list_files("/Privado").await.unwrap_err();
    assert!(locked.is_password(), "{locked}");
    client.unlock_files("/Privado", "secreto").await.unwrap();
    let privado = client.list_files("/Privado").await.unwrap();
    assert!(privado.iter().any(|e| e.name == "dato.txt"));

    let libs = client.list_libraries().await.unwrap();
    assert!(libs.iter().any(|e| e.name == "Series"));
    let (series, _) = client.browse_library("series", None).await.unwrap();
    assert!(series.iter().any(|e| e.name.contains("Body")));
    let (_title, children) = client.title("/Series/3 Body Problem (2024)").await.unwrap();
    assert!(children.iter().any(|e| e.name == "episodio.mkv"));
    let lib_found = client.search_library("body").await.unwrap();
    assert!(lib_found.iter().any(|e| e.name.contains("Body")));
    assert!(mock.saw_bearer());
}

#[tokio::test]
async fn encola_carpeta_y_descarga_con_range() {
    let mock = spawn_kumo_mock(KumoMockConfig::default()).await;
    let client = KumoClient::new(&mock.base_url, &mock.base_url, "kumo-token").unwrap();
    let root = client.list_files("/").await.unwrap();
    let anime = root.into_iter().find(|e| e.name == "Anime").unwrap();
    let files = expand_kumo_selection(&client, &[anime], &HashMap::new())
        .await
        .unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.relative_path.as_str()).collect();
    assert!(rels.iter().any(|r| r.ends_with("cap.mkv")), "{rels:?}");
    assert!(files.iter().all(|f| f.source == SourceKind::KumoYami));

    let dir = tempdir().unwrap();
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("grande.bin.part"), vec![3u8; 2000]).unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    let profile = ConnectionProfile::new_kumo(
        "Kumo",
        &mock.base_url,
        &mock.base_url,
        "",
        AuthMode::Token {
            token: "kumo-token".into(),
        },
    );
    persist::save_kumo_token(&paths, &profile.id.to_string(), "kumo-token").unwrap();
    let manager = DownloadManager::new(paths, false, tokio::runtime::Handle::current());
    manager.set_profiles(vec![profile.clone()]);
    manager.set_active_kumo_profile(Some(profile.id));
    let mut queue = DownloadQueue::new("Kumo HDD", dest.clone());
    queue.max_parallel = 2;
    queue.kumo_profile_id = Some(profile.id);
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        files,
        String::new(),
        String::new(),
        AuthMode::Guest,
        Some(profile.id),
    );
    manager.enqueue_files(
        qid,
        vec![QueuedFile::kumo(
            &openlist_descargas::models::RemoteEntry {
                name: "grande.bin".into(),
                path: "/grande.bin".into(),
                size: 16 * 1024,
                is_dir: false,
                modified: None,
                created: None,
                sign: String::new(),
                obj_type: 0,
                resource_key: String::new(),
                mime_type: String::new(),
                export_ext: String::new(),
                locked: false,
            },
            "grande.bin",
        )],
        String::new(),
        String::new(),
        AuthMode::Guest,
        Some(profile.id),
    );
    manager.enqueue_files(
        qid,
        vec![QueuedFile::kumo(
            &openlist_descargas::models::RemoteEntry {
                name: "readme.txt".into(),
                path: "/readme.txt".into(),
                size: 9,
                is_dir: false,
                modified: None,
                created: None,
                sign: String::new(),
                obj_type: 0,
                resource_key: String::new(),
                mime_type: String::new(),
                export_ext: String::new(),
                locked: false,
            },
            "readme.txt",
        )],
        String::new(),
        String::new(),
        AuthMode::Guest,
        Some(profile.id),
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(20)).await);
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
        std::fs::read(dest.join("Anime/Temp/cap.mkv")).unwrap(),
        b"episodio"
    );
    assert_eq!(std::fs::read(dest.join("grande.bin")).unwrap(), vec![3u8; 16 * 1024]);
    assert_eq!(std::fs::read_to_string(dest.join("readme.txt")).unwrap(), "hola kumo");
    assert!(mock.range_hits() >= 1, "debía reanudar con Range");
}
