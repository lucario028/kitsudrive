//! Actualizador desde GitHub Releases: descarga el binario precompilado, verifica SHA-256 y lo instala.

use flate2::read::GzDecoder;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const GITHUB_REPO: &str = "lucario028/kitsudrive";
pub const ASSET_GZ: &str = "openlist-descargas-linux-x86_64.gz";
pub const ASSET_SUMS: &str = "SHA256SUMS.txt";
pub const USER_AGENT_VALUE: &str = "kitsuDrive-Updater";

static APPLYING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub current_commit: String,
    pub current_version: String,
    pub build_date: String,
    pub latest_tag: String,
    pub latest_commit: String,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: String,
    pub update_available: bool,
    pub asset_url: String,
    pub sha256_url: String,
    pub can_update_now: bool,
    pub busy_reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct LatestRelease {
    pub tag: String,
    pub commit: String,
    pub name: String,
    pub notes: String,
    pub published_at: String,
    pub asset_url: String,
    pub sha256_url: String,
}

pub fn current_commit() -> String {
    option_env!("KITSUDRIVE_COMMIT")
        .unwrap_or("unknown")
        .trim()
        .to_string()
}

pub fn current_version() -> String {
    option_env!("KITSUDRIVE_VERSION")
        .or(option_env!("CARGO_PKG_VERSION"))
        .unwrap_or("1.0.0")
        .trim()
        .to_string()
}

pub fn build_date() -> String {
    option_env!("KITSUDRIVE_BUILD_DATE")
        .unwrap_or("")
        .trim()
        .to_string()
}

pub fn short_commit(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() > 7 {
        trimmed.chars().take(7).collect()
    } else {
        trimmed.to_string()
    }
}

pub fn commits_match(current: &str, latest: &str) -> bool {
    let a = current.trim().to_ascii_lowercase();
    let b = latest.trim().to_ascii_lowercase();
    if a.is_empty() || b.is_empty() || a == "unknown" || b == "unknown" {
        return false;
    }
    a == b || a.starts_with(&b) || b.starts_with(&a)
}

pub fn github_api_base() -> String {
    std::env::var("KITSUDRIVE_GITHUB_API")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://api.github.com".into())
}

pub fn github_repo() -> String {
    std::env::var("KITSUDRIVE_GITHUB_REPO")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| GITHUB_REPO.into())
}

pub fn update_dir() -> PathBuf {
    std::env::var("KITSUDRIVE_UPDATE_DIR")
        .ok()
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("/tmp/kitsudrive-update"))
}

pub fn target_exe() -> io::Result<PathBuf> {
    if let Ok(value) = std::env::var("KITSUDRIVE_UPDATE_TARGET") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    std::env::current_exe()
}

pub fn should_restart() -> bool {
    match std::env::var("KITSUDRIVE_UPDATE_RESTART") {
        Ok(value) => {
            let lower = value.trim().to_ascii_lowercase();
            !(lower == "0" || lower == "false" || lower == "no")
        }
        Err(_) => true,
    }
}

pub fn busy_reason(extracting: bool, transferring: bool) -> Option<String> {
    if extracting {
        return Some(
            "Hay una descompresión en curso. Espera a que termine para actualizar.".into(),
        );
    }
    if transferring {
        return Some("Hay una descarga o copia activa. Espera a que termine para actualizar.".into());
    }
    None
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(USER_AGENT_VALUE)
        .build()
        .map_err(|err| format!("No se pudo crear el cliente HTTP: {err}"))
}

fn github_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers
}

