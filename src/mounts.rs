use crate::models::MountInfo;
use serde::Deserialize;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SKIP_FS: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "tmpfs",
    "cgroup",
    "cgroup2",
    "pstore",
    "bpf",
    "debugfs",
    "tracefs",
    "securityfs",
    "hugetlbfs",
    "mqueue",
    "fusectl",
    "configfs",
    "rpc_pipefs",
    "binfmt_misc",
    "autofs",
    "overlay",
    "nsfs",
    "ramfs",
    "efivarfs",
    "selinuxfs",
    "fuse.portal",
    "fuse.gvfsd-fuse",
    "fuse.agent-store",
    "squashfs",
];

#[derive(Debug, Deserialize)]
struct LsblkRoot {
    blockdevices: Vec<LsblkDev>,
}

#[derive(Debug, Deserialize)]
struct LsblkDev {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kname: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    fstype: Option<String>,
    #[serde(default)]
    rm: Option<serde_json::Value>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    tran: Option<String>,
    #[serde(default)]
    partlabel: Option<String>,
    #[serde(default)]
    children: Option<Vec<LsblkDev>>,
}

#[derive(Debug, Clone, Default)]
struct DevMeta {
    label: String,
    fstype: String,
    model: String,
    removable: bool,
    device: String,
}

/// Detecta unidades montadas usando `/proc/mounts`, `lsblk` y `statvfs`.
pub fn detect_mounts() -> Vec<MountInfo> {
    detect_mounts_from(Path::new("/proc/mounts"), true)
}

pub fn detect_mounts_from(mounts_path: &Path, use_lsblk: bool) -> Vec<MountInfo> {
    let mounts = parse_proc_mounts(mounts_path);
    let meta = if use_lsblk {
        lsblk_metadata().unwrap_or_default()
    } else {
        HashMap::new()
    };
    let mut out = Vec::new();
    for (device, mount_point, fstype) in mounts {
        if !is_relevant_mount(&device, &mount_point, &fstype) {
            continue;
        }
        let path = PathBuf::from(&mount_point);
        let space = statvfs_space(&path).unwrap_or((0, 0, 0));
        let st_dev = device_id_for_path(&path);
        let key = device_key(&device);
        let info = meta.get(&key).cloned().unwrap_or_default();
        let label = if !info.label.is_empty() {
            info.label
        } else {
            String::new()
        };
        out.push(MountInfo {
            device: if info.device.is_empty() {
                device
            } else {
                info.device
            },
            mount_point: path,
            label,
            fstype: if info.fstype.is_empty() {
                fstype
            } else {
                info.fstype
            },
            model: info.model,
            removable: info.removable,
            total_bytes: space.0,
            free_bytes: space.1,
            available_bytes: space.2,
            st_dev,
        });
    }
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    out.dedup_by(|a, b| a.mount_point == b.mount_point);
    out
}

