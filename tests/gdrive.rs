mod common;

use common::drive_mock::{spawn_drive_mock, DriveMockConfig};
use openlist_descargas::engine::{wait_until_idle, DownloadManager};
use openlist_descargas::gdrive::{DriveClient, DriveEndpoints};
use openlist_descargas::gdrive_oauth::{
    begin_desktop_oauth, exchange_code, finish_desktop_oauth, refresh_access_token,
    OAuthClientConfig, TokenSet,
};
use openlist_descargas::gdrive_url::parse_drive_ref;
use openlist_descargas::models::{ConnectionProfile, DownloadQueue, SourceKind, TaskStatus};
use openlist_descargas::persist::{self, StorePaths};
use openlist_descargas::recursive::{expand_drive_selection, QueuedFile};
use std::time::Duration;
use tempfile::tempdir;

fn endpoints(mock: &common::drive_mock::DriveMockHandle) -> DriveEndpoints {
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

fn client_for(mock: &common::drive_mock::DriveMockHandle, tokens: TokenSet) -> DriveClient {
    DriveClient::new(
        "cliente.apps.googleusercontent.com",
        "secreto",
        tokens,
        "perfil-drive",
        endpoints(mock),
        None,
    )
    .unwrap()
}

#[test]
fn parsea_enlaces_compartidos_de_drive() {
    let folder = parse_drive_ref(
        "https://drive.google.com/drive/folders/1A2B3C4D5E6F7G8H9I0J?resourcekey=0-abc",
    )
    .unwrap();
    assert_eq!(folder.id, "1A2B3C4D5E6F7G8H9I0J");
    assert_eq!(folder.resource_key.as_deref(), Some("0-abc"));

    let u0 =
        parse_drive_ref("https://drive.google.com/drive/u/0/folders/1A2B3C4D5E6F7G8H9I0J").unwrap();
    assert_eq!(u0.id, "1A2B3C4D5E6F7G8H9I0J");

    let open = parse_drive_ref("https://drive.google.com/open?id=1A2B3C4D5E6F7G8H9I0J").unwrap();
    assert_eq!(open.id, "1A2B3C4D5E6F7G8H9I0J");

    let file =
        parse_drive_ref("https://drive.google.com/file/d/1A2B3C4D5E6F7G8H9I0J/view?resourcekey=rk")
            .unwrap();
    assert_eq!(file.id, "1A2B3C4D5E6F7G8H9I0J");
    assert_eq!(file.resource_key.as_deref(), Some("rk"));

    let raw = parse_drive_ref("1A2B3C4D5E6F7G8H9I0J").unwrap();
    assert_eq!(raw.id, "1A2B3C4D5E6F7G8H9I0J");
}

#[tokio::test]
async fn refresca_token_oauth_y_completa_loopback() {
    let mock = spawn_drive_mock(DriveMockConfig::default()).await;
    let http = reqwest::Client::new();
    let cfg = OAuthClientConfig {
        client_id: "cliente".into(),
        client_secret: "secreto".into(),
        auth_url: format!("{}/auth", mock.base_url),
        token_url: mock.token_url.clone(),
    };
    let refreshed = refresh_access_token(&http, &cfg, "drive-refresh")
        .await
        .unwrap();
    assert_eq!(refreshed.access_token, "drive-access");
    assert_eq!(refreshed.refresh_token, "drive-refresh");
    assert!(mock.refresh_hits() >= 1);

    let exchanged = exchange_code(&http, &cfg, "codigo-ok", "http://127.0.0.1:9", "verifier")
        .await
        .unwrap();
    assert_eq!(exchanged.refresh_token, "drive-refresh");

    let pending = begin_desktop_oauth(&cfg).await.unwrap();
    let redirect = pending.redirect_uri.clone();
    let state = pending.state.clone();
    let callback = tokio::spawn({
        let redirect = redirect.clone();
        let state = state.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let url = format!("{redirect}/?code=codigo-ok&state={state}");
            reqwest::get(url).await.unwrap();
        }
    });
    let tokens = finish_desktop_oauth(&http, &cfg, pending).await.unwrap();
    callback.await.unwrap();
    assert_eq!(tokens.access_token, "drive-access");
}