pub async fn fetch_latest_release() -> Result<LatestRelease, String> {
    let client = http_client()?;
    let url = format!(
        "{}/repos/{}/releases/latest",
        github_api_base(),
        github_repo()
    );
    let response = client
        .get(&url)
        .headers(github_headers())
        .send()
        .await
        .map_err(|err| format!("No se pudo consultar GitHub Releases: {err}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|err| format!("GitHub Releases devolvió una respuesta ilegible: {err}"))?;
    if status.as_u16() == 404 {
        return Err("Todavía no hay una Release publicada en GitHub.".into());
    }
    if !status.is_success() {
        return Err(format!(
            "GitHub Releases respondió {}: {}",
            status.as_u16(),
            body.chars().take(180).collect::<String>()
        ));
    }
    let json: Value = serde_json::from_str(&body)
        .map_err(|err| format!("GitHub Releases devolvió JSON inválido: {err}"))?;
    parse_release(&json)
}

pub fn parse_release(json: &Value) -> Result<LatestRelease, String> {
    let tag = json
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let name = json
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let notes = json
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let published_at = json
        .get("published_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let target = json
        .get("target_commitish")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let commit = extract_commit(&notes, &tag, &name, &target);
    let assets = json
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut asset_url = String::new();
    let mut sha256_url = String::new();
    for asset in assets {
        let asset_name = asset.get("name").and_then(Value::as_str).unwrap_or("");
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .or_else(|| asset.get("url").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        if asset_name == ASSET_GZ {
            asset_url = url;
        } else if asset_name == ASSET_SUMS {
            sha256_url = url;
        }
    }
    if tag.is_empty() {
        return Err("La Release de GitHub no tiene etiqueta.".into());
    }
    if asset_url.is_empty() {
        return Err(format!(
            "La Release {tag} no incluye {ASSET_GZ}."
        ));
    }
    if sha256_url.is_empty() {
        return Err(format!("La Release {tag} no incluye {ASSET_SUMS}."));
    }
    Ok(LatestRelease {
        tag,
        commit,
        name: if name.is_empty() {
            json.get("tag_name")
                .and_then(Value::as_str)
                .unwrap_or("kitsuDrive")
                .to_string()
        } else {
            name
        },
        notes,
        published_at,
        asset_url,
        sha256_url,
    })
}

pub fn extract_commit(notes: &str, tag: &str, name: &str, target: &str) -> String {
    for line in notes.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("commit:") {
            let value = rest.trim();
            if looks_like_sha(value) {
                return value.to_string();
            }
        }
    }
    if looks_like_sha(target) {
        return target.to_string();
    }
    for source in [tag, name] {
        if let Some((_, suffix)) = source.rsplit_once('-') {
            if looks_like_sha(suffix) {
                return suffix.to_string();
            }
        }
        if let Some(sha) = sha_from_label(source) {
            return sha;
        }
    }
    String::new()
}

fn looks_like_sha(value: &str) -> bool {
    let trimmed = value.trim();
    if !(7..=40).contains(&trimmed.len()) || !trimmed.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return false;
    }
    if trimmed.len() == 8 && trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    true
}

fn sha_from_label(value: &str) -> Option<String> {
    value
        .split(|ch: char| !ch.is_ascii_hexdigit())
        .filter(|part| looks_like_sha(part))
        .max_by_key(|part| part.len())
        .map(|part| part.to_string())
}

pub async fn check_for_update(busy: Option<String>) -> UpdateCheck {
    let current = current_commit();
    let mut check = UpdateCheck {
        current_commit: current.clone(),
        current_version: current_version(),
        build_date: build_date(),
        latest_tag: String::new(),
        latest_commit: String::new(),
        release_name: String::new(),
        release_notes: String::new(),
        published_at: String::new(),
        update_available: false,
        asset_url: String::new(),
        sha256_url: String::new(),
        can_update_now: false,
        busy_reason: busy.clone().unwrap_or_default(),
        error: String::new(),
    };
    match fetch_latest_release().await {
        Ok(latest) => {
            check.latest_tag = latest.tag;
            check.latest_commit = latest.commit.clone();
            check.release_name = latest.name;
            check.release_notes = latest.notes;
            check.published_at = latest.published_at;
            check.asset_url = latest.asset_url;
            check.sha256_url = latest.sha256_url;
            check.update_available = if latest.commit.is_empty() {
                true
            } else {
                !commits_match(&current, &latest.commit)
            };
            check.can_update_now = check.update_available && busy.is_none();
        }
        Err(err) => {
            check.error = err;
        }
    }
    check
}

pub async fn apply_update() -> Result<String, String> {
    if APPLYING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Ya hay una actualización en curso.".into());
    }
    let result = apply_update_inner().await;
    APPLYING.store(false, Ordering::SeqCst);
    result
}

async fn apply_update_inner() -> Result<String, String> {
    let latest = fetch_latest_release().await?;
    let dir = update_dir();
    fs::create_dir_all(&dir).map_err(|err| format!("No se pudo crear {}: {err}", dir.display()))?;
    let gz_path = dir.join(ASSET_GZ);
    let sums_path = dir.join(ASSET_SUMS);
    let new_path = dir.join("openlist-descargas.new");
    download_file(&latest.sha256_url, &sums_path).await?;
    download_file(&latest.asset_url, &gz_path).await?;
    let sums = fs::read_to_string(&sums_path)
        .map_err(|err| format!("No se pudo leer {ASSET_SUMS}: {err}"))?;
    let expected = checksum_for(&sums, ASSET_GZ).ok_or_else(|| {
        format!("{ASSET_SUMS} no incluye el SHA-256 de {ASSET_GZ}.")
    })?;
    let actual = sha256_file(&gz_path).map_err(|err| format!("No se pudo calcular el SHA-256: {err}"))?;
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&gz_path);
        return Err(format!(
            "El SHA-256 no coincide. Esperado {expected}, obtenido {actual}. Se abortó la actualización."
        ));
    }
    decompress_gzip(&gz_path, &new_path)?;
    fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("No se pudo marcar el binario como ejecutable: {err}"))?;
    verify_elf_x86_64(&new_path)?;
    if let Some(expected_bin) = checksum_for(&sums, "openlist-descargas-linux-x86_64") {
        let actual_bin =
            sha256_file(&new_path).map_err(|err| format!("No se pudo verificar el binario: {err}"))?;
        if !actual_bin.eq_ignore_ascii_case(&expected_bin) {
            let _ = fs::remove_file(&new_path);
            return Err(
                "El SHA-256 del binario descomprimido no coincide. Se abortó la actualización."
                    .into(),
            );
        }
    }
    let exe = target_exe().map_err(|err| format!("No se pudo localizar el ejecutable actual: {err}"))?;
    install_binary(&new_path, &exe)?;
    if should_restart() {
        spawn_restart_helper()?;
    }
    Ok(latest.tag)
}

async fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let client = http_client()?;
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
    headers.insert(ACCEPT, HeaderValue::from_static("application/octet-stream"));
    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|err| format!("No se pudo descargar {url}: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "La descarga de {url} respondió {}",
            response.status().as_u16()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|err| format!("No se pudo leer la descarga: {err}"))?;
    fs::write(dest, &bytes).map_err(|err| format!("No se pudo guardar {}: {err}", dest.display()))?;
    Ok(())
}

pub fn checksum_for(sums: &str, filename: &str) -> Option<String> {
    for line in sums.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let name = parts.next().unwrap_or("").trim_start_matches('*');
        let base = Path::new(name)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(name);
        if base == filename && hash.len() == 64 && hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn decompress_gzip(src: &Path, dest: &Path) -> Result<(), String> {
    let input = File::open(src).map_err(|err| format!("No se pudo abrir {}: {err}", src.display()))?;
    let mut decoder = GzDecoder::new(input);
    let mut output = File::create(dest)
        .map_err(|err| format!("No se pudo crear {}: {err}", dest.display()))?;
    io::copy(&mut decoder, &mut output)
        .map_err(|err| format!("No se pudo descomprimir el binario: {err}"))?;
    output
        .flush()
        .map_err(|err| format!("No se pudo guardar el binario descomprimido: {err}"))?;
    Ok(())
}

pub fn verify_elf_x86_64(path: &Path) -> Result<(), String> {
    let mut file = File::open(path)
        .map_err(|err| format!("No se pudo abrir el binario descargado: {err}"))?;
    let mut header = [0u8; 20];
    file.read_exact(&mut header)
        .map_err(|_| "El archivo descargado no es un binario ELF válido.".to_string())?;
    if &header[0..4] != b"\x7fELF" {
        return Err("El archivo descargado no es un ejecutable ELF.".into());
    }
    if header[4] != 2 {
        return Err("El binario descargado no es ELF de 64 bits.".into());
    }
    if header[5] != 1 {
        return Err("El binario descargado no es little-endian.".into());
    }
    let machine = u16::from_le_bytes([header[18], header[19]]);
    if machine != 0x3E {
        return Err("El binario descargado no es x86_64.".into());
    }
    Ok(())
}

pub fn install_binary(new_path: &Path, exe: &Path) -> Result<(), String> {
    let backup = PathBuf::from(format!("{}.bak-prev", exe.display()));
    if exe.exists() {
        fs::copy(exe, &backup).map_err(|err| {
            format!(
                "No se pudo respaldar el binario actual en {}: {err}",
                backup.display()
            )
        })?;
    }
    let staged = exe.with_file_name(format!(
        "{}.new",
        exe.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("openlist-descargas")
    ));
    if let Err(err) = fs::rename(new_path, &staged) {
        fs::copy(new_path, &staged).map_err(|copy_err| {
            format!(
                "No se pudo copiar el binario nuevo junto al ejecutable ({err}; {copy_err})"
            )
        })?;
        let _ = fs::remove_file(new_path);
    }
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).map_err(|err| {
        format!("No se pudo marcar el binario instalado como ejecutable: {err}")
    })?;
    if let Err(err) = fs::rename(&staged, exe) {
        fs::copy(&staged, exe).map_err(|copy_err| {
            format!("No se pudo reemplazar el ejecutable ({err}; {copy_err})")
        })?;
        let _ = fs::remove_file(&staged);
    }
    Ok(())
}

