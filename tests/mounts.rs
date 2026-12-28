use openlist_descargas::mounts::{detect_mounts, detect_mounts_from, mount_for_path, space_for_path};
use std::io::Write;
use std::path::Path;
use tempfile::NamedTempFile;

#[test]
fn detecta_unidades_linux_reales() {
    let mounts = detect_mounts();
    assert!(!mounts.is_empty(), "debe detectar al menos un montaje");
    let root = mounts
        .iter()
        .find(|m| m.mount_point == Path::new("/"))
        .expect("la raíz debe aparecer");
    assert!(root.total_bytes > 0);
    assert!(!root.fstype.is_empty());
    assert!(!root.device.is_empty());
    let space = space_for_path(Path::new("/tmp")).unwrap();
    assert!(space.0 > 0);
    let owner = mount_for_path(&mounts, Path::new("/tmp"));
    assert!(owner.is_some());
}

#[test]
fn parsea_archivo_proc_mounts_sintetico() {
    let mut file = NamedTempFile::new().unwrap();
    writeln!(
        file,
        "/dev/nvme0n1p2 /home ext4 rw 0 0\n/dev/sdb1 /run/media/ana/USB vfat rw 0 0\nproc /proc proc rw 0 0\noverlay /var/lib/docker/overlay2 overlay rw 0 0"
    )
    .unwrap();
    let mounts = detect_mounts_from(file.path(), false);
    let points: Vec<_> = mounts
        .iter()
        .map(|m| m.mount_point.to_string_lossy().to_string())
        .collect();
    assert!(points.contains(&"/home".to_string()));
    assert!(points.contains(&"/run/media/ana/USB".to_string()));
    assert!(!points.iter().any(|p| p.contains("docker")));
}
