use crate::gdrive::{DriveClient, DriveError};
use crate::kumoyami::{KumoClient, KumoError};
use crate::models::{sanitize_relative, RemoteEntry, SourceKind};
use crate::openlist::{OpenListClient, OpenListError};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct QueuedFile {
    pub remote_path: String,
    pub relative_path: String,
    pub size: u64,
    pub sign: String,
    pub source: SourceKind,
    pub resource_key: String,
    pub mime_type: String,
}

impl QueuedFile {
    pub fn openlist(
        remote_path: impl Into<String>,
        relative_path: impl Into<String>,
        size: u64,
        sign: impl Into<String>,
    ) -> Self {
        Self {
            remote_path: remote_path.into(),
            relative_path: relative_path.into(),
            size,
            sign: sign.into(),
            source: SourceKind::OpenList,
            resource_key: String::new(),
            mime_type: String::new(),
        }
    }

    pub fn kumo(entry: &RemoteEntry, relative_path: impl Into<String>) -> Self {
        Self {
            remote_path: entry.path.clone(),
            relative_path: relative_path.into(),
            size: entry.size,
            sign: String::new(),
            source: SourceKind::KumoYami,
            resource_key: String::new(),
            mime_type: entry.mime_type.clone(),
        }
    }

    pub fn drive(entry: &RemoteEntry, relative_path: impl Into<String>) -> Self {
        Self {
            remote_path: entry.path.clone(),
            relative_path: relative_path.into(),
            size: entry.size,
            sign: String::new(),
            source: SourceKind::GoogleDrive,
            resource_key: entry.resource_key.clone(),
            mime_type: entry.mime_type.clone(),
        }
    }
}

/// Expande una selección (archivos y carpetas) a una lista plana de archivos,
/// conservando la estructura de carpetas relativa al directorio actual.
pub async fn expand_selection(
    client: &OpenListClient,
    current_dir: &str,
    selected: &[RemoteEntry],
    passwords: &HashMap<String, String>,
) -> Result<Vec<QueuedFile>, OpenListError> {
    let mut files = Vec::new();
    for entry in selected {
        if entry.is_dir {
            expand_dir(
                client,
                &entry.path,
                &entry.name,
                passwords,
                &mut files,
            )
            .await?;
        } else {
            files.push(QueuedFile::openlist(
                entry.path.clone(),
                sanitize_relative(&entry.name),
                entry.size,
                entry.sign.clone(),
            ));
        }
    }
    let _ = current_dir;
    Ok(files)
}

fn expand_dir<'a>(
    client: &'a OpenListClient,
    remote_dir: &'a str,
    relative_dir: &'a str,
    passwords: &'a HashMap<String, String>,
    out: &'a mut Vec<QueuedFile>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), OpenListError>> + Send + 'a>> {
    Box::pin(async move {
        let password = password_for(remote_dir, passwords);
        let listing = client.list_all(remote_dir, &password, false).await?;
        for entry in listing.entries {
            let rel = if relative_dir.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative_dir}/{}", entry.name)
            };
            if entry.is_dir {
                expand_dir(client, &entry.path, &rel, passwords, out).await?;
            } else {
                out.push(QueuedFile::openlist(
                    entry.path,
                    sanitize_relative(&rel),
                    entry.size,
                    entry.sign,
                ));
            }
        }
        Ok(())
    })
}

/// Expande una selección de Google Drive, resolviendo carpetas y accesos directos.
pub async fn expand_drive_selection(
    client: &DriveClient,
    selected: &[RemoteEntry],
) -> Result<Vec<QueuedFile>, DriveError> {
    let mut files = Vec::new();
    for entry in selected {
        let resolved = client
            .resolve_item(
                &entry.path,
                if entry.resource_key.is_empty() {
                    None
                } else {
                    Some(entry.resource_key.as_str())
                },
            )
            .await?;
        if resolved.is_dir {
            expand_drive_dir(client, &resolved.id, &resolved.resource_key, &entry.name, &mut files)
                .await?;
        } else {
            let display = crate::gdrive::resolved_to_entry(resolved);
            files.push(QueuedFile::drive(
                &display,
                sanitize_relative(&display.name),
            ));
        }
    }
    Ok(files)
}