pub fn space_for_path(path: &Path) -> Option<(u64, u64, u64)> {
    let mut current = path.to_path_buf();
    loop {
        if current.exists() {
            return statvfs_space(&current);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

/// Devuelve `st_dev` de la ruta o del ancestro existente más cercano.
pub fn device_id_for_path(path: &Path) -> Option<u64> {
    let mut current = path.to_path_buf();
    loop {
        if current.exists() {
            return stat_device(&current);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

pub fn mount_for_path<'a>(mounts: &'a [MountInfo], path: &Path) -> Option<&'a MountInfo> {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    mounts
        .iter()
        .filter(|m| canon.starts_with(&m.mount_point))
        .max_by_key(|m| m.mount_point.as_os_str().len())
}

fn parse_proc_mounts(path: &Path) -> Vec<(String, String, String)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(device) = parts.next() else { continue };
        let Some(mount) = parts.next() else { continue };
        let Some(fstype) = parts.next() else { continue };
        rows.push((
            unescape_mount(device),
            unescape_mount(mount),
            fstype.to_string(),
        ));
    }
    rows
}

fn unescape_mount(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn is_relevant_mount(device: &str, mount_point: &str, fstype: &str) -> bool {
    if SKIP_FS.iter().any(|s| *s == fstype) {
        return false;
    }
    if mount_point.starts_with("/proc")
        || mount_point.starts_with("/sys")
        || mount_point.starts_with("/dev/")
        || mount_point == "/dev"
        || (mount_point.starts_with("/run") && !mount_point.starts_with("/run/media"))
        || mount_point.starts_with("/snap")
        || mount_point.starts_with("/var/lib/docker")
        || mount_point.starts_with("/cursor")
    {
        return false;
    }
    if device.starts_with("/dev/") {
        return true;
    }
    mount_point == "/"
        || mount_point == "/home"
        || mount_point.starts_with("/mnt/")
        || mount_point == "/mnt"
        || mount_point.starts_with("/media/")
        || mount_point == "/media"
        || mount_point.starts_with("/run/media/")
}

fn device_key(device: &str) -> String {
    Path::new(device)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(device)
        .to_string()
}

fn lsblk_metadata() -> Option<HashMap<String, DevMeta>> {
    let output = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,KNAME,LABEL,FSTYPE,MOUNTPOINT,MOUNTPOINTS,SIZE,TYPE,RM,MODEL,TRAN,PARTLABEL,PKNAME",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed: LsblkRoot = serde_json::from_slice(&output.stdout).ok()?;
    let mut map = HashMap::new();
    for dev in parsed.blockdevices {
        walk_lsblk(&dev, None, &mut map);
    }
    Some(map)
}

fn walk_lsblk(dev: &LsblkDev, parent_model: Option<&str>, map: &mut HashMap<String, DevMeta>) {
    let model = dev
        .model
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(parent_model)
        .unwrap_or("")
        .trim()
        .to_string();
    let label = dev
        .label
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(dev.partlabel.as_deref())
        .unwrap_or("")
        .to_string();
    let removable = json_truthy(dev.rm.as_ref())
        || dev
            .tran
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("usb"))
            .unwrap_or(false);
    let name = if !dev.name.is_empty() {
        dev.name.clone()
    } else {
        dev.kname.clone().unwrap_or_default()
    };
    let meta = DevMeta {
        label,
        fstype: dev.fstype.clone().unwrap_or_default(),
        model: model.clone(),
        removable,
        device: if name.is_empty() {
            String::new()
        } else {
            format!("/dev/{name}")
        },
    };
    if !name.is_empty() {
        map.insert(name.clone(), meta.clone());
    }
    if let Some(kname) = &dev.kname {
        map.insert(kname.clone(), meta);
    }
    if let Some(children) = &dev.children {
        for child in children {
            walk_lsblk(child, Some(&model), map);
        }
    }
}

fn json_truthy(value: Option<&serde_json::Value>) -> bool {
    match value {
        Some(serde_json::Value::Bool(v)) => *v,
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0) != 0,
        Some(serde_json::Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn stat_device(path: &Path) -> Option<u64> {
    let cpath = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    unsafe {
        let mut buf: libc::stat = std::mem::zeroed();
        if libc::stat(cpath.as_ptr(), &mut buf) != 0 {
            return None;
        }
        Some(buf.st_dev as u64)
    }
}

fn statvfs_space(path: &Path) -> Option<(u64, u64, u64)> {
    let cpath = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    unsafe {
        let mut buf: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(cpath.as_ptr(), &mut buf) != 0 {
            return None;
        }
        let frsize = if buf.f_frsize > 0 {
            buf.f_frsize as u64
        } else {
            buf.f_bsize as u64
        };
        let total = buf.f_blocks as u64 * frsize;
        let free = buf.f_bfree as u64 * frsize;
        let avail = buf.f_bavail as u64 * frsize;
        Some((total, free, avail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn parsea_proc_mounts_y_filtra_pseudo() {
        let mut file = NamedTempFile::new().unwrap();
        writeln!(
            file,
            "/dev/vdc / ext4 rw,relatime 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n/dev/sdb1 /media/usb ext4 rw 0 0\ntmpfs /run tmpfs rw 0 0\n/dev/sdc1 /mnt/hdd\\040datos xfs rw 0 0"
        )
        .unwrap();
        let mounts = detect_mounts_from(file.path(), false);
        let points: Vec<_> = mounts
            .iter()
            .map(|m| m.mount_point.to_string_lossy().to_string())
            .collect();
        assert!(points.iter().any(|p| p == "/"));
        assert!(points.iter().any(|p| p == "/media/usb"));
        assert!(points.iter().any(|p| p == "/mnt/hdd datos"));
        assert!(!points.iter().any(|p| p == "/proc"));
        assert!(!points.iter().any(|p| p == "/run"));
    }

    #[test]
    fn detecta_montajes_reales_con_espacio() {
        let mounts = detect_mounts();
        assert!(
            mounts.iter().any(|m| m.mount_point == Path::new("/")),
            "debe incluir la raíz: {mounts:?}"
        );
        let root = mounts
            .iter()
            .find(|m| m.mount_point == Path::new("/"))
            .unwrap();
        assert!(root.total_bytes > 0, "statvfs debe reportar tamaño");
        assert!(root.available_bytes <= root.total_bytes);
    }

    #[test]
    fn espacio_de_ruta_existente() {
        let space = space_for_path(Path::new("/tmp")).unwrap();
        assert!(space.0 > 0);
    }
}
