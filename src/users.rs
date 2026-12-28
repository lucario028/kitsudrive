//! Perfiles de usuario e historial persistente de carpetas y reproducción.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const FOLDER_LIMIT: usize = 50;
const PLAYBACK_LIMIT: usize = 80;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LastLocation {
    #[serde(default)]
    pub drive_id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub last_file: String,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderVisit {
    pub drive_id: String,
    pub drive_label: String,
    pub path: String,
    pub folder_name: String,
    pub last_visited_at: u64,
    pub visit_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackMark {
    pub drive_id: String,
    pub path: String,
    pub file_name: String,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub client_ids: Vec<String>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub last_location: LastLocation,
    #[serde(default)]
    pub folders: Vec<FolderVisit>,
    #[serde(default)]
    pub playback: HashMap<String, PlaybackMark>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct UserFile {
    #[serde(default)]
    users: Vec<UserProfile>,
}

pub struct UserStore {
    path: PathBuf,
    inner: Mutex<UserFile>,
}

impl UserStore {
    pub fn open(config_dir: &Path) -> Self {
        let path = config_dir.join("users.json");
        let file = read_users(&path).unwrap_or_default();
        Self {
            path,
            inner: Mutex::new(file),
        }
    }

    pub fn list(&self) -> Vec<UserProfile> {
        self.inner.lock().unwrap().users.clone()
    }

    pub fn get(&self, id: &str) -> Option<UserProfile> {
        self.inner
            .lock()
            .unwrap()
            .users
            .iter()
            .find(|user| user.id == id)
            .cloned()
    }

    pub fn find_by_client(&self, client_id: &str) -> Option<UserProfile> {
        if client_id.trim().is_empty() {
            return None;
        }
        self.inner
            .lock()
            .unwrap()
            .users
            .iter()
            .find(|user| user.client_ids.iter().any(|id| id == client_id))
            .cloned()
    }

    pub fn create(&self, name: &str, client_id: &str) -> Result<UserProfile, String> {
        let name = clean_name(name)?;
        let mut inner = self.inner.lock().unwrap();
        let client_id = client_id.trim();
        if !client_id.is_empty() {
            for user in &mut inner.users {
                user.client_ids.retain(|id| id != client_id);
            }
        }
        let now = unix_now();
        let user = UserProfile {
            id: Uuid::new_v4().to_string(),
            name,
            client_ids: client_list(client_id),
            created_at: now,
            updated_at: now,
            last_location: LastLocation::default(),
            folders: Vec::new(),
            playback: HashMap::new(),
        };
        inner.users.push(user.clone());
        self.persist(&inner)?;
        Ok(user)
    }

    pub fn update(
        &self,
        id: &str,
        name: Option<&str>,
        client_id: Option<&str>,
    ) -> Result<UserProfile, String> {
        let mut inner = self.inner.lock().unwrap();
        let user = inner
            .users
            .iter_mut()
            .find(|user| user.id == id)
            .ok_or_else(|| "No existe ese perfil".to_string())?;
        if let Some(name) = name {
            user.name = clean_name(name)?;
        }
        if let Some(client_id) = client_id.map(str::trim).filter(|value| !value.is_empty()) {
            for other in inner.users.iter_mut() {
                if other.id != id {
                    other.client_ids.retain(|item| item != client_id);
                }
            }
            let user = inner
                .users
                .iter_mut()
                .find(|user| user.id == id)
                .ok_or_else(|| "No existe ese perfil".to_string())?;
            if !user.client_ids.iter().any(|item| item == client_id) {
                user.client_ids.push(client_id.to_string());
            }
            user.updated_at = unix_now();
            let cloned = user.clone();
            self.persist(&inner)?;
            return Ok(cloned);
        }
        user.updated_at = unix_now();
        let cloned = user.clone();
        self.persist(&inner)?;
        Ok(cloned)
    }

    pub fn record_folder(
        &self,
        id: &str,
        drive_id: &str,
        drive_label: &str,
        path: &str,
        folder_name: &str,
    ) -> Result<UserProfile, String> {
        let path = clean_path(path)?;
        if path.is_empty() {
            return self.get(id).ok_or_else(|| "No existe ese perfil".to_string());
        }
        let mut inner = self.inner.lock().unwrap();
        let user = inner
            .users
            .iter_mut()
            .find(|user| user.id == id)
            .ok_or_else(|| "No existe ese perfil".to_string())?;
        let now = unix_now();
        let drive_id = if drive_id.trim().is_empty() {
            path.split('/').next().unwrap_or("").to_string()
        } else {
            drive_id.trim().to_string()
        };
        if let Some(existing) = user
            .folders
            .iter_mut()
            .find(|item| item.drive_id == drive_id && item.path == path)
        {
            existing.visit_count = existing.visit_count.saturating_add(1);
            existing.last_visited_at = now;
            existing.drive_label = drive_label.trim().to_string();
            existing.folder_name = folder_name.trim().to_string();
        } else {
            user.folders.push(FolderVisit {
                drive_id: drive_id.clone(),
                drive_label: drive_label.trim().to_string(),
                path: path.clone(),
                folder_name: if folder_name.trim().is_empty() {
                    path.rsplit('/').next().unwrap_or(&path).to_string()
                } else {
                    folder_name.trim().to_string()
                },
                last_visited_at: now,
                visit_count: 1,
            });
        }
        user.folders
            .sort_by(|a, b| b.last_visited_at.cmp(&a.last_visited_at));
        user.folders.truncate(FOLDER_LIMIT);
        if user.last_location.path != path {
            user.last_location.last_file.clear();
        }
        user.last_location.drive_id = drive_id;
        user.last_location.path = path;
        user.last_location.updated_at = now;
        user.updated_at = now;
        let cloned = user.clone();
        self.persist(&inner)?;
        Ok(cloned)
    }

    pub fn record_playback(
        &self,
        id: &str,
        drive_id: &str,
        path: &str,
        file_name: &str,
        position_sec: f64,
        duration_sec: f64,
    ) -> Result<PlaybackMark, String> {
        let path = clean_path(path)?;
        if path.is_empty() {
            return Err("Falta la ruta del video".into());
        }
        let mut inner = self.inner.lock().unwrap();
        let user = inner
            .users
            .iter_mut()
            .find(|user| user.id == id)
            .ok_or_else(|| "No existe ese perfil".to_string())?;
        let now = unix_now();
        let drive_id = if drive_id.trim().is_empty() {
            path.split('/').next().unwrap_or("").to_string()
        } else {
            drive_id.trim().to_string()
        };
        let mark = PlaybackMark {
            drive_id: drive_id.clone(),
            path: path.clone(),
            file_name: if file_name.trim().is_empty() {
                path.rsplit('/').next().unwrap_or(&path).to_string()
            } else {
                file_name.trim().to_string()
            },
            position_sec: position_sec.max(0.0),
            duration_sec: duration_sec.max(0.0),
            updated_at: now,
        };
        user.playback.insert(path.clone(), mark.clone());
        if user.playback.len() > PLAYBACK_LIMIT {
            let mut marks: Vec<_> = user.playback.values().cloned().collect();
            marks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            marks.truncate(PLAYBACK_LIMIT);
            user.playback = marks
                .into_iter()
                .map(|item| (item.path.clone(), item))
                .collect();
        }
        let folder = path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        user.last_location = LastLocation {
            drive_id,
            path: if folder.is_empty() { path } else { folder },
            last_file: mark.file_name.clone(),
            updated_at: now,
        };
        user.updated_at = now;
        self.persist(&inner)?;
        Ok(mark)
    }

    pub fn clear_history(&self, id: &str) -> Result<UserProfile, String> {
        let mut inner = self.inner.lock().unwrap();
        let user = inner
            .users
            .iter_mut()
            .find(|user| user.id == id)
            .ok_or_else(|| "No existe ese perfil".to_string())?;
        user.folders.clear();
        user.playback.clear();
        user.last_location = LastLocation::default();
        user.updated_at = unix_now();
        let cloned = user.clone();
        self.persist(&inner)?;
        Ok(cloned)
    }

    pub fn remove_folder(&self, id: &str, path: &str) -> Result<UserProfile, String> {
        let path = clean_path(path)?;
        let mut inner = self.inner.lock().unwrap();
        let user = inner
            .users
            .iter_mut()
            .find(|user| user.id == id)
            .ok_or_else(|| "No existe ese perfil".to_string())?;
        user.folders.retain(|item| item.path != path);
        if user.last_location.path == path {
            user.last_location = LastLocation::default();
        }
        user.updated_at = unix_now();
        let cloned = user.clone();
        self.persist(&inner)?;
        Ok(cloned)
    }

    fn persist(&self, file: &UserFile) -> Result<(), String> {
        write_users(&self.path, file).map_err(|err| err.to_string())
    }
}

fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("El perfil necesita un nombre".into());
    }
    if name.chars().count() > 40 {
        return Err("El nombre del perfil es demasiado largo".into());
    }
    Ok(name.to_string())
}

fn clean_path(path: &str) -> Result<String, String> {
    let path = path.trim().trim_matches('/');
    if path.contains("..") || path.contains('\0') {
        return Err("Ruta inválida".into());
    }
    Ok(path.to_string())
}

fn client_list(client_id: &str) -> Vec<String> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        Vec::new()
    } else {
        vec![client_id.to_string()]
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0)
}

