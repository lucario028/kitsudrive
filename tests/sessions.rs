mod common;

use common::drive_mock::{spawn_drive_mock, DriveMockConfig};
use common::kumo_mock::{spawn_kumo_mock, KumoMockConfig};
use common::mock::{spawn_mock, MockConfig};
use openlist_descargas::engine::{wait_until_idle, DownloadManager};
use openlist_descargas::gdrive::DriveEndpoints;
use openlist_descargas::gdrive_oauth::TokenSet;
use openlist_descargas::kumoyami::KumoEndpoints;
use openlist_descargas::models::{
    AppConfig, AuthMode, ConnectionProfile, DownloadQueue, SourceKind, TaskStatus,
};
use openlist_descargas::persist::{self, StorePaths};
use openlist_descargas::recursive::QueuedFile;
use openlist_descargas::sessions::{
    auto_connect_from_saved, can_auto_connect, connect_and_load_drive, connect_and_load_kumo,
    connect_and_load_openlist, SessionHub,
};
use std::time::Duration;
use tempfile::tempdir;

fn drive_endpoints(mock: &common::drive_mock::DriveMockHandle) -> DriveEndpoints {
    DriveEndpoints {
        api_base: mock.api_base.clone(),
        token_url: mock.token_url.clone(),
        auth_url: format!("{}/auth", mock.base_url),
    }
}

fn live_tokens() -> TokenSet {
    TokenSet {
        access_token: "drive-access".into(),
        refresh_token: "drive-refresh".into(),
        expires_at: 9_999_999_999,
        token_type: "Bearer".into(),
    }
}

fn drive_file(name: &str, id: &str, size: u64) -> openlist_descargas::models::RemoteEntry {
    openlist_descargas::models::RemoteEntry {
        name: name.into(),
        path: id.into(),
        size,
        is_dir: false,
        modified: None,
        created: None,
        sign: String::new(),
        obj_type: 0,
        resource_key: String::new(),
        mime_type: "application/octet-stream".into(),
        export_ext: String::new(),
        locked: false,
    }
}

#[tokio::test]
async fn openlist_sigue_conectado_al_cambiar_de_proveedor() {
    let mock = spawn_mock(MockConfig::with_sample_tree()).await;
    let ready = connect_and_load_openlist(&mock.base_url, AuthMode::Guest)
        .await
        .expect("OpenList debía conectar");
    assert!(
        ready.entries.iter().any(|e| e.name == "readme.txt"),
        "{:?}",
        ready.entries.iter().map(|e| &e.name).collect::<Vec<_>>()
    );

    let mut hub = SessionHub::new(SourceKind::OpenList);
    hub.mark_connected(SourceKind::OpenList, ready.user_label.clone(), None);
    hub.store_listing(
        SourceKind::OpenList,
        "/".into(),
        ready.entries.clone(),
        ready.provider.clone(),
    );
    let client = ready.client.clone();

    hub.switch_to(SourceKind::GoogleDrive);
    hub.switch_to(SourceKind::KumoYami);
    assert!(hub.is_connected(SourceKind::OpenList));
    assert_eq!(hub.session(SourceKind::OpenList).status_es(), "Conectado");
    assert!(!hub.session(SourceKind::OpenList).browse.entries.is_empty());

    hub.switch_to(SourceKind::OpenList);
    assert!(hub.is_connected(SourceKind::OpenList));
    assert_eq!(hub.session(SourceKind::OpenList).status_es(), "Conectado");
    assert_eq!(
        hub.session(SourceKind::OpenList).browse.entries.len(),
        ready.entries.len()
    );
    let listed = client.list_all("/", "", false).await.unwrap();
    assert!(listed.entries.iter().any(|e| e.name == "docs"));
}

