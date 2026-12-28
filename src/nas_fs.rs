//! Copia y movimiento de archivos del NAS, con progreso y cancelación.

use crate::mounts::device_id_for_path;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Rename,
    Overwrite,
    Skip,
}

impl ConflictPolicy {
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("rename").trim().to_ascii_lowercase().as_str() {
            "rename" | "keep" | "both" => Ok(Self::Rename),
            "overwrite" | "replace" => Ok(Self::Overwrite),
            "skip" => Ok(Self::Skip),
            other => Err(format!("Política de conflicto desconocida: {other}")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub current: String,
}

pub fn measure_tree(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(meta.len());
    }
    if meta.is_file() {
        return Ok(meta.len());
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        total = total.saturating_add(measure_tree(&entry?.path())?);
    }
    Ok(total)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TreeStats {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
}

pub fn measure_tree_stats(path: &Path) -> io::Result<TreeStats> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || meta.is_file() {
        return Ok(TreeStats {
            bytes: meta.len(),
            files: 1,
            folders: 0,
        });
    }
    if !meta.is_dir() {
        return Ok(TreeStats::default());
    }
    let mut stats = TreeStats {
        bytes: 0,
        files: 0,
        folders: 1,
    };
    for entry in fs::read_dir(path)? {
        let child = measure_tree_stats(&entry?.path())?;
        stats.bytes = stats.bytes.saturating_add(child.bytes);
        stats.files = stats.files.saturating_add(child.files);
        stats.folders = stats.folders.saturating_add(child.folders);
    }
    Ok(stats)
}

pub fn count_files(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || meta.is_file() {
        return Ok(1);
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        total = total.saturating_add(count_files(&entry?.path())?);
    }
    Ok(total)
}

pub fn unique_sibling(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("archivo");
    let (stem, ext) = split_name(name);
    for index in 2..10_000 {
        let candidate_name = if ext.is_empty() {
            format!("{stem} ({index})")
        } else {
            format!("{stem} ({index}).{ext}")
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    parent.join(format!("{stem}-{stamp}{ext_suffix}", ext_suffix = if ext.is_empty() { String::new() } else { format!(".{ext}") }))
}

fn split_name(name: &str) -> (String, String) {
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if !stem.is_empty() && !ext.is_empty() && !name.starts_with('.') {
            return (stem.to_string(), ext.to_string());
        }
    }
    (name.to_string(), String::new())
}

pub fn same_filesystem(a: &Path, b: &Path) -> bool {
    match (device_id_for_path(a), device_id_for_path(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

pub fn is_inside(parent: &Path, child: &Path) -> bool {
    let parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
    let child = child.canonicalize().unwrap_or_else(|_| child.to_path_buf());
    child.starts_with(&parent)
}

pub fn copy_tree(
    src: &Path,
    dest: &Path,
    cancel: &AtomicBool,
    progress: &mut TransferProgress,
    on_progress: &mut dyn FnMut(&TransferProgress),
) -> io::Result<()> {
    check_cancel(cancel)?;
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "No se copian enlaces simbólicos",
        ));
    }
    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(
                &entry.path(),
                &dest.join(entry.file_name()),
                cancel,
                progress,
                on_progress,
            )?;
        }
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    copy_file(src, dest, cancel, progress, on_progress)
}

fn copy_file(
    src: &Path,
    dest: &Path,
    cancel: &AtomicBool,
    progress: &mut TransferProgress,
    on_progress: &mut dyn FnMut(&TransferProgress),
) -> io::Result<()> {
    progress.current = src
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_string();
    on_progress(progress);
    let mut reader = File::open(src)?;
    let mut writer = File::create(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        check_cancel(cancel)?;
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buf[..read])?;
        progress.bytes_done = progress.bytes_done.saturating_add(read as u64);
        on_progress(progress);
        pace_copy_for_tests();
    }
    writer.flush()?;
    progress.files_done = progress.files_done.saturating_add(1);
    on_progress(progress);
    if let Ok(meta) = fs::metadata(src) {
        let _ = fs::set_permissions(dest, meta.permissions());
    }
    Ok(())
}

fn pace_copy_for_tests() {
    if let Ok(value) = std::env::var("OPENLIST_COPY_PACE_MS") {
        if let Ok(ms) = value.parse::<u64>() {
            if ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
        }
    }
}