pub fn spawn_restart_helper() -> Result<(), String> {
    let script = "sleep 1 && systemctl restart openlist-descargas.service";
    let systemd = Command::new("systemd-run")
        .args([
            "--quiet",
            "--collect",
            "/bin/sh",
            "-c",
            script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if matches!(systemd, Ok(status) if status.success()) {
        return Ok(());
    }
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("No se pudo programar el reinicio del servicio: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn compara_commits_cortos_y_largos() {
        assert!(commits_match("dd91da5", "dd91da5abcdef"));
        assert!(commits_match("DD91DA5ABCDEF", "dd91da5"));
        assert!(!commits_match("unknown", "dd91da5"));
        assert!(!commits_match("aaaaaaa", "bbbbbbb"));
    }

    #[test]
    fn lee_sha256_del_archivo_de_sumas() {
        let sums = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  openlist-descargas-linux-x86_64.gz
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  openlist-descargas-linux-x86_64
";
        assert_eq!(
            checksum_for(sums, ASSET_GZ).as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            checksum_for(sums, "openlist-descargas-linux-x86_64").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
    }

    #[test]
    fn extrae_commit_de_notas_etiqueta_y_nombre() {
        assert_eq!(
            extract_commit("commit: abcdef1234567890\n\n- cambio", "latest", "kitsuDrive", "main"),
            "abcdef1234567890"
        );
        assert_eq!(
            extract_commit("", "v20261229-dd91da5", "kitsuDrive", "main"),
            "dd91da5"
        );
    }

    #[test]
    fn verifica_elf_x86_64_y_rechaza_basura() {
        let dir = tempfile_dir();
        let good = dir.join("good");
        let bad = dir.join("bad");
        fs::write(&good, sample_elf()).unwrap();
        fs::write(&bad, b"not-an-elf-binary-at-all").unwrap();
        verify_elf_x86_64(&good).unwrap();
        assert!(verify_elf_x86_64(&bad).is_err());
    }

    #[test]
    fn descomprime_gzip_y_calcula_sha256() {
        let dir = tempfile_dir();
        let raw = dir.join("raw");
        let gz = dir.join("raw.gz");
        let out = dir.join("out");
        fs::write(&raw, sample_elf()).unwrap();
        let mut encoder = GzEncoder::new(File::create(&gz).unwrap(), Compression::default());
        encoder.write_all(&sample_elf()).unwrap();
        encoder.finish().unwrap();
        decompress_gzip(&gz, &out).unwrap();
        assert_eq!(fs::read(&out).unwrap(), sample_elf());
        assert_eq!(sha256_file(&raw).unwrap(), sha256_file(&out).unwrap());
    }

    #[test]
    fn instala_binario_con_respaldo() {
        let dir = tempfile_dir();
        let exe = dir.join("openlist-descargas");
        let new_path = dir.join("openlist-descargas.new");
        fs::write(&exe, b"old-binary").unwrap();
        fs::write(&new_path, sample_elf()).unwrap();
        install_binary(&new_path, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), sample_elf());
        assert_eq!(
            fs::read(format!("{}.bak-prev", exe.display())).unwrap(),
            b"old-binary"
        );
        let mode = fs::metadata(&exe).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    fn sample_elf() -> Vec<u8> {
        let mut header = vec![0u8; 64];
        header[0..4].copy_from_slice(b"\x7fELF");
        header[4] = 2;
        header[5] = 1;
        header[18] = 0x3E;
        header[19] = 0x00;
        header
    }

    fn tempfile_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kitsudrive-updater-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