fn expand_drive_dir<'a>(
    client: &'a DriveClient,
    folder_id: &'a str,
    resource_key: &'a str,
    relative_dir: &'a str,
    out: &'a mut Vec<QueuedFile>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), DriveError>> + Send + 'a>> {
    Box::pin(async move {
        let listing = client
            .list_folder(
                folder_id,
                if resource_key.is_empty() {
                    None
                } else {
                    Some(resource_key)
                },
            )
            .await?;
        for entry in listing.entries {
            let rel = if relative_dir.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative_dir}/{}", entry.name)
            };
            if entry.is_dir {
                expand_drive_dir(client, &entry.path, &entry.resource_key, &rel, out).await?;
            } else {
                out.push(QueuedFile::drive(&entry, sanitize_relative(&rel)));
            }
        }
        Ok(())
    })
}

/// Expande una selección de KumoYami (Archivos o Biblioteca).
pub async fn expand_kumo_selection(
    client: &KumoClient,
    selected: &[RemoteEntry],
    passwords: &HashMap<String, String>,
) -> Result<Vec<QueuedFile>, KumoError> {
    let mut files = Vec::new();
    for entry in selected {
        if entry.locked {
            let password = password_for(&entry.path, passwords);
            if entry.path.starts_with("library:") {
                let lib = entry.path.trim_start_matches("library:");
                client.unlock_library(lib, &password).await?;
            } else {
                client.unlock_files(&entry.path, &password).await?;
            }
        }
        if entry.is_dir {
            expand_kumo_dir(client, entry, &entry.name, passwords, &mut files).await?;
        } else {
            files.push(QueuedFile::kumo(entry, sanitize_relative(&entry.name)));
        }
    }
    Ok(files)
}

fn expand_kumo_dir<'a>(
    client: &'a KumoClient,
    entry: &'a RemoteEntry,
    relative_dir: &'a str,
    passwords: &'a HashMap<String, String>,
    out: &'a mut Vec<QueuedFile>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), KumoError>> + Send + 'a>> {
    Box::pin(async move {
        let children = list_kumo_children(client, entry, passwords).await?;
        for child in children {
            let rel = if relative_dir.is_empty() {
                child.name.clone()
            } else {
                format!("{relative_dir}/{}", child.name)
            };
            if child.locked {
                let password = password_for(&child.path, passwords);
                if child.path.starts_with("library:") {
                    client
                        .unlock_library(child.path.trim_start_matches("library:"), &password)
                        .await?;
                } else {
                    client.unlock_files(&child.path, &password).await?;
                }
            }
            if child.is_dir {
                expand_kumo_dir(client, &child, &rel, passwords, out).await?;
            } else {
                out.push(QueuedFile::kumo(&child, sanitize_relative(&rel)));
            }
        }
        Ok(())
    })
}

async fn list_kumo_children(
    client: &KumoClient,
    entry: &RemoteEntry,
    passwords: &HashMap<String, String>,
) -> Result<Vec<RemoteEntry>, KumoError> {
    if entry.path == "library:" || entry.path == "libraries" {
        return client.list_libraries().await;
    }
    if let Some(lib) = entry.path.strip_prefix("library:") {
        match client.browse_library(lib, None).await {
            Ok((items, _)) => return Ok(items),
            Err(err) if err.is_password() => {
                let password = password_for(&entry.path, passwords);
                client.unlock_library(lib, &password).await?;
                let (items, _) = client.browse_library(lib, None).await?;
                return Ok(items);
            }
            Err(_) => {
                let (_title, children) = client.title(lib).await?;
                return Ok(children);
            }
        }
    }
    match client.list_files(&entry.path).await {
        Ok(items) => Ok(items),
        Err(err) if err.is_password() => {
            let password = password_for(&entry.path, passwords);
            client.unlock_files(&entry.path, &password).await?;
            client.list_files(&entry.path).await
        }
        Err(_) => {
            let (_title, children) = client.title(&entry.path).await?;
            Ok(children)
        }
    }
}

pub fn password_for(path: &str, passwords: &HashMap<String, String>) -> String {
    if let Some(p) = passwords.get(path) {
        return p.clone();
    }
    let mut current = path.to_string();
    loop {
        current = crate::models::parent_remote(&current);
        if let Some(p) = passwords.get(&current) {
            return p.clone();
        }
        if current == "/" {
            break;
        }
    }
    String::new()
}
