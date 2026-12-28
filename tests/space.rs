use openlist_descargas::models::{DownloadQueue, DownloadTask, TaskStatus};
use openlist_descargas::mounts::device_id_for_path;
use openlist_descargas::space::{
    pending_bytes_on_volume, project_space, projection_summary_es, SelectionSize, SpaceLevel,
    VolumeRef,
};
use std::path::PathBuf;
use tempfile::tempdir;

const GB: u64 = 1024 * 1024 * 1024;

fn paused(size: u64) -> DownloadTask {
    let mut task = DownloadTask::new("/f".into(), "f".into(), size, String::new(), String::new());
    task.status = TaskStatus::Paused;
    task
}

#[test]
fn dos_destinos_del_mismo_disco_comparten_st_dev() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("cola-a");
    let b = dir.path().join("cola-b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let dev_a = device_id_for_path(&a).expect("st_dev de a");
    let dev_b = device_id_for_path(&b).expect("st_dev de b");
    assert_eq!(dev_a, dev_b);

    let mut queue_a = DownloadQueue::new("A", a.clone());
    queue_a.tasks = vec![paused(3 * GB)];
    let mut queue_b = DownloadQueue::new("B", b.clone());
    queue_b.tasks = vec![paused(2 * GB)];
    let queues = vec![queue_a, queue_b];
    let volume_of = |queue: &DownloadQueue| VolumeRef {
        device_id: device_id_for_path(&queue.dest_dir),
        mount_point: None,
        dest: queue.dest_dir.clone(),
    };
    let target = volume_of(&queues[0]);
    let (pending, unknown) = pending_bytes_on_volume(&queues, volume_of, &target);
    assert_eq!(pending, 5 * GB);
    assert!(!unknown);
}

#[test]
fn aviso_de_tope_muestra_el_faltante_exacto() {
    let projection = project_space(
        "HDD",
        100 * GB,
        4 * GB,
        3 * GB,
        false,
        SelectionSize {
            known_bytes: 6 * GB,
            unknown_folders: 1,
            unknown_files: 0,
        },
    );
    assert_eq!(projection.level, SpaceLevel::Full);
    assert_eq!(projection.deficit_bytes(), 5 * GB);
    let text = projection_summary_es(&projection);
    assert!(text.contains("Topará la unidad: faltan"));
    assert!(text.contains("+ carpetas"));
    assert!(text.contains("mínimo"));
    let _ = PathBuf::from("/");
}
