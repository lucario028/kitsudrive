//! Detección y descompresión de ZIP, RAR y 7z, con espera de volúmenes y protección Zip Slip.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExtractError {
    #[error("{0}")]
    Message(String),
    #[error("El archivo requiere contraseña")]
    NeedsPassword,
    #[error("No hay una herramienta de descompresión disponible (7z, unrar, unar o unzip)")]
    NoTool,
    #[error("Descompresión cancelada")]
    Canceled,
}

#[derive(Debug, Clone, Default)]
pub struct ExtractLiveProgress {
    pub tool: String,
    pub progress_percent: f64,
    pub current_file: Option<String>,
    pub files_extracted: u64,
    pub files_total: Option<u64>,
    pub bytes_extracted: u64,
    pub bytes_total: Option<u64>,
}

pub type ProgressSink<'a> = &'a dyn Fn(ExtractLiveProgress);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    Rar,
    SevenZ,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveRole {
    /// Archivo que se puede descomprimir cuando estén todas sus partes.
    Primary { kind: ArchiveKind, set_key: String },
    /// Volumen secundario: no se descomprime por separado.
    Secondary { set_key: String },
}

#[derive(Debug, Clone)]
pub struct ArchiveSet {
    pub kind: ArchiveKind,
    pub primary: PathBuf,
    pub parts: Vec<PathBuf>,
    pub set_key: String,
}

pub fn classify_name(name: &str) -> Option<ArchiveRole> {
    let lower = name.to_ascii_lowercase();
    if let Some(stem) = strip_suffix_ci(&lower, ".zip") {
        if stem.ends_with(".z") || numbered_zip_part(&lower) {
            return Some(ArchiveRole::Secondary {
                set_key: zip_set_key(&lower),
            });
        }
        return Some(ArchiveRole::Primary {
            kind: ArchiveKind::Zip,
            set_key: lower.clone(),
        });
    }
    if let Some((base, part)) = rar_part(&lower) {
        let set_key = format!("{base}.rar");
        if part <= 1 {
            return Some(ArchiveRole::Primary {
                kind: ArchiveKind::Rar,
                set_key,
            });
        }
        return Some(ArchiveRole::Secondary { set_key });
    }
    if is_rar_volume_ext(&lower) {
        let set_key = rar_volume_set_key(&lower);
        return Some(ArchiveRole::Secondary { set_key });
    }
    if lower.ends_with(".rar") {
        return Some(ArchiveRole::Primary {
            kind: ArchiveKind::Rar,
            set_key: lower,
        });
    }
    if lower.ends_with(".7z") {
        return Some(ArchiveRole::Primary {
            kind: ArchiveKind::SevenZ,
            set_key: lower,
        });
    }
    None
}

pub fn classify_path(path: &Path) -> Option<ArchiveRole> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(classify_name)
}

pub fn archive_folder_name(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("archivo");
    let lower = name.to_ascii_lowercase();
    if let Some((base, _)) = rar_part(&lower) {
        return base;
    }
    if let Some(stem) = name.rsplit_once('.').map(|(stem, _)| stem) {
        if !stem.is_empty() {
            return stem.to_string();
        }
    }
    name.to_string()
}

pub fn default_extract_dir(archive: &Path) -> PathBuf {
    let parent = archive.parent().unwrap_or_else(|| Path::new("."));
    parent.join(archive_folder_name(archive))
}

/// Reúne las partes presentes junto al archivo principal.
pub fn collect_parts(primary: &Path) -> ArchiveSet {
    let role = classify_path(primary);
    let kind = match role {
        Some(ArchiveRole::Primary { kind, .. }) => kind,
        _ => ArchiveKind::Zip,
    };
    let set_key = match classify_path(primary) {
        Some(ArchiveRole::Primary { set_key, .. } | ArchiveRole::Secondary { set_key }) => set_key,
        None => primary
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase(),
    };
    let parent = primary.parent().unwrap_or_else(|| Path::new("."));
    let mut parts = Vec::new();
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if name.ends_with(".part") {
                continue;
            }
            if belongs_to_set(name, &set_key, kind) {
                parts.push(path);
            }
        }
    }
    if parts.is_empty() {
        parts.push(primary.to_path_buf());
    }
    parts.sort();
    ArchiveSet {
        kind,
        primary: primary.to_path_buf(),
        parts,
        set_key,
    }
}