#[tokio::test]
async fn lista_carpeta_compartida_con_paginacion_y_atajos() {
    let mock = spawn_drive_mock(DriveMockConfig::with_shared_tree()).await;
    let client = client_for(&mock, live_tokens());

    let shared = client.list_shared_with_me().await.unwrap();
    assert!(shared
        .entries
        .iter()
        .any(|e| e.name == "Carpeta compartida"));
    assert!(
        shared
            .entries
            .iter()
            .any(|e| e.is_dir && e.path == "nested"),
        "el atajo de Compartidos conmigo debía resolverse"
    );
    assert!(mock.last_list_query().contains("sharedWithMe = true"));
    assert!(mock.last_list_query().contains("trashed = false"));
    let shared_flags = mock.last_list_flags();
    assert!(
        shared_flags.contains("supportsAllDrives=true"),
        "{shared_flags}"
    );
    assert!(
        shared_flags.contains("includeItemsFromAllDrives=true"),
        "{shared_flags}"
    );

    let listing = client
        .list_folder("shared-root", Some("rk-shared"))
        .await
        .unwrap();
    let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"guia.txt"), "{names:?}");
    assert!(names.contains(&"extra.txt"), "{names:?}");
    assert!(names.contains(&"Anidada"), "{names:?}");
    assert!(
        listing
            .entries
            .iter()
            .any(|e| e.is_dir && e.path == "nested"),
        "el atajo debía resolverse a la carpeta destino"
    );
    assert!(listing.entries.iter().any(|e| e.export_ext == "docx"));
    assert!(mock.saw_all_drives());

    let mine = client.list_folder("root", None).await.unwrap();
    assert!(mine.entries.iter().any(|e| e.name == "mio.txt"));
    assert!(mock.last_list_query().contains("'root' in parents"));

    let drives = client.list_folder("drives", None).await.unwrap();
    assert!(drives
        .entries
        .iter()
        .any(|e| e.path == "drive:drive-equipo"));
    assert!(drives
        .entries
        .iter()
        .any(|e| e.path == "drive:drive-diseno"));
    assert!(
        mock.drive_list_pages() >= 2,
        "Unidades compartidas debía paginar GET /drive/v3/drives"
    );
    let team = client
        .list_folder("drive:drive-equipo", None)
        .await
        .unwrap();
    assert!(team.entries.iter().any(|e| e.name == "equipo.txt"));
    assert!(
        team.entries
            .iter()
            .any(|e| e.is_dir && e.path == "drive-planos"),
        "el atajo dentro de la unidad compartida debía resolverse"
    );
    let team_flags = mock.last_list_flags();
    assert!(team_flags.contains("corpora=drive"), "{team_flags}");
    assert!(team_flags.contains("driveId=drive-equipo"), "{team_flags}");
    assert_eq!(mock.last_drive_id(), "drive-equipo");
    assert!(
        team_flags.contains("supportsAllDrives=true"),
        "{team_flags}"
    );
    assert!(
        team_flags.contains("includeItemsFromAllDrives=true"),
        "{team_flags}"
    );
    let nested = client.list_folder("drive-planos", None).await.unwrap();
    assert!(nested.entries.iter().any(|e| e.name == "plano.txt"));
}

#[tokio::test]
async fn encola_carpeta_drive_conservando_estructura() {
    let mock = spawn_drive_mock(DriveMockConfig::with_shared_tree()).await;
    let client = client_for(&mock, live_tokens());
    let listing = client
        .list_folder("shared-root", Some("rk-shared"))
        .await
        .unwrap();
    let folder = listing
        .entries
        .iter()
        .find(|e| e.name == "Carpeta compartida" || e.path == "shared-root")
        .cloned()
        .unwrap_or_else(|| {
            let mut entry = listing.entries[0].clone();
            entry.path = "shared-root".into();
            entry.name = "Carpeta compartida".into();
            entry.is_dir = true;
            entry.resource_key = "rk-shared".into();
            entry
        });
    let mut selected = folder;
    selected.path = "shared-root".into();
    selected.name = "Carpeta compartida".into();
    selected.is_dir = true;
    selected.resource_key = "rk-shared".into();

    let files = expand_drive_selection(&client, &[selected]).await.unwrap();
    let rels: Vec<_> = files.iter().map(|f| f.relative_path.as_str()).collect();
    assert!(rels.contains(&"Carpeta compartida/guia.txt"), "{rels:?}");
    assert!(
        rels.contains(&"Carpeta compartida/Anidada/nota.txt")
            || rels.iter().any(|r| r.ends_with("nota.txt")),
        "{rels:?}"
    );
    assert!(files.iter().all(|f| f.source == SourceKind::GoogleDrive));

    let dir = tempdir().unwrap();
    let dest = dir.path().join("hdd");
    std::fs::create_dir_all(&dest).unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    let profile =
        ConnectionProfile::new_drive("Drive", "cliente.apps.googleusercontent.com", "secreto");
    persist::save_drive_token(&paths, &profile.id.to_string(), &live_tokens()).unwrap();
    let manager = DownloadManager::new(paths, false, tokio::runtime::Handle::current());
    manager.set_profiles(vec![profile.clone()]);
    manager.set_drive_endpoints(endpoints(&mock));
    manager.set_active_drive_profile(Some(profile.id));
    let mut queue = DownloadQueue::new("Drive HDD", dest.clone());
    queue.max_parallel = 2;
    queue.drive_profile_id = Some(profile.id);
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        files,
        String::new(),
        String::new(),
        openlist_descargas::models::AuthMode::Guest,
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
        std::fs::read_to_string(dest.join("Carpeta compartida/guia.txt")).unwrap(),
        "guia compartida"
    );
}

