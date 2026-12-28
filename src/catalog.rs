//! Catálogo persistente de discos, identificado por el número de serie.
//! El árbol completo se guarda comprimido para poder navegar un HDD desconectado.

use crate::disk::{self, normalize_serial};
use crate::mounts::space_for_path;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const POLL_EVERY: Duration = Duration::from_secs(12);
const SEARCH_LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TreeNode {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogDrive {
    pub serial: String,
    pub model: String,
    pub last_label: String,
    pub last_mount_name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub indexed_at: u64,
    pub last_seen: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CatalogIndex {
    drives: Vec<CatalogDrive>,
}

#[derive(Default)]
struct Inner {
    index: CatalogIndex,
    online: HashMap<String, String>,
    queue: VecDeque<String>,
    indexing: Option<String>,
    trees: HashMap<String, TreeNode>,
    stop: bool,
}

pub struct DriveCatalog {
    dir: PathBuf,
    nas_root: PathBuf,
    inner: Mutex<Inner>,
    wake: Condvar,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogListEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
}

impl DriveCatalog {
    pub fn open(config_dir: &Path, nas_root: PathBuf) -> Arc<Self> {
        let dir = config_dir.join("drive-catalog");
        let _ = fs::create_dir_all(&dir);
        let mut index = read_index(&dir).unwrap_or_default();
        if purge_phantom_drives(&dir, &mut index) {
            let _ = write_index(&dir, &index);
        }
        Arc::new(Self {
            dir,
            nas_root,
            inner: Mutex::new(Inner {
                index,
                ..Inner::default()
            }),
            wake: Condvar::new(),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let poller = Arc::clone(self);
        thread::Builder::new()
            .name("drive-catalog-poll".into())
            .spawn(move || loop {
                poller.poll_once();
                let guard = poller.inner.lock().unwrap();
                if guard.stop {
                    break;
                }
                let (guard, _) = poller
                    .wake
                    .wait_timeout(guard, POLL_EVERY)
                    .unwrap_or_else(|err| err.into_inner());
                if guard.stop {
                    break;
                }
            })
            .ok();
        let worker = Arc::clone(self);
        thread::Builder::new()
            .name("drive-catalog-index".into())
            .spawn(move || worker.worker_loop())
            .ok();
    }

    pub fn poll_once(&self) {
        let mounts = current_mounts(&self.nas_root);
        let mut newly_online = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            let mut online = HashMap::new();
            for mount in &mounts {
                let sleeping = disk::drive_is_sleeping(&self.nas_root, &mount.name);
                let identity = if sleeping {
                    let serial = inner
                        .online
                        .iter()
                        .find(|(_, name)| name.as_str() == mount.name)
                        .map(|(serial, _)| serial.clone())
                        .unwrap_or_default();
                    disk::DriveIdentity {
                        serial,
                        model: String::new(),
                    }
                } else {
                    disk::drive_identity(&self.nas_root, &mount.name)
                };
                let serial = if !disk::is_real_catalog_serial(&identity.serial) {
                    continue;
                } else {
                    identity.serial
                };
                let was_online = inner.online.contains_key(&serial);
                online.insert(serial.clone(), mount.name.clone());
                let now = unix_now();
                if let Some(existing) = inner
                    .index
                    .drives
                    .iter_mut()
                    .find(|drive| drive.serial == serial)
                {
                    existing.model = if identity.model.is_empty() {
                        existing.model.clone()
                    } else {
                        identity.model
                    };
                    existing.last_label = mount.label.clone();
                    existing.last_mount_name = mount.name.clone();
                    if mount.total_bytes > 0 || !disk::drive_is_sleeping(&self.nas_root, &mount.name) {
                        existing.total_bytes = mount.total_bytes;
                        existing.free_bytes = mount.free_bytes;
                    }
                    existing.last_seen = now;
                } else {
                    inner.index.drives.push(CatalogDrive {
                        serial: serial.clone(),
                        model: identity.model,
                        last_label: mount.label.clone(),
                        last_mount_name: mount.name.clone(),
                        total_bytes: mount.total_bytes,
                        free_bytes: mount.free_bytes,
                        file_count: 0,
                        dir_count: 0,
                        indexed_at: 0,
                        last_seen: now,
                    });
                }
                if !was_online {
                    newly_online.push(serial);
                }
            }
            inner.online = online;
            let _ = write_index(&self.dir, &inner.index);
        }
        for serial in newly_online {
            let _ = self.queue_reindex(&serial);
        }
    }

    pub fn drives_json(&self) -> Vec<serde_json::Value> {
        self.refresh_online_flags();
        let inner = self.inner.lock().unwrap();
        inner
            .index
            .drives
            .iter()
            .filter(|drive| disk::is_real_catalog_serial(&drive.serial))
            .map(|drive| {
                let online = inner.online.contains_key(&drive.serial);
                let indexing = inner.indexing.as_deref() == Some(drive.serial.as_str())
                    || inner.queue.iter().any(|item| item == &drive.serial);
                serde_json::json!({
                    "serial": drive.serial,
                    "model": drive.model,
                    "last_label": drive.last_label,
                    "last_mount_name": drive.last_mount_name,
                    "online": online,
                    "total_bytes": drive.total_bytes,
                    "free_bytes": drive.free_bytes,
                    "file_count": drive.file_count,
                    "dir_count": drive.dir_count,
                    "indexed_at": drive.indexed_at,
                    "indexing": indexing,
                    "last_seen": drive.last_seen,
                })
            })
            .collect()
    }

    pub fn status_for_mount(&self, mount_name: &str) -> Option<(String, String, bool, u64)> {
        let inner = self.inner.lock().unwrap();
        let serial = inner
            .online
            .iter()
            .find(|(_, name)| name.as_str() == mount_name)
            .map(|(serial, _)| serial.clone())?;
        let drive = inner.index.drives.iter().find(|drive| drive.serial == serial)?;
        let indexing = inner.indexing.as_deref() == Some(serial.as_str())
            || inner.queue.iter().any(|item| item == &serial);
        Some((serial, drive.model.clone(), indexing, drive.indexed_at))
    }

    pub fn queue_reindex(&self, serial: &str) -> Result<(), String> {
        let serial = normalize_serial(serial);
        let mut inner = self.inner.lock().unwrap();
        let mount = inner
            .online
            .get(&serial)
            .cloned()
            .ok_or_else(|| "Ese disco no está conectado".to_string())?;
        if mount.is_empty() {
            return Err("Ese disco no está conectado".into());
        }
        if disk::drive_is_sleeping(&self.nas_root, &mount) {
            return Err("El disco está dormido. Despiértalo para actualizar el catálogo.".into());
        }
        if inner.indexing.as_deref() != Some(serial.as_str())
            && !inner.queue.iter().any(|item| item == &serial)
        {
            inner.queue.push_back(serial);
            self.wake.notify_all();
        }
        Ok(())
    }

    pub fn forget(&self, serial: &str) -> Result<(), String> {
        let serial = normalize_serial(serial);
        let mut inner = self.inner.lock().unwrap();
        if inner.online.contains_key(&serial) {
            return Err("Desconecta el disco antes de olvidarlo del catálogo".into());
        }
        let before = inner.index.drives.len();
        inner.index.drives.retain(|drive| drive.serial != serial);
        if inner.index.drives.len() == before {
            return Err("Ese disco no está en el catálogo".into());
        }
        inner.trees.remove(&serial);
        let _ = fs::remove_file(self.tree_path(&serial));
        write_index(&self.dir, &inner.index).map_err(|err| err.to_string())
    }

    pub fn list(&self, serial: &str, path: &str) -> Result<(CatalogDrive, Vec<CatalogListEntry>), String> {
        let serial = normalize_serial(serial);
        let tree = self.load_tree(&serial)?;
        let node = find_node(&tree, path).ok_or_else(|| "No está esa carpeta en el catálogo".to_string())?;
        if !node.is_dir {
            return Err("Esa ruta no es una carpeta".into());
        }
        let drive = self.drive(&serial)?;
        let prefix = path.trim_matches('/');
        let mut entries = node
            .children
            .iter()
            .map(|child| CatalogListEntry {
                name: child.name.clone(),
                path: if prefix.is_empty() {
                    child.name.clone()
                } else {
                    format!("{prefix}/{}", child.name)
                },
                is_dir: child.is_dir,
                size: if child.is_dir { 0 } else { child.size },
                modified: child.modified,
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok((drive, entries))
    }

    pub fn search(&self, serial: &str, query: &str) -> Result<Vec<CatalogListEntry>, String> {
        let serial = normalize_serial(serial);
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let tree = self.load_tree(&serial)?;
        let mut hits = Vec::new();
        search_node(&tree, "", &needle, &mut hits);
        Ok(hits)
    }

    pub fn drive(&self, serial: &str) -> Result<CatalogDrive, String> {
        let serial = normalize_serial(serial);
        let inner = self.inner.lock().unwrap();
        inner
            .index
            .drives
            .iter()
            .find(|drive| drive.serial == serial)
            .cloned()
            .ok_or_else(|| "Ese disco no está en el catálogo".to_string())
    }

    fn refresh_online_flags(&self) {
        let mounts: HashSet<String> = current_mounts(&self.nas_root)
            .into_iter()
            .map(|mount| mount.name)
            .collect();
        let mut inner = self.inner.lock().unwrap();
        inner.online.retain(|_, name| mounts.contains(name));
    }

    fn worker_loop(&self) {
        loop {
            let serial = {
                let mut inner = self.inner.lock().unwrap();
                loop {
                    if inner.stop {
                        return;
                    }
                    if let Some(serial) = inner.queue.pop_front() {
                        inner.indexing = Some(serial.clone());
                        break serial;
                    }
                    inner = self.wake.wait(inner).unwrap();
                }
            };
            self.index_serial(&serial);
            let mut inner = self.inner.lock().unwrap();
            if inner.indexing.as_deref() == Some(serial.as_str()) {
                inner.indexing = None;
            }
        }
    }

    fn index_serial(&self, serial: &str) {
        let mount_name = {
            let inner = self.inner.lock().unwrap();
            inner.online.get(serial).cloned()
        };
        let Some(mount_name) = mount_name else {
            return;
        };
        if disk::drive_is_sleeping(&self.nas_root, &mount_name) {
            return;
        }
        let root = self.nas_root.join(&mount_name);
        let tree = walk_tree(&root, &mount_name);
        let (files, dirs) = count_tree(&tree);
        if write_tree(&self.tree_path(serial), &tree).is_err() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        if let Some(drive) = inner.index.drives.iter_mut().find(|drive| drive.serial == serial) {
            drive.file_count = files;
            drive.dir_count = dirs;
            drive.indexed_at = unix_now();
        }
        inner.trees.insert(serial.to_string(), tree);
        let _ = write_index(&self.dir, &inner.index);
    }

    fn load_tree(&self, serial: &str) -> Result<TreeNode, String> {
        {
            let inner = self.inner.lock().unwrap();
            if let Some(tree) = inner.trees.get(serial) {
                return Ok(tree.clone());
            }
        }
        let tree = read_tree(&self.tree_path(serial))
            .map_err(|_| "Todavía no hay un catálogo guardado de ese disco".to_string())?;
        self.inner
            .lock()
            .unwrap()
            .trees
            .insert(serial.to_string(), tree.clone());
        Ok(tree)
    }

    fn tree_path(&self, serial: &str) -> PathBuf {
        self.dir.join(tree_file_name(serial))
    }
}

struct MountInfoLite {
    name: String,
    label: String,
    total_bytes: u64,
    free_bytes: u64,
}

fn current_mounts(nas_root: &Path) -> Vec<MountInfoLite> {
    let mut mounts = Vec::new();
    let Ok(entries) = fs::read_dir(nas_root) else {
        return mounts;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !disk::is_connected_drive_mount(nas_root, &path) {
            continue;
        }
        let (total, free, avail) = if disk::drive_is_sleeping(nas_root, &name) {
            disk::remembered_drive_space(&name).unwrap_or((0, 0, 0))
        } else {
            let space = space_for_path(&path).unwrap_or((0, 0, 0));
            disk::remember_drive_space(&name, space.0, space.1, space.2);
            space
        };
        mounts.push(MountInfoLite {
            label: name.clone(),
            name,
            total_bytes: total,
            free_bytes: avail.max(free),
        });
    }
    mounts
}

fn walk_tree(path: &Path, name: &str) -> TreeNode {
    let meta = fs::symlink_metadata(path).ok();
    let modified = meta
        .as_ref()
        .and_then(|item| item.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_secs())
        .unwrap_or(0);
    let is_dir = meta.as_ref().map(|item| item.is_dir()).unwrap_or(false);
    let mut node = TreeNode {
        name: name.to_string(),
        is_dir,
        size: meta.as_ref().map(|item| item.len()).unwrap_or(0),
        modified,
        children: Vec::new(),
    };
    if !is_dir {
        return node;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return node;
    };
    for entry in entries.flatten() {
        let child_path = entry.path();
        let Ok(child_meta) = fs::symlink_metadata(&child_path) else {
            continue;
        };
        if child_meta.file_type().is_symlink() {
            continue;
        }
        let child_name = entry.file_name().to_string_lossy().to_string();
        node.children.push(walk_tree(&child_path, &child_name));
    }
    node.size = node.children.iter().map(|child| child.size).sum();
    node
}

fn count_tree(node: &TreeNode) -> (u64, u64) {
    if !node.is_dir {
        return (1, 0);
    }
    let mut files = 0;
    let mut dirs = 1;
    for child in &node.children {
        let (child_files, child_dirs) = count_tree(child);
        files += child_files;
        dirs += child_dirs;
    }
    (files, dirs)
}

fn find_node<'a>(node: &'a TreeNode, path: &str) -> Option<&'a TreeNode> {
    let mut current = node;
    for part in path.split('/').filter(|part| !part.is_empty()) {
        current = current.children.iter().find(|child| child.name == part)?;
    }
    Some(current)
}

fn search_node(node: &TreeNode, prefix: &str, needle: &str, hits: &mut Vec<CatalogListEntry>) {
    if hits.len() >= SEARCH_LIMIT {
        return;
    }
    for child in &node.children {
        let path = if prefix.is_empty() {
            child.name.clone()
        } else {
            format!("{prefix}/{}", child.name)
        };
        if child.name.to_lowercase().contains(needle) {
            hits.push(CatalogListEntry {
                name: child.name.clone(),
                path: path.clone(),
                is_dir: child.is_dir,
                size: if child.is_dir { 0 } else { child.size },
                modified: child.modified,
            });
            if hits.len() >= SEARCH_LIMIT {
                return;
            }
        }
        if child.is_dir {
            search_node(child, &path, needle, hits);
        }
    }
}

fn tree_file_name(serial: &str) -> String {
    let cleaned: String = serial
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned == serial && !cleaned.is_empty() {
        format!("{cleaned}.tree.json.gz")
    } else {
        let digest = Sha256::digest(serial.as_bytes());
        format!("{cleaned}-{:x}.tree.json.gz", &digest[..4].iter().fold(0u32, |acc, b| (acc << 8) | u32::from(*b)))
    }
}

fn phantom_catalog_drive(drive: &CatalogDrive) -> bool {
    drive.serial.starts_with("inode-")
        || (!disk::is_real_catalog_serial(&drive.serial) && drive.file_count == 0)
}

fn purge_phantom_drives(dir: &Path, index: &mut CatalogIndex) -> bool {
    let before = index.drives.len();
    let removed: Vec<String> = index
        .drives
        .iter()
        .filter(|drive| phantom_catalog_drive(drive))
        .map(|drive| drive.serial.clone())
        .collect();
    if removed.is_empty() {
        return false;
    }
    index.drives.retain(|drive| !phantom_catalog_drive(drive));
    for serial in removed {
        let _ = fs::remove_file(dir.join(tree_file_name(&serial)));
    }
    index.drives.len() != before
}

fn read_index(dir: &Path) -> Option<CatalogIndex> {
    let text = fs::read_to_string(dir.join("catalog-index.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_index(dir: &Path, index: &CatalogIndex) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join("catalog-index.json.tmp");
    let text = serde_json::to_vec_pretty(index).unwrap_or_else(|_| b"{\"drives\":[]}".to_vec());
    fs::write(&tmp, text)?;
    fs::rename(tmp, dir.join("catalog-index.json"))
}

fn write_tree(path: &Path, tree: &TreeNode) -> std::io::Result<()> {
    let tmp = path.with_extension("gz.tmp");
    let file = File::create(&tmp)?;
    let mut encoder = GzEncoder::new(file, Compression::default());
    let payload = serde_json::to_vec(tree).unwrap_or_else(|_| b"{}".to_vec());
    encoder.write_all(&payload)?;
    encoder.finish()?;
    fs::rename(tmp, path)
}

fn read_tree(path: &Path) -> std::io::Result<TreeNode> {
    let file = File::open(path)?;
    let mut decoder = GzDecoder::new(file);
    let mut payload = Vec::new();
    decoder.read_to_end(&mut payload)?;
    serde_json::from_slice(&payload).map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn no_cataloga_carpetas_sueltas_ni_seriales_inode() {
        let dir = tempdir().unwrap();
        let nas = dir.path().join("hdds");
        fs::create_dir_all(nas.join("HGST_1TB")).unwrap();
        fs::create_dir_all(nas.join("disco1").join("Peliculas")).unwrap();
        fs::write(nas.join("disco1").join("Peliculas").join("nota.txt"), b"hola").unwrap();
        let catalog = DriveCatalog::open(&dir.path().join("config"), nas.clone());
        catalog.poll_once();
        assert!(
            catalog.drives_json().is_empty(),
            "una carpeta sin montaje real no debe entrar al catálogo: {:?}",
            catalog.drives_json()
        );
        assert!(!disk::is_listable_nas_drive(&nas, &nas.join("HGST_1TB")));
        assert!(disk::is_listable_nas_drive(&nas, &nas.join("disco1")));
    }

    #[test]
    fn purga_seriales_inode_al_cargar_el_catalogo() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("config");
        let catalog_dir = config.join("drive-catalog");
        fs::create_dir_all(&catalog_dir).unwrap();
        let index = CatalogIndex {
            drives: vec![
                CatalogDrive {
                    serial: "inode-45826-251989".into(),
                    model: String::new(),
                    last_label: "HGST_1TB".into(),
                    last_mount_name: "HGST_1TB".into(),
                    total_bytes: 14 * 1024 * 1024 * 1024,
                    free_bytes: 12 * 1024 * 1024 * 1024,
                    file_count: 0,
                    dir_count: 0,
                    indexed_at: 1,
                    last_seen: 1,
                },
                CatalogDrive {
                    serial: "JR1000REAL".into(),
                    model: "HGST".into(),
                    last_label: "HGST_1TB".into(),
                    last_mount_name: "HGST_1TB".into(),
                    total_bytes: 1000,
                    free_bytes: 400,
                    file_count: 3,
                    dir_count: 1,
                    indexed_at: 2,
                    last_seen: 2,
                },
            ],
        };
        write_index(&catalog_dir, &index).unwrap();
        write_tree(
            &catalog_dir.join(tree_file_name("inode-45826-251989")),
            &TreeNode {
                name: "HGST_1TB".into(),
                is_dir: true,
                ..TreeNode::default()
            },
        )
        .unwrap();
        let nas = dir.path().join("hdds");
        fs::create_dir_all(&nas).unwrap();
        let catalog = DriveCatalog::open(&config, nas);
        let drives = catalog.drives_json();
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0]["serial"], "JR1000REAL");
        let saved = read_index(&catalog_dir).unwrap();
        assert_eq!(saved.drives.len(), 1);
        assert_eq!(saved.drives[0].serial, "JR1000REAL");
        assert!(!catalog_dir.join(tree_file_name("inode-45826-251989")).exists());
    }

    #[test]
    fn el_catalogo_sembrado_conserva_el_arbol_offline() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("config");
        let catalog_dir = config.join("drive-catalog");
        fs::create_dir_all(&catalog_dir).unwrap();
        let serial = "JR1000REAL";
        write_index(
            &catalog_dir,
            &CatalogIndex {
                drives: vec![CatalogDrive {
                    serial: serial.into(),
                    model: "HGST".into(),
                    last_label: "HGST_1TB".into(),
                    last_mount_name: "HGST_1TB".into(),
                    total_bytes: 1000,
                    free_bytes: 400,
                    file_count: 1,
                    dir_count: 2,
                    indexed_at: 9,
                    last_seen: 9,
                }],
            },
        )
        .unwrap();
        write_tree(
            &catalog_dir.join(tree_file_name(serial)),
            &TreeNode {
                name: "HGST_1TB".into(),
                is_dir: true,
                children: vec![TreeNode {
                    name: "Peliculas".into(),
                    is_dir: true,
                    children: vec![TreeNode {
                        name: "nota.txt".into(),
                        is_dir: false,
                        size: 4,
                        ..TreeNode::default()
                    }],
                    ..TreeNode::default()
                }],
                ..TreeNode::default()
            },
        )
        .unwrap();
        let nas = dir.path().join("hdds");
        fs::create_dir_all(nas.join("HGST_1TB")).unwrap();
        let catalog = DriveCatalog::open(&config, nas);
        catalog.poll_once();
        let drives = catalog.drives_json();
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0]["online"], false);
        let (_, entries) = catalog.list(serial, "Peliculas").unwrap();
        assert!(entries.iter().any(|entry| entry.name == "nota.txt"));
        let hits = catalog.search(serial, "nota").unwrap();
        assert!(hits.iter().any(|entry| entry.name == "nota.txt"));
    }
}