/// `true` si falta alguna parte hermana o todavía hay una descarga `.part`.
pub fn waiting_for_parts(primary: &Path, expected_names: &[String]) -> bool {
    let parent = primary.parent().unwrap_or_else(|| Path::new("."));
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".part") {
                let stem = name.trim_end_matches(".part");
                if expected_names.iter().any(|expected| expected == stem)
                    || classify_name(stem).is_some() && same_set(stem, primary)
                {
                    return true;
                }
            }
        }
    }
    for expected in expected_names {
        if !parent.join(expected).exists() {
            return true;
        }
    }
    let set = collect_parts(primary);
    if set.kind == ArchiveKind::Rar {
        let numbers: Vec<u32> = set
            .parts
            .iter()
            .filter_map(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| rar_part(&name.to_ascii_lowercase()).map(|(_, part)| part))
            })
            .collect();
        if !numbers.is_empty() {
            let max = *numbers.iter().max().unwrap_or(&1);
            for part in 1..=max {
                if !numbers.contains(&part) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn safe_join(root: &Path, entry: &str) -> Result<PathBuf, ExtractError> {
    let entry = entry.replace('\\', "/");
    if entry.starts_with('/') || entry.starts_with("//") {
        return Err(ExtractError::Message(format!(
            "ruta absoluta rechazada: {entry}"
        )));
    }
    let mut normalized = PathBuf::new();
    for component in Path::new(&entry).components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ExtractError::Message(format!(
                    "ruta fuera de la carpeta de destino: {entry}"
                )));
            }
        }
    }
    let joined = root.join(&normalized);
    if !joined.starts_with(root) {
        return Err(ExtractError::Message(format!(
            "ruta fuera de la carpeta de destino: {entry}"
        )));
    }
    Ok(joined)
}

pub fn validate_entry_names(root: &Path, entries: &[String]) -> Result<(), ExtractError> {
    for entry in entries {
        let trimmed = entry.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        safe_join(root, trimmed)?;
    }
    Ok(())
}

pub fn ensure_tree_inside(root: &Path) -> Result<(), ExtractError> {
    let root = root
        .canonicalize()
        .map_err(|e| ExtractError::Message(format!("no se pudo resolver el destino: {e}")))?;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .map_err(|e| ExtractError::Message(format!("no se pudo revisar lo extraído: {e}")))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| {
                ExtractError::Message(format!("no se pudo revisar {}: {e}", path.display()))
            })?;
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).unwrap_or_default();
                let resolved = if target.is_absolute() {
                    target
                } else {
                    path.parent().unwrap_or(&root).join(target)
                };
                if let Ok(canon) = resolved.canonicalize() {
                    if !canon.starts_with(&root) {
                        return Err(ExtractError::Message(
                            "la extracción intentó salir de la carpeta de destino".into(),
                        ));
                    }
                }
                continue;
            }
            let canon = path.canonicalize().map_err(|e| {
                ExtractError::Message(format!("no se pudo resolver {}: {e}", path.display()))
            })?;
            if !canon.starts_with(&root) {
                return Err(ExtractError::Message(
                    "la extracción intentó salir de la carpeta de destino".into(),
                ));
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

pub fn list_archive_entries(
    archive: &Path,
    password: Option<&str>,
) -> Result<Vec<String>, ExtractError> {
    if is_rar_archive(archive) {
        if let Some(tool) = find_tool(&["unrar"]) {
            let mut cmd = tool_command(&tool);
            cmd.arg("lb");
            cmd.arg(unrar_password_arg(password));
            cmd.arg(archive);
            let output = run_tool(&mut cmd)?;
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                return Ok(text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(ToString::to_string)
                    .collect());
            }
            if matches!(classify_tool_failure("unrar", &output, password), ExtractError::NeedsPassword)
            {
                return Err(ExtractError::NeedsPassword);
            }
        }
    }
    if let Some(tool) = find_tool(&["7z", "7zz"]) {
        let mut cmd = tool_command(&tool);
        cmd.args(["l", "-ba", "-slt"]);
        cmd.arg(seven_zip_password_arg(password));
        cmd.arg(archive);
        let output = run_tool(&mut cmd)?;
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut entries = Vec::new();
            for line in text.lines() {
                if let Some(path) = line.strip_prefix("Path = ") {
                    if path != archive.to_string_lossy() {
                        entries.push(path.to_string());
                    }
                }
            }
            return Ok(entries);
        }
        if matches!(
            classify_tool_failure("7z", &output, password),
            ExtractError::NeedsPassword
        ) {
            return Err(ExtractError::NeedsPassword);
        }
    }
    if archive
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        && find_tool(&["unzip"]).is_some()
    {
        let mut cmd = tool_command("unzip");
        cmd.args(["-Z1"]);
        cmd.arg(archive);
        let output = run_tool(&mut cmd)?;
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            return Ok(text.lines().map(|line| line.to_string()).collect());
        }
    }
    Ok(Vec::new())
}

