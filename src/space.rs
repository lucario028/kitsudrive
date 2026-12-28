//! Proyección de espacio en disco para colas que escriben en la misma unidad.

use crate::format::format_bytes;
use crate::models::{DownloadQueue, DownloadTask, RemoteEntry, TaskStatus};
use std::collections::HashSet;
use std::path::PathBuf;

/// Por debajo de este libre proyectado se avisa poco espacio.
pub const TIGHT_FREE_BYTES: u64 = 10 * 1024 * 1024 * 1024;
/// Por debajo de esta fracción del total también se avisa poco espacio.
pub const TIGHT_FREE_RATIO: f64 = 0.10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceLevel {
    Ok,
    Tight,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeRef {
    pub device_id: Option<u64>,
    pub mount_point: Option<PathBuf>,
    pub dest: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionSize {
    pub known_bytes: u64,
    pub unknown_folders: usize,
    pub unknown_files: usize,
}

impl SelectionSize {
    pub fn incomplete(self) -> bool {
        self.unknown_folders > 0 || self.unknown_files > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceProjection {
    pub drive_label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub pending_bytes: u64,
    pub pending_unknown: bool,
    pub selection: SelectionSize,
    /// `libre - pendiente - selección conocida`. Puede ser negativo.
    pub projected_free: i128,
    pub level: SpaceLevel,
}

impl SpaceProjection {
    pub fn deficit_bytes(&self) -> u64 {
        if self.projected_free < 0 {
            (-self.projected_free) as u64
        } else {
            0
        }
    }

    pub fn remaining_bytes(&self) -> u64 {
        self.projected_free.max(0) as u64
    }
}

/// Bytes que todavía faltan por escribir. `None` si la tarea ya no ocupa disco futuro.
pub fn remaining_task_bytes(task: &DownloadTask) -> Option<u64> {
    if !matches!(
        task.status,
        TaskStatus::Pending | TaskStatus::Resolving | TaskStatus::Downloading | TaskStatus::Paused
    ) {
        return None;
    }
    Some(task.size.saturating_sub(task.downloaded))
}

pub fn volumes_match(a: &VolumeRef, b: &VolumeRef) -> bool {
    match (a.device_id, b.device_id) {
        (Some(left), Some(right)) => left == right,
        _ => match (&a.mount_point, &b.mount_point) {
            (Some(left), Some(right)) => left == right,
            _ => a.dest == b.dest,
        },
    }
}

pub fn selection_size(entries: &[RemoteEntry], selected: &HashSet<String>) -> SelectionSize {
    let mut out = SelectionSize::default();
    for entry in entries {
        if !selected.contains(&entry.path) {
            continue;
        }
        if entry.is_dir {
            if entry.size == 0 {
                out.unknown_folders += 1;
            } else {
                out.known_bytes = out.known_bytes.saturating_add(entry.size);
            }
        } else if entry.size == 0 {
            out.unknown_files += 1;
        } else {
            out.known_bytes = out.known_bytes.saturating_add(entry.size);
        }
    }
    out
}

pub fn pending_bytes_on_volume(
    queues: &[DownloadQueue],
    volume_of: impl Fn(&DownloadQueue) -> VolumeRef,
    target: &VolumeRef,
) -> (u64, bool) {
    let mut pending = 0_u64;
    let mut unknown = false;
    for queue in queues {
        if !volumes_match(&volume_of(queue), target) {
            continue;
        }
        for task in &queue.tasks {
            let Some(remaining) = remaining_task_bytes(task) else {
                continue;
            };
            if task.size == 0 {
                unknown = true;
            }
            pending = pending.saturating_add(remaining);
        }
    }
    (pending, unknown)
}

pub fn classify_projection(total_bytes: u64, projected_free: i128) -> SpaceLevel {
    if projected_free <= 0 {
        return SpaceLevel::Full;
    }
    let remaining = projected_free as u64;
    let tight_by_bytes = remaining < TIGHT_FREE_BYTES;
    let tight_by_ratio =
        total_bytes > 0 && (remaining as f64) < (total_bytes as f64) * TIGHT_FREE_RATIO;
    if tight_by_bytes || tight_by_ratio {
        SpaceLevel::Tight
    } else {
        SpaceLevel::Ok
    }
}

pub fn project_space(
    drive_label: impl Into<String>,
    total_bytes: u64,
    free_bytes: u64,
    pending_bytes: u64,
    pending_unknown: bool,
    selection: SelectionSize,
) -> SpaceProjection {
    let projected_free = free_bytes as i128 - pending_bytes as i128 - selection.known_bytes as i128;
    SpaceProjection {
        drive_label: drive_label.into(),
        total_bytes,
        free_bytes,
        pending_bytes,
        pending_unknown,
        selection,
        projected_free,
        level: classify_projection(total_bytes, projected_free),
    }
}

pub fn selection_label_es(selection: SelectionSize) -> String {
    let mut label = if selection.incomplete() {
        format!("mínimo {}", format_bytes(selection.known_bytes))
    } else {
        format_bytes(selection.known_bytes)
    };
    if selection.unknown_folders > 0 {
        label.push_str(" + carpetas");
    }
    if selection.unknown_files > 0 {
        label.push_str(" + archivos sin tamaño");
    }
    label
}

pub fn projection_summary_es(projection: &SpaceProjection) -> String {
    let drive = if projection.drive_label.is_empty() {
        "unidad"
    } else {
        projection.drive_label.as_str()
    };
    let pending = if projection.pending_unknown {
        format!("mínimo {}", format_bytes(projection.pending_bytes))
    } else {
        format_bytes(projection.pending_bytes)
    };
    let base = format!(
        "{drive} · Libre {} · En cola {pending} · Selección {}",
        format_bytes(projection.free_bytes),
        selection_label_es(projection.selection)
    );
    match projection.level {
        SpaceLevel::Full => format!(
            "{base} · Topará la unidad: faltan {}",
            format_bytes(projection.deficit_bytes())
        ),
        SpaceLevel::Tight => format!(
            "{base} · Poco espacio: quedarán {}",
            format_bytes(projection.remaining_bytes())
        ),
        SpaceLevel::Ok => format!(
            "{base} → Quedarán {}",
            format_bytes(projection.remaining_bytes())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DownloadTask;
    use std::path::Path;

    const GB: u64 = 1024 * 1024 * 1024;

    fn task(size: u64, downloaded: u64, status: TaskStatus) -> DownloadTask {
        let mut task =
            DownloadTask::new("/a".into(), "a".into(), size, String::new(), String::new());
        task.downloaded = downloaded;
        task.status = status;
        task
    }

    fn queue(dest: &str, tasks: Vec<DownloadTask>) -> DownloadQueue {
        let mut queue = DownloadQueue::new(dest, PathBuf::from(dest));
        queue.tasks = tasks;
        queue
    }

    fn volume(dest: &str, device: u64, mount: &str) -> VolumeRef {
        VolumeRef {
            device_id: Some(device),
            mount_point: Some(PathBuf::from(mount)),
            dest: PathBuf::from(dest),
        }
    }

    #[test]
    fn restante_sin_underflow_y_solo_incompletas() {
        assert_eq!(
            remaining_task_bytes(&task(10, 40, TaskStatus::Downloading)),
            Some(0)
        );
        assert_eq!(
            remaining_task_bytes(&task(100, 40, TaskStatus::Paused)),
            Some(60)
        );
        assert_eq!(
            remaining_task_bytes(&task(100, 100, TaskStatus::Completed)),
            None
        );
        assert_eq!(
            remaining_task_bytes(&task(100, 10, TaskStatus::Failed)),
            None
        );
    }

    #[test]
    fn pendiente_suma_colas_del_mismo_st_dev() {
        let queues = vec![
            queue(
                "/mnt/hdd/a",
                vec![task(40 * GB, 10 * GB, TaskStatus::Downloading)],
            ),
            queue("/mnt/hdd/b", vec![task(20 * GB, 0, TaskStatus::Pending)]),
            queue("/mnt/usb", vec![task(80 * GB, 0, TaskStatus::Paused)]),
        ];
        let volume_of = |queue: &DownloadQueue| {
            if queue.dest_dir.starts_with("/mnt/hdd") {
                volume(queue.dest_dir.to_str().unwrap(), 10, "/mnt/hdd")
            } else {
                volume(queue.dest_dir.to_str().unwrap(), 11, "/mnt/usb")
            }
        };
        let target = volume("/mnt/hdd/a", 10, "/mnt/hdd");
        let (pending, unknown) = pending_bytes_on_volume(&queues, volume_of, &target);
        assert_eq!(pending, 50 * GB);
        assert!(!unknown);
        let usb = volume("/mnt/usb", 11, "/mnt/usb");
        assert_eq!(pending_bytes_on_volume(&queues, volume_of, &usb).0, 80 * GB);
    }

    #[test]
    fn proyeccion_sana_justa_y_tope_exacto() {
        let healthy = project_space(
            "HGST 500GB",
            500 * GB,
            120 * GB,
            35 * GB,
            false,
            SelectionSize {
                known_bytes: 12 * GB,
                ..SelectionSize::default()
            },
        );
        assert_eq!(healthy.projected_free, (73 * GB) as i128);
        assert_eq!(healthy.level, SpaceLevel::Ok);
        assert!(projection_summary_es(&healthy).contains("Quedarán"));

        let tight = project_space(
            "USB",
            50 * GB,
            12 * GB,
            1 * GB,
            false,
            SelectionSize {
                known_bytes: 2 * GB,
                ..SelectionSize::default()
            },
        );
        assert_eq!(tight.remaining_bytes(), 9 * GB);
        assert_eq!(tight.level, SpaceLevel::Tight);
        assert!(projection_summary_es(&tight).contains("Poco espacio: quedarán"));

        let full = project_space(
            "HDD",
            200 * GB,
            10 * GB,
            8 * GB,
            false,
            SelectionSize {
                known_bytes: 5 * GB,
                ..SelectionSize::default()
            },
        );
        assert_eq!(full.projected_free, -((3 * GB) as i128));
        assert_eq!(full.deficit_bytes(), 3 * GB);
        assert_eq!(full.level, SpaceLevel::Full);
        let text = projection_summary_es(&full);
        assert!(text.contains("Topará la unidad: faltan"));
        assert!(text.contains(&format_bytes(3 * GB)));
    }

    #[test]
    fn carpetas_sin_tamano_marcan_minimo() {
        let entries = vec![
            RemoteEntry {
                name: "video.mp4".into(),
                path: "/video.mp4".into(),
                size: 4 * GB,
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
            RemoteEntry {
                name: "Anime".into(),
                path: "/Anime".into(),
                size: 0,
                is_dir: true,
                modified: None,
                created: None,
                sign: String::new(),
                obj_type: 0,
                resource_key: String::new(),
                mime_type: String::new(),
                export_ext: String::new(),
                locked: false,
            },
            RemoteEntry {
                name: "sin-dato.bin".into(),
                path: "/sin-dato.bin".into(),
                size: 0,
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
        ];
        let selected =
            HashSet::from(["/video.mp4".into(), "/Anime".into(), "/sin-dato.bin".into()]);
        let selection = selection_size(&entries, &selected);
        assert_eq!(selection.known_bytes, 4 * GB);
        assert_eq!(selection.unknown_folders, 1);
        assert_eq!(selection.unknown_files, 1);
        let label = selection_label_es(selection);
        assert!(label.contains("mínimo"));
        assert!(label.contains("+ carpetas"));
        assert!(label.contains("archivos sin tamaño"));
    }

    #[test]
    fn mismo_punto_de_montaje_si_falta_st_dev() {
        let left = VolumeRef {
            device_id: None,
            mount_point: Some(PathBuf::from("/mnt/hdd")),
            dest: PathBuf::from("/mnt/hdd/a"),
        };
        let right = VolumeRef {
            device_id: None,
            mount_point: Some(PathBuf::from("/mnt/hdd")),
            dest: PathBuf::from("/mnt/hdd/b"),
        };
        assert!(volumes_match(&left, &right));
        assert!(!volumes_match(
            &left,
            &VolumeRef {
                device_id: None,
                mount_point: Some(PathBuf::from("/mnt/usb")),
                dest: PathBuf::from("/mnt/usb"),
            }
        ));
        let _ = Path::new("/mnt/hdd");
    }
}