fn read_users(path: &Path) -> Option<UserFile> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn write_users(path: &Path, file: &UserFile) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(file).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    fs::write(&tmp, data)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp, path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn historial_se_deduplica_y_sobrevive_al_reinicio() {
        let dir = tempdir().unwrap();
        let store = UserStore::open(dir.path());
        let user = store.create("LG TV", "cliente-1").unwrap();
        store
            .record_folder(&user.id, "disco1", "HGST", "disco1/Anime", "Anime")
            .unwrap();
        store
            .record_folder(&user.id, "disco1", "HGST", "disco1/Anime", "Anime")
            .unwrap();
        store
            .record_playback(&user.id, "disco1", "disco1/Anime/cap.mkv", "cap.mkv", 872.0, 2530.0)
            .unwrap();
        let again = UserStore::open(dir.path());
        let saved = again.get(&user.id).unwrap();
        assert_eq!(saved.folders.len(), 1);
        assert_eq!(saved.folders[0].visit_count, 2);
        assert_eq!(saved.last_location.last_file, "cap.mkv");
        assert_eq!(saved.playback["disco1/Anime/cap.mkv"].position_sec, 872.0);
        assert_eq!(again.find_by_client("cliente-1").unwrap().name, "LG TV");
        again
            .record_folder(&user.id, "disco1", "HGST", "disco1/Peliculas", "Peliculas")
            .unwrap();
        let moved = again.get(&user.id).unwrap();
        assert_eq!(moved.last_location.path, "disco1/Peliculas");
        assert!(moved.last_location.last_file.is_empty());
    }
}