pub fn is_primary_archive(name: &str) -> bool {
    matches!(classify_name(name), Some(ArchiveRole::Primary { .. }))
}

/// Orden para una extracción pedida desde el NAS: la clave escrita, luego sin clave,
/// luego cada clave de la bóveda.
pub fn extract_with_preferred_password(
    archive: &Path,
    dest: &Path,
    preferred: Option<&str>,
    vault: &[String],
) -> Result<(), ExtractError> {
    extract_with_preferred_password_progress(archive, dest, preferred, vault, None, None)
}

pub fn extract_with_preferred_password_progress(
    archive: &Path,
    dest: &Path,
    preferred: Option<&str>,
    vault: &[String],
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExtractError> {
    let preferred = preferred.map(str::trim).filter(|value| !value.is_empty());
    let mut attempts: Vec<Option<String>> = Vec::new();
    if let Some(password) = preferred {
        attempts.push(Some(password.to_string()));
    }
    attempts.push(None);
    for password in vault {
        if preferred != Some(password.as_str()) {
            attempts.push(Some(password.clone()));
        }
    }
    extract_attempts(archive, dest, &attempts, progress, cancel)
}

pub fn extract_with_passwords(
    archive: &Path,
    dest: &Path,
    passwords: &[String],
) -> Result<(), ExtractError> {
    extract_with_passwords_progress(archive, dest, passwords, None, None)
}

pub fn extract_with_passwords_progress(
    archive: &Path,
    dest: &Path,
    passwords: &[String],
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExtractError> {
    let mut attempts: Vec<Option<String>> = vec![None];
    for password in passwords {
        attempts.push(Some(password.clone()));
    }
    extract_attempts(archive, dest, &attempts, progress, cancel)
}

fn extract_attempts(
    archive: &Path,
    dest: &Path,
    attempts: &[Option<String>],
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExtractError> {
    fs::create_dir_all(dest).map_err(|e| ExtractError::Message(e.to_string()))?;
    let mut saw_password_failure = false;
    let mut real_error: Option<ExtractError> = None;
    for password in attempts {
        if cancel_requested(cancel) {
            return Err(ExtractError::Canceled);
        }
        match try_extract(archive, dest, password.as_deref(), progress, cancel) {
            Ok(()) => {
                ensure_tree_inside(dest)?;
                return Ok(());
            }
            Err(ExtractError::NeedsPassword) => {
                saw_password_failure = true;
            }
            Err(ExtractError::Canceled) => return Err(ExtractError::Canceled),
            Err(err) => real_error = Some(err),
        }
    }
    if let Some(err) = real_error {
        Err(err)
    } else if saw_password_failure {
        Err(ExtractError::NeedsPassword)
    } else {
        Err(ExtractError::Message(
            "ninguna herramienta pudo descomprimir el archivo".into(),
        ))
    }
}

fn try_extract(
    archive: &Path,
    dest: &Path,
    password: Option<&str>,
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExtractError> {
    let listed = list_archive_entries(archive, password).unwrap_or_default();
    if !listed.is_empty() {
        validate_entry_names(dest, &listed)?;
    }
    let files_total = if listed.is_empty() {
        None
    } else {
        Some(listed.iter().filter(|name| !name.ends_with('/')).count() as u64)
    };

    let mut ran = false;
    let mut first_error: Option<ExtractError> = None;

    for tool in tool_order(archive) {
        let Some(path) = find_tool(&[tool]) else {
            continue;
        };
        ran = true;
        match run_extract_tool(tool, &path, archive, dest, password, files_total, progress, cancel) {
            Ok(()) => return Ok(()),
            Err(ExtractError::Canceled) => return Err(ExtractError::Canceled),
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }

    if !ran {
        return Err(ExtractError::NoTool);
    }
    Err(first_error.unwrap_or_else(|| {
        ExtractError::Message("ninguna herramienta pudo descomprimir el archivo".into())
    }))
}

fn cancel_requested(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

fn tool_order(archive: &Path) -> &'static [&'static str] {
    if is_rar_archive(archive) {
        &["unrar", "unar", "7z", "7zz"]
    } else if is_zip_archive(archive) {
        &["7z", "7zz", "unzip", "unar"]
    } else {
        &["7z", "7zz", "unar"]
    }
}

fn run_extract_tool(
    tool: &str,
    program: &str,
    archive: &Path,
    dest: &Path,
    password: Option<&str>,
    files_total: Option<u64>,
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExtractError> {
    let mut cmd = tool_command(program);
    match tool {
        "unrar" => {
            for arg in unrar_extract_args(archive, dest, password) {
                cmd.arg(arg);
            }
        }
        "unar" => {
            for arg in unar_extract_args(archive, dest, password) {
                cmd.arg(arg);
            }
        }
        "unzip" => {
            cmd.arg("-o");
            if let Some(password) = password {
                cmd.arg("-P");
                cmd.arg(password);
            }
            cmd.arg(archive);
            cmd.arg("-d");
            cmd.arg(dest);
        }
        _ => {
            for arg in seven_zip_extract_args(archive, dest, password) {
                cmd.arg(arg);
            }
        }
    }
    let output = run_tool_streaming(tool, &mut cmd, files_total, progress, cancel)?;
    if cancel_requested(cancel) {
        return Err(ExtractError::Canceled);
    }
    if output.status.success() {
        if let Some(progress) = progress {
            progress(ExtractLiveProgress {
                tool: tool_label(tool).to_string(),
                progress_percent: 100.0,
                current_file: None,
                files_extracted: files_total.unwrap_or(0),
                files_total,
                bytes_extracted: 0,
                bytes_total: None,
            });
        }
        Ok(())
    } else {
        Err(classify_tool_failure(tool, &output, password))
    }
}

fn tool_label(tool: &str) -> &str {
    if tool == "7zz" {
        "7z"
    } else {
        tool
    }
}

fn run_tool_streaming(
    tool: &str,
    cmd: &mut Command,
    files_total: Option<u64>,
    progress: Option<ProgressSink<'_>>,
    cancel: Option<&AtomicBool>,
) -> Result<Output, ExtractError> {
    let mut child = cmd
        .spawn()
        .map_err(|e| ExtractError::Message(e.to_string()))?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || read_pipe(stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        thread::spawn(move || read_pipe(stderr, tx));
    }
    drop(tx);

    let mut collected = Vec::new();
    let mut carry = String::new();
    let mut live = ExtractLiveProgress {
        tool: tool_label(tool).to_string(),
        files_total,
        ..ExtractLiveProgress::default()
    };
    let mut status: Option<ExitStatus> = None;
    let mut cancel_sent_at: Option<std::time::Instant> = None;
    loop {
        if cancel_requested(cancel) {
            if cancel_sent_at.is_none() {
                kill_pid(pid, libc::SIGTERM);
                cancel_sent_at = Some(std::time::Instant::now());
            } else if cancel_sent_at.is_some_and(|started| started.elapsed() > Duration::from_millis(400))
            {
                kill_pid(pid, libc::SIGKILL);
            }
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(chunk) => {
                collected.extend_from_slice(&chunk);
                carry.push_str(&String::from_utf8_lossy(&chunk));
                let pieces = split_progress_chunks(&carry);
                if let Some(last) = pieces.last() {
                    carry = last.clone();
                }
                for piece in pieces {
                    apply_progress_piece(tool, &piece, &mut live);
                }
                if let Some(progress) = progress {
                    progress(live.clone());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if status.is_none() {
                    status = child.try_wait().map_err(|e| ExtractError::Message(e.to_string()))?;
                }
                if status.is_some() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if status.is_none() {
            status = child.try_wait().map_err(|e| ExtractError::Message(e.to_string()))?;
        }
    }
    while let Ok(chunk) = rx.try_recv() {
        collected.extend_from_slice(&chunk);
        carry.push_str(&String::from_utf8_lossy(&chunk));
    }
    if !carry.is_empty() {
        apply_progress_piece(tool, &carry, &mut live);
        if let Some(progress) = progress {
            progress(live.clone());
        }
    }
    let status = match status {
        Some(status) => status,
        None => child
            .wait()
            .map_err(|e| ExtractError::Message(e.to_string()))?,
    };
    Ok(Output {
        status,
        stdout: collected,
        stderr: Vec::new(),
    })
}

fn read_pipe(mut pipe: impl Read, tx: mpsc::Sender<Vec<u8>>) {
    let mut buf = [0u8; 512];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

fn kill_pid(pid: u32, signal: i32) {
    unsafe {
        libc::kill(pid as i32, signal);
    }
}

fn split_progress_chunks(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' || ch == '\u{8}' {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    parts
}

fn apply_progress_piece(tool: &str, piece: &str, live: &mut ExtractLiveProgress) {
    let text = piece.trim();
    if text.is_empty() {
        return;
    }
    if let Some(percent) = parse_percent(text) {
        live.progress_percent = percent;
    }
    match tool {
        "unrar" | "7z" | "7zz" => {
            if let Some(name) = parse_tool_filename(tool, text) {
                let name = tidy_current_file(name);
                if live.current_file.as_deref() != Some(name.as_str()) {
                    live.files_extracted = live.files_extracted.saturating_add(1);
                }
                live.current_file = Some(name);
            }
        }
        "unzip" => {
            if let Some(name) = parse_unzip_filename(text) {
                if live.current_file.as_deref() != Some(name.as_str()) {
                    live.files_extracted = live.files_extracted.saturating_add(1);
                }
                live.current_file = Some(name);
            }
        }
        "unar" => {
            if let Some(name) = parse_unar_filename(text) {
                if live.current_file.as_deref() != Some(name.as_str()) {
                    live.files_extracted = live.files_extracted.saturating_add(1);
                }
                live.current_file = Some(name);
            }
        }
        _ => {}
    }
    if live.progress_percent <= 0.0 {
        if let (Some(total), extracted) = (live.files_total, live.files_extracted) {
            if total > 0 {
                live.progress_percent = ((extracted as f64 / total as f64) * 100.0).min(99.0);
            }
        }
    }
}

pub fn parse_percent(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut idx = 0;
    let mut found = None;
    while idx < bytes.len() {
        if bytes[idx].is_ascii_digit() {
            let start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            if idx < bytes.len() && bytes[idx] == b'%' {
                if let Ok(value) = text[start..idx].parse::<f64>() {
                    found = Some(value.clamp(0.0, 100.0));
                }
            }
        } else {
            idx += 1;
        }
    }
    found
}

pub fn parse_unrar_progress(text: &str) -> (Option<f64>, Option<String>) {
    (parse_percent(text), parse_tool_filename("unrar", text))
}

pub fn parse_7z_progress(text: &str) -> (Option<f64>, Option<String>) {
    (parse_percent(text), parse_tool_filename("7z", text))
}

fn parse_tool_filename(tool: &str, text: &str) -> Option<String> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if tool == "unrar" {
        let rest = trimmed
            .strip_prefix("Extracting")
            .or_else(|| trimmed.strip_prefix("Creating"))
            .or_else(|| trimmed.strip_prefix("extracting"))?;
        let rest = rest.trim();
        if rest.to_ascii_lowercase().starts_with("from ") {
            return None;
        }
        let name = rest
            .trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '%' || ch.is_whitespace())
            .trim();
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    } else if lower.starts_with("extracting") || trimmed.contains(" - ") {
        let name = trimmed
            .rsplit(" - ")
            .next()
            .unwrap_or(trimmed)
            .trim()
            .trim_start_matches(|ch: char| ch.is_ascii_digit() || ch == '%' || ch.is_whitespace())
            .trim();
        if name.is_empty() || name.ends_with('%') {
            None
        } else {
            Some(name.to_string())
        }
    } else {
        None
    }
}

fn tidy_current_file(name: String) -> String {
    let path = Path::new(name.trim());
    if path.is_absolute() {
        path.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(name.trim())
            .to_string()
    } else {
        name.trim().to_string()
    }
}

fn parse_unzip_filename(text: &str) -> Option<String> {
    let trimmed = text.trim();
    for prefix in ["inflating:", "extracting:", "creating:"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let name = rest.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn parse_unar_filename(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if let Some((name, _)) = trimmed.split_once("...") {
        let name = name.trim();
        if !name.is_empty() && !name.to_ascii_lowercase().starts_with("extracting") {
            return Some(name.to_string());
        }
    }
    None
}

/// Argumentos de `unrar` para pruebas y para la extracción real.
pub fn unrar_extract_args(archive: &Path, dest: &Path, password: Option<&str>) -> Vec<OsString> {
    vec![
        OsString::from("x"),
        unrar_password_arg(password),
        OsString::from("-y"),
        OsString::from("-o+"),
        archive.as_os_str().to_os_string(),
        dest_with_slash(dest),
    ]
}

pub fn seven_zip_extract_args(archive: &Path, dest: &Path, password: Option<&str>) -> Vec<OsString> {
    vec![
        OsString::from("x"),
        OsString::from("-bsp1"),
        seven_zip_password_arg(password),
        OsString::from("-y"),
        OsString::from(format!("-o{}", dest.display())),
        archive.as_os_str().to_os_string(),
    ]
}

pub fn unar_extract_args(archive: &Path, dest: &Path, password: Option<&str>) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("-f"),
        OsString::from("-o"),
        dest.as_os_str().to_os_string(),
    ];
    if let Some(password) = password {
        args.push(OsString::from("-p"));
        args.push(OsString::from(password));
    }
    args.push(archive.as_os_str().to_os_string());
    args
}

fn unrar_password_arg(password: Option<&str>) -> OsString {
    match password {
        Some(password) => OsString::from(format!("-p{password}")),
        None => OsString::from("-p-"),
    }
}

fn seven_zip_password_arg(password: Option<&str>) -> OsString {
    match password {
        Some(password) => OsString::from(format!("-p{password}")),
        None => OsString::from("-p"),
    }
}

fn dest_with_slash(dest: &Path) -> OsString {
    let mut value = dest.as_os_str().to_os_string();
    if !dest.as_os_str().to_string_lossy().ends_with('/') {
        value.push("/");
    }
    value
}

fn tool_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn run_tool(cmd: &mut Command) -> Result<Output, ExtractError> {
    cmd.output()
        .map_err(|e| ExtractError::Message(e.to_string()))
}

fn classify_tool_failure(tool: &str, output: &Output, password: Option<&str>) -> ExtractError {
    let text = tool_text(output);
    let lower = text.to_ascii_lowercase();
    if tool == "unrar" && output.status.code() == Some(11) {
        return ExtractError::NeedsPassword;
    }
    if looks_like_password_error(&lower) {
        return ExtractError::NeedsPassword;
    }
    if looks_like_missing_volume(&lower) {
        return ExtractError::Message(
            "Falta una parte del archivo comprimido. Copia todos los volúmenes junto al .part1.rar."
                .into(),
        );
    }
    if lower.contains("no space left") || lower.contains("disk full") || lower.contains("write error")
    {
        return ExtractError::Message("No hay espacio suficiente en el disco para descomprimir.".into());
    }
    if lower.contains("permission denied") || lower.contains("access denied") {
        return ExtractError::Message("Permiso denegado al descomprimir el archivo.".into());
    }
    if lower.contains("cannot open the file as archive")
        || lower.contains("is not rar archive")
        || lower.contains("unsupported method")
        || lower.contains("cannot open the file as [rar]")
    {
        return ExtractError::Message(format!(
            "{tool} no pudo abrir este archivo. Para RAR hace falta unrar o un 7z con soporte RAR."
        ));
    }
    let detail = redact_secret(&useful_tool_line(&text), password);
    if detail.is_empty() {
        ExtractError::Message(format!("{tool} no pudo descomprimir el archivo."))
    } else {
        ExtractError::Message(detail)
    }
}

fn looks_like_password_error(lower: &str) -> bool {
    lower.contains("wrong password")
        || lower.contains("incorrect password")
        || lower.contains("password is incorrect")
        || lower.contains("the specified password")
        || lower.contains("cannot open encrypted")
        || lower.contains("can not open encrypted")
        || lower.contains("encrypted archive")
        || lower.contains("enter password")
        || lower.contains("checksum error in the encrypted")
        || lower.contains("contraseña incorrecta")
        || (lower.contains("password") && lower.contains("incorrect"))
}

fn looks_like_missing_volume(lower: &str) -> bool {
    lower.contains("cannot find volume")
        || lower.contains("missing volume")
        || lower.contains("unexpected end of archive")
        || lower.contains("need next volume")
        || lower.contains("insert disk")
}

fn tool_text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn useful_tool_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            !line.is_empty()
                && !lower.starts_with("unrar ")
                && !lower.starts_with("7-zip")
                && !lower.starts_with("extracting")
                && !lower.starts_with("creating")
        })
        .last()
        .unwrap_or("")
        .to_string()
}

fn redact_secret(text: &str, password: Option<&str>) -> String {
    match password {
        Some(password) if !password.is_empty() => text.replace(password, "••••"),
        _ => text.to_string(),
    }
}

fn is_rar_archive(archive: &Path) -> bool {
    archive
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                classify_name(name),
                Some(
                    ArchiveRole::Primary {
                        kind: ArchiveKind::Rar,
                        ..
                    } | ArchiveRole::Secondary { .. }
                )
            ) && (name.to_ascii_lowercase().contains(".rar")
                || name.to_ascii_lowercase().rsplit('.').next().is_some_and(|ext| {
                    ext.len() == 3 && ext.starts_with('r')
                }))
        })
}

fn is_zip_archive(archive: &Path) -> bool {
    archive
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".zip"))
}