#[tokio::test]
async fn colas_drive_concurrentes_reanudan_con_range() {
    let mut cfg = DriveMockConfig::with_shared_tree();
    cfg.chunk_delay_ms = 20;
    cfg.page_size = 1000;
    let mock = spawn_drive_mock(cfg).await;
    let dir = tempdir().unwrap();
    let dest_a = dir.path().join("a");
    let dest_b = dir.path().join("b");
    std::fs::create_dir_all(&dest_a).unwrap();
    std::fs::create_dir_all(&dest_b).unwrap();
    std::fs::write(dest_a.join("grande.bin.part"), vec![7u8; 4000]).unwrap();

    let paths = StorePaths::from_root(dir.path().join("store"));
    let profile = ConnectionProfile::new_drive("Drive", "cliente", "secreto");
    persist::save_drive_token(&paths, &profile.id.to_string(), &live_tokens()).unwrap();
    let manager = DownloadManager::new(paths.clone(), true, tokio::runtime::Handle::current());
    manager.set_profiles(vec![profile.clone()]);
    manager.set_drive_endpoints(endpoints(&mock));
    manager.set_active_drive_profile(Some(profile.id));

    let mut qa = DownloadQueue::new("Cola A", dest_a.clone());
    qa.max_parallel = 1;
    qa.drive_profile_id = Some(profile.id);
    let id_a = manager.create_queue(qa);
    let mut qb = DownloadQueue::new("Cola B", dest_b.clone());
    qb.max_parallel = 2;
    qb.drive_profile_id = Some(profile.id);
    let id_b = manager.create_queue(qb);

    let mut grande = QueuedFile::drive(
        &openlist_descargas::models::RemoteEntry {
            name: "grande.bin".into(),
            path: "grande".into(),
            size: 24 * 1024,
            is_dir: false,
            modified: None,
            created: None,
            sign: String::new(),
            obj_type: 0,
            resource_key: String::new(),
            mime_type: "application/octet-stream".into(),
            export_ext: String::new(),
            locked: false,
        },
        "grande.bin",
    );
    grande.size = 24 * 1024;
    manager.enqueue_files(
        id_a,
        vec![grande],
        String::new(),
        String::new(),
        openlist_descargas::models::AuthMode::Guest,
        Some(profile.id),
    );
    manager.enqueue_files(
        id_b,
        vec![
            QueuedFile::drive(
                &openlist_descargas::models::RemoteEntry {
                    name: "mio.txt".into(),
                    path: "root-file".into(),
                    size: 9,
                    is_dir: false,
                    modified: None,
                    created: None,
                    sign: String::new(),
                    obj_type: 0,
                    resource_key: String::new(),
                    mime_type: "text/plain".into(),
                    export_ext: String::new(),
                    locked: false,
                },
                "mio.txt",
            ),
            QueuedFile::drive(
                &openlist_descargas::models::RemoteEntry {
                    name: "guia.txt".into(),
                    path: "f-guia".into(),
                    size: 15,
                    is_dir: false,
                    modified: None,
                    created: None,
                    sign: String::new(),
                    obj_type: 0,
                    resource_key: "rk-guia".into(),
                    mime_type: "text/plain".into(),
                    export_ext: String::new(),
                    locked: false,
                },
                "guia.txt",
            ),
        ],
        String::new(),
        String::new(),
        openlist_descargas::models::AuthMode::Guest,
        Some(profile.id),
    );

    assert!(wait_until_idle(&manager, id_a, Duration::from_secs(20)).await);
    assert!(wait_until_idle(&manager, id_b, Duration::from_secs(20)).await);
    let a = manager.queue(id_a).unwrap();
    let b = manager.queue(id_b).unwrap();
    assert_eq!(
        a.tasks[0].status,
        TaskStatus::Completed,
        "{:?}",
        a.tasks[0].error
    );
    assert!(b.tasks.iter().all(|t| t.status == TaskStatus::Completed));
    assert_eq!(
        std::fs::read(dest_a.join("grande.bin")).unwrap(),
        vec![7u8; 24 * 1024]
    );
    assert!(mock.range_hits() >= 1, "debía reanudar con Range");
    assert_eq!(
        std::fs::read_to_string(dest_b.join("mio.txt")).unwrap(),
        "mi unidad"
    );

    manager.persist_now();
    let restored = DownloadManager::new(paths, true, tokio::runtime::Handle::current());
    let restored_a = restored.queue(id_a).unwrap();
    assert_eq!(restored_a.tasks[0].source, SourceKind::GoogleDrive);
    assert_eq!(restored_a.tasks[0].remote_path, "grande");
}