#[tokio::test]
async fn auto_conecta_y_carga_desde_perfiles_guardados() {
    let openlist = spawn_mock(MockConfig::with_sample_tree()).await;
    let drive = spawn_drive_mock(DriveMockConfig::with_shared_tree()).await;
    let kumo = spawn_kumo_mock(KumoMockConfig::default()).await;

    let dir = tempdir().unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();

    let open_profile = ConnectionProfile::new("Casa", &openlist.base_url, AuthMode::Guest);
    let drive_profile =
        ConnectionProfile::new_drive("Drive", "cliente.apps.googleusercontent.com", "secreto");
    let kumo_profile = ConnectionProfile::new_kumo(
        "Kumo",
        &kumo.base_url,
        &kumo.base_url,
        "",
        AuthMode::Token {
            token: "kumo-token".into(),
        },
    );
    persist::save_drive_token(&paths, &drive_profile.id.to_string(), &live_tokens()).unwrap();
    persist::save_kumo_token(&paths, &kumo_profile.id.to_string(), "kumo-token").unwrap();

    let mut config = AppConfig::default();
    config.last_profile_id = Some(open_profile.id);
    config.last_drive_profile_id = Some(drive_profile.id);
    config.last_kumo_profile_id = Some(kumo_profile.id);
    config.last_source = SourceKind::OpenList;
    config.profiles = vec![
        open_profile.clone(),
        drive_profile.clone(),
        kumo_profile.clone(),
    ];
    persist::save_config(&paths, &config).unwrap();

    assert!(can_auto_connect(
        SourceKind::OpenList,
        &open_profile,
        &paths
    ));
    assert!(can_auto_connect(
        SourceKind::GoogleDrive,
        &drive_profile,
        &paths
    ));
    assert!(can_auto_connect(
        SourceKind::KumoYami,
        &kumo_profile,
        &paths
    ));

    let loaded = persist::load_config(&paths);
    let open_ready = auto_connect_from_saved(
        SourceKind::OpenList,
        &loaded,
        &paths,
        drive_endpoints(&drive),
        &KumoEndpoints {
            directory_base: kumo.directory_base.clone(),
        },
    )
    .await
    .expect("OpenList debía auto-conectar al iniciar");
    match open_ready {
        openlist_descargas::sessions::AutoConnectResult::OpenList { ready, .. } => {
            assert!(!ready.entries.is_empty());
            assert!(ready.entries.iter().any(|e| e.name == "readme.txt"));
        }
        _ => panic!("se esperaba OpenList"),
    }

    let drive_ready = connect_and_load_drive(
        &drive_profile,
        live_tokens(),
        drive_endpoints(&drive),
        Some(paths.clone()),
    )
    .await
    .expect("Drive debía auto-conectar");
    assert!(drive_ready.entries.iter().any(|e| e.name == "mio.txt"));

    let kumo_ready = connect_and_load_kumo(
        &kumo_profile,
        "kumo-token".into(),
        &KumoEndpoints {
            directory_base: kumo.directory_base.clone(),
        },
    )
    .await
    .expect("KumoYami debía auto-conectar");
    assert!(kumo_ready.entries.iter().any(|e| e.name == "readme.txt"));

    let drive_auto = auto_connect_from_saved(
        SourceKind::GoogleDrive,
        &loaded,
        &paths,
        drive_endpoints(&drive),
        &KumoEndpoints {
            directory_base: kumo.directory_base.clone(),
        },
    )
    .await
    .expect("Drive debía auto-conectar desde el perfil guardado");
    match drive_auto {
        openlist_descargas::sessions::AutoConnectResult::Drive { ready, .. } => {
            assert!(ready.entries.iter().any(|e| e.name == "mio.txt"));
        }
        _ => panic!("se esperaba Drive"),
    }

    let kumo_auto = auto_connect_from_saved(
        SourceKind::KumoYami,
        &loaded,
        &paths,
        drive_endpoints(&drive),
        &KumoEndpoints {
            directory_base: kumo.directory_base.clone(),
        },
    )
    .await
    .expect("KumoYami debía auto-conectar desde el perfil guardado");
    match kumo_auto {
        openlist_descargas::sessions::AutoConnectResult::Kumo { ready, .. } => {
            assert!(ready.entries.iter().any(|e| e.name == "Anime"));
        }
        _ => panic!("se esperaba KumoYami"),
    }

    let mut hub = SessionHub::new(SourceKind::OpenList);
    hub.mark_connecting(SourceKind::GoogleDrive);
    assert_eq!(
        hub.session(SourceKind::GoogleDrive).status_es(),
        "Conectando…"
    );
    hub.mark_connected(SourceKind::OpenList, "guest", Some(open_profile.id));
    hub.switch_to(SourceKind::GoogleDrive);
    hub.switch_to(SourceKind::OpenList);
    assert_eq!(hub.session(SourceKind::OpenList).status_es(), "Conectado");
}