fn find_tool(names: &[&str]) -> Option<String> {
    if let Some(dir) = std::env::var_os("OPENLIST_EXTRACT_TOOLS") {
        for name in names {
            let candidate = PathBuf::from(&dir).join(name);
            if candidate.is_file() {
                return Some(candidate.display().to_string());
            }
        }
        return None;
    }
    let path = std::env::var_os("PATH")?;
    for name in names {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate.display().to_string());
            }
        }
    }
    None
}

fn belongs_to_set(name: &str, set_key: &str, kind: ArchiveKind) -> bool {
    match classify_name(name) {
        Some(ArchiveRole::Primary {
            kind: found,
            set_key: key,
        }) => found == kind && key == set_key,
        Some(ArchiveRole::Secondary { set_key: key }) => key == set_key,
        None => false,
    }
}

fn same_set(name: &str, primary: &Path) -> bool {
    let Some(primary_name) = primary.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    match (classify_name(name), classify_name(primary_name)) {
        (
            Some(
                ArchiveRole::Primary { set_key: left, .. }
                | ArchiveRole::Secondary { set_key: left },
            ),
            Some(
                ArchiveRole::Primary { set_key: right, .. }
                | ArchiveRole::Secondary { set_key: right },
            ),
        ) => left == right,
        _ => false,
    }
}