#[tokio::test]
async fn reintenta_401_y_429_en_descargas_drive() {
    let mut cfg = DriveMockConfig::with_shared_tree();
    cfg.page_size = 1000;
    cfg.fail_download_401_once = true;
    cfg.fail_download_429_once = true;
    let mock = spawn_drive_mock(cfg).await;
    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let paths = StorePaths::from_root(dir.path().join("store"));
    let profile = ConnectionProfile::new_drive("Drive", "cliente", "secreto");
    let expired = TokenSet {
        access_token: "drive-expired".into(),
        refresh_token: "drive-refresh".into(),
        expires_at: 9_999_999_999,
        token_type: "Bearer".into(),
    };
    persist::save_drive_token(&paths, &profile.id.to_string(), &expired).unwrap();
    let manager = DownloadManager::new(paths, false, tokio::runtime::Handle::current());
    manager.set_profiles(vec![profile.clone()]);
    manager.set_drive_endpoints(endpoints(&mock));
    manager.set_active_drive_profile(Some(profile.id));
    let mut queue = DownloadQueue::new("Retry", dest.clone());
    queue.drive_profile_id = Some(profile.id);
    let qid = manager.create_queue(queue);
    manager.enqueue_files(
        qid,
        vec![QueuedFile::drive(
            &openlist_descargas::models::RemoteEntry {
                name: "mio.txt".into(),
                path: "root-file".into(),
                size: 9,
                is_dir: false,
                modified: None,
                created: None,
                sign: String::new(),
                obj_type: 0,
                resource_key: String::new(),
                mime_type: "text/plain".into(),
                export_ext: String::new(),
                locked: false,
            },
            "mio.txt",
        )],
        String::new(),
        String::new(),
        openlist_descargas::models::AuthMode::Guest,
        Some(profile.id),
    );
    assert!(wait_until_idle(&manager, qid, Duration::from_secs(15)).await);
    let snap = manager.queue(qid).unwrap();
    assert_eq!(
        snap.tasks[0].status,
        TaskStatus::Completed,
        "{:?}",
        snap.tasks[0].error
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("mio.txt")).unwrap(),
        "mi unidad"
    );
    assert!(mock.refresh_hits() >= 1, "el 401 debía renovar el token");
}

#[tokio::test]
async fn cliente_renueva_token_expirado_al_listar() {
    let mock = spawn_drive_mock(DriveMockConfig::with_shared_tree()).await;
    let expired = TokenSet {
        access_token: "drive-expired".into(),
        refresh_token: "drive-refresh".into(),
        expires_at: 1,
        token_type: "Bearer".into(),
    };
    let client = client_for(&mock, expired);
    let listing = client.list_my_drive().await.unwrap();
    assert!(listing.entries.iter().any(|e| e.name == "mio.txt"));
    assert!(mock.refresh_hits() >= 1);
}
