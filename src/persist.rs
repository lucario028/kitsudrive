use crate::models::{AppConfig, QueuesState};
use directories::ProjectDirs;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const QUALIFIER: &str = "mx";
const ORG: &str = "OpenListDescargas";
const APP: &str = "openlist-descargas";

#[derive(Debug, Clone)]
pub struct StorePaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl StorePaths {
    pub fn xdg() -> Self {
        if let Some(dirs) = ProjectDirs::from(QUALIFIER, ORG, APP) {
            let state = dirs
                .state_dir()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| dirs.data_local_dir().to_path_buf());
            Self {
                config_dir: dirs.config_dir().to_path_buf(),
                data_dir: dirs.data_dir().to_path_buf(),
                state_dir: state,
            }
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            Self {
                config_dir: PathBuf::from(&home).join(".config").join(APP),
                data_dir: PathBuf::from(&home).join(".local/share").join(APP),
                state_dir: PathBuf::from(&home).join(".local/state").join(APP),
            }
        }
    }

    pub fn from_data_dir(dir: impl AsRef<Path>) -> Self {
        Self::from_root(dir)
    }

    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            state_dir: root.join("state"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn queues_file(&self) -> PathBuf {
        self.data_dir.join("queues.json")
    }

    pub fn drive_tokens_file(&self) -> PathBuf {
        self.config_dir.join("gdrive-tokens.json")
    }

    pub fn kumo_tokens_file(&self) -> PathBuf {
        self.config_dir.join("kumoyami-tokens.json")
    }

    pub fn archive_passwords_file(&self) -> PathBuf {
        self.config_dir.join("archive-passwords.json")
    }

    pub fn api_token_file(&self) -> PathBuf {
        self.config_dir.join("api_token")
    }

    pub fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        fs::create_dir_all(&self.data_dir)?;
        fs::create_dir_all(&self.state_dir)?;
        Ok(())
    }
}

pub fn load_config(paths: &StorePaths) -> AppConfig {
    read_json(&paths.config_file()).unwrap_or_default()
}

pub fn save_config(paths: &StorePaths, config: &AppConfig) -> io::Result<()> {
    paths.ensure_dirs()?;
    write_json_private(&paths.config_file(), config)
}

pub fn load_queues(paths: &StorePaths) -> QueuesState {
    let mut state: QueuesState = read_json(&paths.queues_file()).unwrap_or_default();
    for queue in &mut state.queues {
        queue.max_parallel = crate::models::DownloadQueue::clamp_parallel(queue.max_parallel);
        queue.normalize_schedule();
        for task in &mut queue.tasks {
            if task.status.is_active() {
                task.status = crate::models::TaskStatus::Pending;
                task.speed_bps = 0.0;
            }
            if matches!(
                task.extract_status,
                crate::models::ExtractStatus::Extracting | crate::models::ExtractStatus::Queued
            ) {
                task.extract_status = crate::models::ExtractStatus::Pending;
            }
        }
    }
    state
}

pub fn save_queues(paths: &StorePaths, state: &QueuesState) -> io::Result<()> {
    paths.ensure_dirs()?;
    write_json_private(&paths.queues_file(), state)
}

pub fn load_drive_tokens(
    paths: &StorePaths,
) -> std::collections::HashMap<String, crate::gdrive_oauth::TokenSet> {
    read_json(&paths.drive_tokens_file()).unwrap_or_default()
}

pub fn save_drive_tokens(
    paths: &StorePaths,
    tokens: &std::collections::HashMap<String, crate::gdrive_oauth::TokenSet>,
) -> io::Result<()> {
    paths.ensure_dirs()?;
    write_json_private(&paths.drive_tokens_file(), tokens)
}

pub fn save_drive_token(
    paths: &StorePaths,
    profile_key: &str,
    token: &crate::gdrive_oauth::TokenSet,
) -> io::Result<()> {
    let mut all = load_drive_tokens(paths);
    all.insert(profile_key.to_string(), token.clone());
    save_drive_tokens(paths, &all)
}

pub fn load_kumo_tokens(paths: &StorePaths) -> std::collections::HashMap<String, String> {
    read_json(&paths.kumo_tokens_file()).unwrap_or_default()
}

pub fn save_kumo_tokens(
    paths: &StorePaths,
    tokens: &std::collections::HashMap<String, String>,
) -> io::Result<()> {
    paths.ensure_dirs()?;
    write_json_private(&paths.kumo_tokens_file(), tokens)
}

pub fn save_kumo_token(paths: &StorePaths, profile_key: &str, token: &str) -> io::Result<()> {
    let mut all = load_kumo_tokens(paths);
    if token.is_empty() {
        all.remove(profile_key);
    } else {
        all.insert(profile_key.to_string(), token.to_string());
    }
    save_kumo_tokens(paths, &all)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn write_json_private<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, data)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp, path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AuthMode, ConnectionProfile, DownloadQueue, DownloadTask, TaskStatus};
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    #[test]
    fn persiste_config_y_colas() {
        let dir = tempdir().unwrap();
        let paths = StorePaths::from_root(dir.path());
        let mut config = AppConfig::default();
        config.profiles.push(ConnectionProfile::new(
            "Casa",
            "http://127.0.0.1:5244",
            AuthMode::Guest,
        ));
        save_config(&paths, &config).unwrap();
        let loaded = load_config(&paths);
        assert_eq!(loaded.profiles.len(), 1);
        assert_eq!(loaded.profiles[0].name, "Casa");

        let mut queue = DownloadQueue::new("HDD 1", dir.path().join("dest"));
        let mut task = DownloadTask::new(
            "/a.bin".into(),
            "a.bin".into(),
            10,
            String::new(),
            String::new(),
        );
        task.status = TaskStatus::Downloading;
        task.downloaded = 4;
        queue.tasks.push(task);
        save_queues(
            &paths,
            &QueuesState {
                queues: vec![queue],
            },
        )
        .unwrap();
        let restored = load_queues(&paths);
        assert_eq!(restored.queues.len(), 1);
        assert_eq!(restored.queues[0].tasks[0].status, TaskStatus::Pending);
        assert_eq!(restored.queues[0].tasks[0].downloaded, 4);

        let token = crate::gdrive_oauth::TokenSet {
            access_token: "acceso".into(),
            refresh_token: "renovar".into(),
            expires_at: 9_999_999_999,
            token_type: "Bearer".into(),
        };
        save_drive_token(&paths, "perfil", &token).unwrap();
        let loaded = load_drive_tokens(&paths);
        assert_eq!(loaded["perfil"].refresh_token, "renovar");
        let mode = std::fs::metadata(paths.drive_tokens_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        save_kumo_token(&paths, "kumo", "bearer-secreto").unwrap();
        let kumo = load_kumo_tokens(&paths);
        assert_eq!(kumo["kumo"], "bearer-secreto");
        let kumo_mode = std::fs::metadata(paths.kumo_tokens_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(kumo_mode, 0o600);
    }
}
