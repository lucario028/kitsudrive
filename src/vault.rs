//! Bóveda de contraseñas reutilizables para archivos ZIP y RAR.

use crate::persist::StorePaths;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivePassword {
    pub id: Uuid,
    #[serde(default)]
    pub label: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PasswordVault {
    #[serde(default)]
    pub passwords: Vec<ArchivePassword>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchivePasswordPublic {
    pub id: Uuid,
    pub label: String,
    pub masked: String,
}

impl ArchivePassword {
    pub fn new(label: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            label: label.into(),
            password: password.into(),
        }
    }

    pub fn public(&self) -> ArchivePasswordPublic {
        ArchivePasswordPublic {
            id: self.id,
            label: self.label.clone(),
            masked: mask_secret(&self.password),
        }
    }
}

pub fn mask_secret(secret: &str) -> String {
    if secret.is_empty() {
        String::new()
    } else {
        "••••••••".into()
    }
}

pub fn load_vault(paths: &StorePaths) -> PasswordVault {
    let Ok(data) = fs::read(paths.archive_passwords_file()) else {
        return PasswordVault::default();
    };
    serde_json::from_slice(&data).unwrap_or_default()
}

pub fn save_vault(paths: &StorePaths, vault: &PasswordVault) -> io::Result<()> {
    paths.ensure_dirs()?;
    let path = paths.archive_passwords_file();
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(vault)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, data)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp, &path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

pub fn add_password(
    paths: &StorePaths,
    label: &str,
    password: &str,
) -> io::Result<ArchivePassword> {
    if password.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "la contraseña no puede estar vacía",
        ));
    }
    let mut vault = load_vault(paths);
    let entry = ArchivePassword::new(label.trim(), password);
    vault.passwords.push(entry.clone());
    save_vault(paths, &vault)?;
    Ok(entry)
}

pub fn delete_password(paths: &StorePaths, id: Uuid) -> io::Result<bool> {
    let mut vault = load_vault(paths);
    let before = vault.passwords.len();
    vault.passwords.retain(|entry| entry.id != id);
    let removed = vault.passwords.len() != before;
    if removed {
        save_vault(paths, &vault)?;
    }
    Ok(removed)
}

pub fn password_list(paths: &StorePaths) -> Vec<String> {
    load_vault(paths)
        .passwords
        .into_iter()
        .map(|entry| entry.password)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    #[test]
    fn guarda_boveda_con_permisos_privados_y_no_expone_la_clave() {
        let dir = tempdir().unwrap();
        let paths = StorePaths::from_root(dir.path());
        let entry = add_password(&paths, "Series", "clave-secreta").unwrap();
        let loaded = load_vault(&paths);
        assert_eq!(loaded.passwords.len(), 1);
        assert_eq!(loaded.passwords[0].password, "clave-secreta");
        let public = loaded.passwords[0].public();
        assert_eq!(public.id, entry.id);
        assert_eq!(public.label, "Series");
        assert!(!public.masked.contains("clave"));
        let mode = fs::metadata(paths.archive_passwords_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert!(delete_password(&paths, entry.id).unwrap());
        assert!(load_vault(&paths).passwords.is_empty());
    }

    #[test]
    fn archivo_ausente_equivale_a_boveda_vacia() {
        let dir = tempdir().unwrap();
        let paths = StorePaths::from_root(dir.path());
        assert!(load_vault(&paths).passwords.is_empty());
    }
}