fn rar_part(lower: &str) -> Option<(String, u32)> {
    let marker = ".part";
    let idx = lower.rfind(marker)?;
    if !lower.ends_with(".rar") {
        return None;
    }
    let base = &lower[..idx];
    let number = &lower[idx + marker.len()..lower.len() - 4];
    if base.is_empty() || number.is_empty() || !number.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let part = number.parse().ok()?;
    Some((base.to_string(), part))
}

fn is_rar_volume_ext(lower: &str) -> bool {
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    ext.len() == 3 && ext.starts_with('r') && ext[1..].chars().all(|ch| ch.is_ascii_digit())
}

fn rar_volume_set_key(lower: &str) -> String {
    let stem = lower
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(lower);
    format!("{stem}.rar")
}

fn numbered_zip_part(lower: &str) -> bool {
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    ext.len() == 3 && ext.starts_with('z') && ext[1..].chars().all(|ch| ch.is_ascii_digit())
}

fn zip_set_key(lower: &str) -> String {
    let stem = lower
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(lower);
    format!("{stem}.zip")
}

fn strip_suffix_ci<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    value.strip_suffix(suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn detecta_partes_rar_y_no_trata_secundarias_como_principales() {
        assert!(matches!(
            classify_name("obra.part1.rar"),
            Some(ArchiveRole::Primary { .. })
        ));
        assert!(matches!(
            classify_name("obra.part01.rar"),
            Some(ArchiveRole::Primary { .. })
        ));
        assert!(matches!(
            classify_name("obra.part2.rar"),
            Some(ArchiveRole::Secondary { .. })
        ));
        assert!(matches!(
            classify_name("obra.r00"),
            Some(ArchiveRole::Secondary { .. })
        ));
        assert!(matches!(
            classify_name("obra.rar"),
            Some(ArchiveRole::Primary {
                kind: ArchiveKind::Rar,
                ..
            })
        ));
        assert_eq!(
            archive_folder_name(Path::new("/tmp/obra.part1.rar")),
            "obra"
        );
    }

    #[test]
    fn rechaza_zip_slip() {
        let root = Path::new("/tmp/destino");
        assert!(safe_join(root, "ok/archivo.txt").is_ok());
        assert!(safe_join(root, "../fuera.txt").is_err());
        assert!(safe_join(root, "/etc/passwd").is_err());
        assert!(validate_entry_names(root, &["../../etc/passwd".into()]).is_err());
    }

    #[test]
    fn argumentos_unrar_llevan_clave_y_barra_final() {
        let archive = Path::new("/nas/obra.part1.rar");
        let dest = Path::new("/nas/salida");
        let plain = unrar_extract_args(archive, dest, None);
        assert_eq!(plain[1], "-p-");
        assert_eq!(plain[5], "/nas/salida/");
        let locked = unrar_extract_args(archive, dest, Some("clave con espacio"));
        assert_eq!(locked[1], "-pclave con espacio");
        let seven = seven_zip_extract_args(Path::new("/nas/a.zip"), dest, Some("secreto"));
        assert_eq!(seven[0], "x");
        assert_eq!(seven[1], "-bsp1");
        assert_eq!(seven[2], "-psecreto");
        assert_eq!(seven[3], "-y");
        assert_eq!(seven[4], "-o/nas/salida");
        let seven_plain = seven_zip_extract_args(Path::new("/nas/a.zip"), dest, None);
        assert_eq!(seven_plain[2], "-p");
        let unar = unar_extract_args(Path::new("/nas/a.rar"), dest, Some("clave rara"));
        assert_eq!(unar[0], "-f");
        assert_eq!(unar[1], "-o");
        assert_eq!(unar[3], "-p");
        assert_eq!(unar[4], "clave rara");
    }

    #[test]
    fn rar_prueba_unrar_antes_que_7z() {
        assert_eq!(tool_order(Path::new("obra.part1.rar"))[0], "unrar");
        assert_eq!(tool_order(Path::new("obra.part01.rar"))[0], "unrar");
        assert_eq!(tool_order(Path::new("obra.rar"))[0], "unrar");
        assert_ne!(tool_order(Path::new("obra.zip"))[0], "unrar");
    }

    #[test]
    fn espera_si_falta_una_parte() {
        let dir = tempdir().unwrap();
        let part1 = dir.path().join("pack.part1.rar");
        fs::write(&part1, b"parte").unwrap();
        assert!(waiting_for_parts(
            &part1,
            &["pack.part1.rar".into(), "pack.part2.rar".into()]
        ));
        fs::write(dir.path().join("pack.part2.rar"), b"parte").unwrap();
        assert!(!waiting_for_parts(
            &part1,
            &["pack.part1.rar".into(), "pack.part2.rar".into()]
        ));
    }

    #[test]
    fn parsea_progreso_unrar_con_retorno_y_porcentaje() {
        let sample = "Extracting  carpeta/hola.txt\u{8}\u{8}  42%\rExtracting  carpeta/otro.txt  87%";
        let chunks = split_progress_chunks(sample);
        let mut live = ExtractLiveProgress::default();
        for chunk in chunks {
            apply_progress_piece("unrar", &chunk, &mut live);
        }
        assert_eq!(live.progress_percent, 87.0);
        assert_eq!(live.current_file.as_deref(), Some("carpeta/otro.txt"));
        let (percent, name) = parse_unrar_progress("Extracting  video.mkv  15%");
        assert_eq!(percent, Some(15.0));
        assert_eq!(name.as_deref(), Some("video.mkv"));
        let real = "Extracting  /nas/salida/blob.bin                      \u{8}\u{8}\u{8}\u{8}  2%\u{8}\u{8}\u{8}\u{8} 42%\u{8}\u{8}\u{8}\u{8}100%";
        let mut live = ExtractLiveProgress::default();
        for chunk in split_progress_chunks(real) {
            apply_progress_piece("unrar", &chunk, &mut live);
        }
        assert_eq!(live.progress_percent, 100.0);
        assert_eq!(live.current_file.as_deref(), Some("blob.bin"));
        let (percent, name) = parse_unrar_progress("Extracting from /nas/lento-a.rar");
        assert_eq!(percent, None);
        assert_eq!(name, None);
    }

    #[test]
    fn parsea_progreso_7z_con_bsp1() {
        let (percent, name) = parse_7z_progress(" 42% 3 - docs/leeme.txt");
        assert_eq!(percent, Some(42.0));
        assert_eq!(name.as_deref(), Some("docs/leeme.txt"));
        let mut live = ExtractLiveProgress::default();
        apply_progress_piece("7z", "  7%", &mut live);
        apply_progress_piece("7z", " 63% 2 - fotos/a.jpg", &mut live);
        assert_eq!(live.progress_percent, 63.0);
        assert_eq!(live.current_file.as_deref(), Some("fotos/a.jpg"));
        let real = "  0%\u{8}\u{8}\u{8}\u{8}    \u{8}\u{8}\u{8}\u{8} 28% - big.bin\u{8}\u{8}\u{8}\u{8} 73% - big.bin";
        let mut live = ExtractLiveProgress::default();
        for chunk in split_progress_chunks(real) {
            apply_progress_piece("7z", &chunk, &mut live);
        }
        assert_eq!(live.progress_percent, 73.0);
        assert_eq!(live.current_file.as_deref(), Some("big.bin"));
    }
}