#[tokio::test]
async fn descarga_a_la_vez_desde_openlist_drive_y_kumoyami() {
    let mut open_cfg = MockConfig::with_sample_tree();
    open_cfg.chunk_delay_ms = 60;
    let openlist = spawn_mock(open_cfg).await;

    let mut drive_cfg = DriveMockConfig::with_shared_tree();
    drive_cfg.chunk_delay_ms = 900;
    drive_cfg.page_size = 1000;
    let drive = spawn_drive_mock(drive_cfg).await;

    let mut kumo_cfg = KumoMockConfig::default();
    kumo_cfg.chunk_delay_ms = 900;
    let kumo = spawn_kumo_mock(kumo_cfg).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    paths.ensure_dirs().unwrap();

    let open_profile = ConnectionProfile::new("Casa", &openlist.base_url, AuthMode::Guest);
    let drive_profile =
        ConnectionProfile::new_drive("Drive", "cliente.apps.googleusercontent.com", "secreto");
    let kumo_profile = ConnectionProfile::new_kumo(
        "Kumo",
        &kumo.base_url,
        &kumo.base_url,
        "",
        AuthMode::Token {
            token: "kumo-token".into(),
        },
    );
    persist::save_drive_token(&paths, &drive_profile.id.to_string(), &live_tokens()).unwrap();
    persist::save_kumo_token(&paths, &kumo_profile.id.to_string(), "kumo-token").unwrap();

    let manager = DownloadManager::new(paths, false, tokio::runtime::Handle::current());
    manager.set_profiles(vec![
        open_profile.clone(),
        drive_profile.clone(),
        kumo_profile.clone(),
    ]);
    manager.set_drive_endpoints(drive_endpoints(&drive));
    manager.set_active_drive_profile(Some(drive_profile.id));
    manager.set_active_kumo_profile(Some(kumo_profile.id));

    let mut queue = DownloadQueue::new("Tres fuentes", dest.clone());
    queue.max_parallel = 3;
    queue.base_url = openlist.base_url.clone();
    queue.auth = AuthMode::Guest;
    queue.profile_id = Some(open_profile.id);
    queue.drive_profile_id = Some(drive_profile.id);
    queue.kumo_profile_id = Some(kumo_profile.id);
    let qid = manager.create_queue(queue);

    manager.enqueue_files(
        qid,
        vec![QueuedFile::openlist(
            "/grande.bin",
            "openlist-grande.bin",
            32 * 1024,
            "firma-_grande.bin",
        )],
        String::new(),
        openlist.base_url.clone(),
        AuthMode::Guest,
        Some(open_profile.id),
    );
    manager.enqueue_files(
        qid,
        vec![QueuedFile::drive(
            &drive_file("grande.bin", "grande", 24 * 1024),
            "drive-grande.bin",
        )],
        String::new(),
        String::new(),
        AuthMode::Guest,
        Some(drive_profile.id),
    );
    manager.enqueue_files(
        qid,
        vec![QueuedFile::kumo(
            &drive_file("grande.bin", "/grande.bin", 16 * 1024),
            "kumo-grande.bin",
        )],
        String::new(),
        String::new(),
        AuthMode::Guest,
        Some(kumo_profile.id),
    );

    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    let mut overlapped = false;
    while std::time::Instant::now() < deadline {
        if let Some(queue) = manager.queue(qid) {
            let downloading: Vec<_> = queue
                .tasks
                .iter()
                .filter(|t| matches!(t.status, TaskStatus::Downloading | TaskStatus::Resolving))
                .map(|t| t.source)
                .collect();
            if downloading.contains(&SourceKind::OpenList)
                && downloading.contains(&SourceKind::GoogleDrive)
                && downloading.contains(&SourceKind::KumoYami)
            {
                overlapped = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        overlapped,
        "las tres fuentes debían descargar al mismo tiempo: {:?}",
        manager.queue(qid).map(|q| q
            .tasks
            .iter()
            .map(|t| (t.source, t.status, t.error.clone()))
            .collect::<Vec<_>>())
    );

    // Simula un cambio de pestaña: el perfil activo de la UI ya no es el de Drive/Kumo.
    manager.set_active_drive_profile(None);
    manager.set_active_kumo_profile(None);
    manager.set_profiles(vec![open_profile, drive_profile, kumo_profile]);

    assert!(wait_until_idle(&manager, qid, Duration::from_secs(20)).await);
    let snap = manager.queue(qid).unwrap();
    assert!(
        snap.tasks
            .iter()
            .all(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped)),
        "{:?}",
        snap.tasks
            .iter()
            .map(|t| (t.source, &t.relative_path, t.status, &t.error))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        std::fs::read(dest.join("openlist-grande.bin")).unwrap(),
        vec![9u8; 32 * 1024]
    );
    assert_eq!(
        std::fs::read(dest.join("drive-grande.bin")).unwrap(),
        vec![7u8; 24 * 1024]
    );
    assert_eq!(
        std::fs::read(dest.join("kumo-grande.bin")).unwrap(),
        vec![3u8; 16 * 1024]
    );
}