pub fn remove_tree(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn verify_copy(src: &Path, dest: &Path) -> io::Result<()> {
    let src_meta = fs::symlink_metadata(src)?;
    let dest_meta = fs::symlink_metadata(dest)?;
    if src_meta.is_dir() {
        if !dest_meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "La copia no creó la carpeta destino",
            ));
        }
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            verify_copy(&entry.path(), &dest.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if src_meta.len() != dest_meta.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "El tamaño copiado no coincide con el original",
        ));
    }
    Ok(())
}

pub fn move_tree(
    src: &Path,
    dest: &Path,
    cancel: &AtomicBool,
    progress: &mut TransferProgress,
    on_progress: &mut dyn FnMut(&TransferProgress),
) -> io::Result<()> {
    check_cancel(cancel)?;
    if dest.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "El destino ya existe",
        ));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if same_filesystem(src, dest.parent().unwrap_or(dest)) {
        fs::rename(src, dest)?;
        let size = measure_tree(dest).unwrap_or(0);
        let files = count_files(dest).unwrap_or(1);
        progress.bytes_done = progress.bytes_done.saturating_add(size);
        progress.files_done = progress.files_done.saturating_add(files);
        progress.current = dest
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_string();
        on_progress(progress);
        return Ok(());
    }
    copy_tree(src, dest, cancel, progress, on_progress)?;
    verify_copy(src, dest)?;
    remove_tree(src)?;
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelado"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn copia_archivo_y_carpeta() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("origen");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"hola").unwrap();
        fs::write(src.join("sub").join("b.txt"), b"mundo").unwrap();
        let dest = dir.path().join("copia");
        let cancel = AtomicBool::new(false);
        let mut progress = TransferProgress {
            bytes_done: 0,
            bytes_total: measure_tree(&src).unwrap(),
            files_done: 0,
            files_total: count_files(&src).unwrap(),
            current: String::new(),
        };
        copy_tree(&src, &dest, &cancel, &mut progress, &mut |_| {}).unwrap();
        verify_copy(&src, &dest).unwrap();
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hola");
        assert_eq!(progress.bytes_done, progress.bytes_total);
        assert_eq!(progress.files_done, 2);
        let stats = measure_tree_stats(&src).unwrap();
        assert_eq!(stats.bytes, 9);
        assert_eq!(stats.files, 2);
        assert_eq!(stats.folders, 2);
    }

    #[test]
    fn copia_por_bloques_avisa_el_progreso() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bloque.bin");
        fs::write(&src, vec![7u8; 600 * 1024]).unwrap();
        let dest = dir.path().join("bloque-copia.bin");
        let cancel = AtomicBool::new(false);
        let mut progress = TransferProgress {
            bytes_done: 0,
            bytes_total: 600 * 1024,
            files_done: 0,
            files_total: 1,
            current: String::new(),
        };
        let mut updates = 0u32;
        copy_tree(&src, &dest, &cancel, &mut progress, &mut |_| {
            updates += 1;
        })
        .unwrap();
        assert!(updates >= 3, "la copia por bloques debe informar varias veces");
        assert_eq!(progress.bytes_done, 600 * 1024);
        assert_eq!(progress.files_done, 1);
    }

    #[test]
    fn cancelar_copia_por_bloques_se_detiene() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("grande.bin");
        fs::write(&src, vec![3u8; 800 * 1024]).unwrap();
        let dest = dir.path().join("grande-copia.bin");
        let cancel = AtomicBool::new(false);
        let mut progress = TransferProgress {
            bytes_done: 0,
            bytes_total: 800 * 1024,
            files_done: 0,
            files_total: 1,
            current: String::new(),
        };
        let err = copy_tree(&src, &dest, &cancel, &mut progress, &mut |_| {
            cancel.store(true, Ordering::Relaxed);
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(progress.bytes_done < progress.bytes_total);
    }

    #[test]
    fn nombre_unico_conserva_extension() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nota.txt");
        fs::write(&path, b"x").unwrap();
        let unique = unique_sibling(&path);
        assert_eq!(unique.file_name().unwrap(), "nota (2).txt");
    }
}
