//! Gestión de discos locales del NAS: dispositivo, SMART, standby y desmontaje seguro.

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TELEMETRY_TTL: Duration = Duration::from_secs(25);

#[derive(Clone)]
struct CachedTelemetry {
    at: Instant,
    power_state: String,
    temperature_c: Option<i64>,
}

fn telemetry_cache() -> &'static Mutex<HashMap<String, CachedTelemetry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedTelemetry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn telemetry_refreshing() -> &'static Mutex<HashSet<String>> {
    static REFRESHING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    REFRESHING.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Clone, Debug)]
struct SleepEntry {
    since: i64,
    io_baseline: (u64, u64),
}

fn sleeping_disks() -> &'static RwLock<HashMap<String, SleepEntry>> {
    static SLEEPING: OnceLock<RwLock<HashMap<String, SleepEntry>>> = OnceLock::new();
    SLEEPING.get_or_init(|| RwLock::new(HashMap::new()))
}

fn drive_space_cache() -> &'static Mutex<HashMap<String, (u64, u64, u64)>> {
    static SPACE: OnceLock<Mutex<HashMap<String, (u64, u64, u64)>>> = OnceLock::new();
    SPACE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

fn canonical_block_device(device: &str) -> String {
    let raw = device.trim();
    if raw.is_empty() {
        return String::new();
    }
    let path = if raw.starts_with("/dev/") {
        PathBuf::from(raw)
    } else {
        PathBuf::from(format!("/dev/{raw}"))
    };
    fs::canonicalize(&path)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn block_kname(device: &str) -> String {
    canonical_block_device(device)
        .trim_start_matches("/dev/")
        .to_string()
}

/// Lee `(reads_completed, writes_completed)` desde sysfs. No abre el disco.
pub fn parse_block_io_stat(text: &str) -> Option<(u64, u64)> {
    let mut fields = text.split_whitespace();
    let reads = fields.next()?.parse().ok()?;
    for _ in 0..3 {
        fields.next()?;
    }
    let writes = fields.next()?.parse().ok()?;
    Some((reads, writes))
}

fn read_block_io(device: &str) -> Option<(u64, u64)> {
    let kname = block_kname(device);
    if kname.is_empty() || kname.contains('/') {
        return None;
    }
    let text = fs::read_to_string(format!("/sys/block/{kname}/stat")).ok()?;
    parse_block_io_stat(&text)
}

/// Contadores de E/S del disco completo: sectores leídos, escritos y `io_ticks`.
/// Solo lee sysfs; no abre el dispositivo ni despierta un disco en reposo.
pub fn read_block_io_counters(device: &str) -> Option<(u64, u64, u64)> {
    let disk = parent_disk(device);
    let kname = disk.trim_start_matches("/dev/");
    if kname.is_empty() || kname.contains('/') {
        return None;
    }
    let text = fs::read_to_string(format!("/sys/block/{kname}/stat")).ok()?;
    parse_block_io_counters(&text)
}

pub fn parse_block_io_counters(text: &str) -> Option<(u64, u64, u64)> {
    let fields = text.split_whitespace().collect::<Vec<_>>();
    let read_sectors = fields.get(2)?.parse().ok()?;
    let write_sectors = fields.get(6)?.parse().ok()?;
    let io_ticks = fields.get(9)?.parse().ok()?;
    Some((read_sectors, write_sectors, io_ticks))
}

pub fn sleep_io_advanced(baseline: (u64, u64), current: (u64, u64), elapsed_secs: i64) -> bool {
    elapsed_secs >= 3 && (current.0 > baseline.0.saturating_add(2) || current.1 > baseline.1.saturating_add(2))
}

fn clear_sleeping(device: &str) {
    let key = canonical_block_device(device);
    if let Ok(mut map) = sleeping_disks().write() {
        map.remove(&key);
        map.remove(device);
    }
}

fn mark_sleeping(device: &str, io_baseline: (u64, u64)) {
    let key = canonical_block_device(device);
    if key.is_empty() {
        return;
    }
    if let Ok(mut map) = sleeping_disks().write() {
        map.insert(
            key,
            SleepEntry {
                since: unix_now(),
                io_baseline,
            },
        );
    }
}

/// Si el disco sigue en el mapa de reposo, devuelve la entrada.
/// Si sysfs muestra E/S nueva tras unos segundos, lo da por despierto.
fn sleeping_entry(device: &str) -> Option<SleepEntry> {
    let key = canonical_block_device(device);
    let entry = sleeping_disks()
        .read()
        .ok()
        .and_then(|map| map.get(&key).cloned().or_else(|| map.get(device).cloned()))?;
    let current = read_block_io(&key).unwrap_or(entry.io_baseline);
    if sleep_io_advanced(entry.io_baseline, current, unix_now().saturating_sub(entry.since)) {
        clear_sleeping(&key);
        invalidate_drive_telemetry(&key);
        return None;
    }
    Some(entry)
}

pub fn device_is_sleeping(device: &str) -> bool {
    sleeping_entry(device).is_some()
}

/// `true` si el disco está en reposo. Usa el mapa de sueño, la caché y `hdparm -C`.
/// No abre el sistema de archivos ni llama a `smartctl`.
pub fn device_reports_standby(device: &str) -> bool {
    if device.is_empty() || !device.starts_with("/dev/") {
        return false;
    }
    if device_is_sleeping(device) {
        return true;
    }
    if let Some(hit) = cached_telemetry(device) {
        if hit.power_state == "standby" {
            return true;
        }
        if hit.power_state == "active" && hit.at.elapsed() < TELEMETRY_TTL {
            return false;
        }
    }
    read_power_state(device) == "standby"
}

pub fn drive_is_sleeping(nas_root: &Path, name: &str) -> bool {
    mapped_drive_device(nas_root, name)
        .map(|device| device_is_sleeping(&device))
        .unwrap_or(false)
}

pub fn remember_drive_space(name: &str, total: u64, free: u64, avail: u64) {
    if let Ok(mut cache) = drive_space_cache().lock() {
        cache.insert(name.to_string(), (total, free, avail));
    }
}

pub fn remembered_drive_space(name: &str) -> Option<(u64, u64, u64)> {
    drive_space_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(name).copied())
}

pub fn invalidate_drive_telemetry(device: &str) {
    if let Ok(mut cache) = telemetry_cache().lock() {
        cache.remove(device);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveDevice {
    pub name: String,
    pub mountpoint: String,
    pub partition: String,
    pub device: String,
    pub independent_mount: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartAttribute {
    pub id: u64,
    pub id_hex: String,
    pub name: String,
    pub current: Option<u64>,
    pub worst: Option<u64>,
    pub threshold: Option<u64>,
    pub raw_value: Option<u64>,
    pub raw_string: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartReport {
    pub device: String,
    pub mountpoint: String,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub capacity_bytes: u64,
    pub rotation_rate: String,
    pub interface: String,
    pub power_state: String,
    pub health: String,
    pub temperature_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    pub power_cycle_count: Option<u64>,
    pub attributes: Vec<SmartAttribute>,
    pub available: bool,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct DriveIdentity {
    pub serial: String,
    pub model: String,
}

/// Identifica un disco montado por su número de serie de hardware.
/// `lsblk` va primero porque no despierta un disco en reposo. `smartctl -i`
/// y el modo `-d sat` cubren puentes USB que ocultan el serial.
/// Nunca inventa un serial `inode-…` a partir de una carpeta suelta.
pub fn drive_identity(nas_root: &Path, name: &str) -> DriveIdentity {
    if !is_connected_drive_mount(nas_root, &nas_root.join(name)) {
        return DriveIdentity::default();
    }
    if let Ok(mapped) = resolve_drive_device(nas_root, name) {
        if mapped.independent_mount && mapped.device.starts_with("/dev/") {
            if let Some(identity) = identity_from_lsblk(&mapped.device, &mapped.partition) {
                if is_real_catalog_serial(&identity.serial) {
                    return identity;
                }
            }
            if !device_is_sleeping(&mapped.device) {
                if let Some(identity) = identity_from_smartctl(&mapped.device) {
                    if is_real_catalog_serial(&identity.serial) {
                        return identity;
                    }
                }
            }
            if let Some(uuid) = partition_uuid(&mapped.partition) {
                return DriveIdentity {
                    serial: format!("uuid:{uuid}"),
                    model: identity_from_lsblk(&mapped.device, &mapped.partition)
                        .map(|item| item.model)
                        .unwrap_or_default(),
                };
            }
        }
    }
    DriveIdentity::default()
}

pub fn is_real_catalog_serial(serial: &str) -> bool {
    let serial = serial.trim();
    !serial.is_empty() && !serial.starts_with("inode-")
}

/// Un directorio bajo `--nas-root` es un disco conectado solo si es un punto
/// de montaje real: aparece en `/proc/mounts` como dispositivo de bloque, o
/// su `st_dev` es distinto del de `--nas-root`.
pub fn is_connected_drive_mount(nas_root: &Path, folder: &Path) -> bool {
    if folder_is_block_mount(folder) {
        return true;
    }
    match (stat_dev(folder), stat_dev(nas_root)) {
        (Some(folder_dev), Some(root_dev)) => folder_dev != root_dev,
        _ => false,
    }
}

/// Lista un disco montado, o una carpeta de biblioteca con contenido.
/// Una carpeta vacía que quedó en el sistema de archivos raíz no es un HDD.
pub fn is_listable_nas_drive(nas_root: &Path, folder: &Path) -> bool {
    if is_connected_drive_mount(nas_root, folder) {
        return true;
    }
    folder_has_entries(folder)
}

fn folder_is_block_mount(folder: &Path) -> bool {
    let want = normalize_mount_path(&folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf()));
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return false;
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(source) = parts.next() else { continue };
        let Some(target) = parts.next() else { continue };
        if !source.starts_with("/dev/") {
            continue;
        }
        let target_path = PathBuf::from(unescape_mount_field(target));
        let target_canon = target_path.canonicalize().unwrap_or(target_path);
        if normalize_mount_path(&target_canon) == want {
            return true;
        }
    }
    false
}

fn folder_has_entries(folder: &Path) -> bool {
    fs::read_dir(folder)
        .ok()
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

fn stat_dev(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    fs::metadata(canon).ok().map(|meta| meta.dev())
}

fn normalize_mount_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".into()
    } else {
        trimmed.to_string()
    }
}

fn unescape_mount_field(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn identity_from_lsblk(device: &str, partition: &str) -> Option<DriveIdentity> {
    if !command_exists("lsblk") {
        return None;
    }
    let serial = lsblk_value(device, "SERIAL").unwrap_or_default();
    let model = lsblk_value(device, "MODEL")
        .or_else(|| lsblk_value(partition, "MODEL"))
        .unwrap_or_default();
    if serial.is_empty() && model.is_empty() {
        return None;
    }
    Some(DriveIdentity {
        serial: normalize_serial(&serial),
        model,
    })
}

fn lsblk_value(device: &str, column: &str) -> Option<String> {
    if device.is_empty() {
        return None;
    }
    let output = Command::new("lsblk")
        .args(["-dn", "-o", column, device])
        .output()
        .ok()?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn partition_uuid(partition: &str) -> Option<String> {
    if !command_exists("lsblk") || partition.is_empty() {
        return None;
    }
    let output = Command::new("lsblk")
        .args(["-dn", "-o", "UUID", partition])
        .output()
        .ok()?;
    let uuid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if uuid.is_empty() {
        None
    } else {
        Some(uuid)
    }
}

fn identity_from_smartctl(device: &str) -> Option<DriveIdentity> {
    if !command_exists("smartctl") {
        return None;
    }
    for sat in [false, true] {
        let mut cmd = Command::new("smartctl");
        cmd.args(["-n", "standby", "-i", "-j"]);
        if sat {
            cmd.args(["-d", "sat"]);
        }
        cmd.arg(device);
        let Ok(output) = cmd.output() else { continue };
        let Ok(json) = serde_json::from_slice::<Value>(&output.stdout) else { continue };
        let serial = normalize_serial(&json_str(&json, &["serial_number"]).unwrap_or_default());
        let model = json_str(&json, &["model_name"])
            .or_else(|| json_str(&json, &["scsi_model_name"]))
            .unwrap_or_default();
        if !serial.is_empty() {
            return Some(DriveIdentity { serial, model });
        }
    }
    None
}

pub fn normalize_serial(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn resolve_drive_device(nas_root: &Path, name: &str) -> Result<DriveDevice, String> {
    let folder = drive_folder(nas_root, name)?;
    let mountpoint = folder
        .canonicalize()
        .unwrap_or(folder.clone())
        .display()
        .to_string();
    let (source, target) = find_mount(&folder)?;
    let partition = normalize_device(&source);
    let device = parent_disk(&partition);
    let target_canon = PathBuf::from(&target)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&target));
    let folder_canon = folder.canonicalize().unwrap_or(folder);
    Ok(DriveDevice {
        name: name.to_string(),
        mountpoint,
        partition,
        device,
        independent_mount: target_canon == folder_canon,
    })
}

/// Consulta el estado de energía con `hdparm -C`, que no despierta un disco en reposo.
pub fn power_state_for_drive(nas_root: &Path, name: &str) -> String {
    drive_telemetry_now(nas_root, name).0
}

fn mapped_drive_device(nas_root: &Path, name: &str) -> Option<String> {
    let mapped = resolve_drive_device(nas_root, name).ok()?;
    if mapped.device.starts_with("/dev/") {
        Some(mapped.device)
    } else {
        None
    }
}

fn cached_telemetry(device: &str) -> Option<CachedTelemetry> {
    telemetry_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(device).cloned())
}

fn store_telemetry(device: &str, power_state: String, temperature_c: Option<i64>) {
    if let Ok(mut cache) = telemetry_cache().lock() {
        cache.insert(
            device.to_string(),
            CachedTelemetry {
                at: Instant::now(),
                power_state,
                temperature_c,
            },
        );
    }
}

fn read_drive_telemetry(device: &str) -> (String, Option<i64>) {
    if device_is_sleeping(device) {
        store_telemetry(device, "standby".into(), None);
        return ("standby".into(), None);
    }
    let power_state = read_power_state(device);
    let temperature_c = if power_state == "standby" {
        None
    } else {
        read_temperature_without_wake(device)
    };
    store_telemetry(device, power_state.clone(), temperature_c);
    (power_state, temperature_c)
}

fn schedule_telemetry_refresh(device: String) {
    {
        let Ok(mut refreshing) = telemetry_refreshing().lock() else {
            return;
        };
        if !refreshing.insert(device.clone()) {
            return;
        }
    }
    thread::spawn(move || {
        if !device_is_sleeping(&device) {
            let _ = read_drive_telemetry(&device);
        }
        if let Ok(mut refreshing) = telemetry_refreshing().lock() {
            refreshing.remove(&device);
        }
    });
}

fn drive_telemetry_now(nas_root: &Path, name: &str) -> (String, Option<i64>) {
    let Some(device) = mapped_drive_device(nas_root, name) else {
        return ("unknown".into(), None);
    };
    if device_is_sleeping(&device) {
        return ("standby".into(), None);
    }
    if let Some(hit) = cached_telemetry(&device) {
        if hit.at.elapsed() < TELEMETRY_TTL {
            return (hit.power_state, hit.temperature_c);
        }
    }
    read_drive_telemetry(&device)
}

/// Estado y temperatura para la lista de discos. Devuelve la última lectura
/// conocida al momento y refresca `hdparm`/`smartctl` en segundo plano.
pub fn drive_listing_telemetry(nas_root: &Path, name: &str) -> (String, Option<i64>) {
    let Some(device) = mapped_drive_device(nas_root, name) else {
        return ("unknown".into(), None);
    };
    if device_is_sleeping(&device) {
        return ("standby".into(), None);
    }
    match cached_telemetry(&device) {
        Some(hit) => {
            if hit.at.elapsed() >= TELEMETRY_TTL {
                schedule_telemetry_refresh(device);
            }
            (hit.power_state, hit.temperature_c)
        }
        None => {
            schedule_telemetry_refresh(device);
            ("unknown".into(), None)
        }
    }
}

pub fn drive_listing_sleeping(nas_root: &Path, name: &str, power_state: &str) -> bool {
    power_state == "standby" || drive_is_sleeping(nas_root, name)
}

pub fn smart_report(nas_root: &Path, name: &str) -> Result<SmartReport, String> {
    let mapped = resolve_drive_device(nas_root, name)?;
    let was_sleeping = device_is_sleeping(&mapped.device);
    if was_sleeping {
        clear_sleeping(&mapped.device);
        invalidate_drive_telemetry(&mapped.device);
    }
    let power_state = if was_sleeping {
        "active".into()
    } else {
        read_power_state(&mapped.device)
    };
    if !was_sleeping && power_state == "standby" {
        let mut report = unavailable_report(
            &mapped,
            &power_state,
            "El disco está en reposo. Pulsa Despertar disco para leer el informe SMART sin despertarlo por sorpresa.",
        );
        report.model = sysfs_model(&mapped.device);
        report.capacity_bytes = sysfs_capacity(&mapped.device);
        return Ok(report);
    }
    if !command_exists("smartctl") {
        return Ok(unavailable_report(
            &mapped,
            &power_state,
            "smartmontools no está instalado. Instala smartctl para ver el informe SMART.",
        ));
    }
    let json = match run_smartctl(&mapped.device, false, true) {
        Ok(value) if smart_has_attributes(&value) => value,
        Ok(_) | Err(_) => match run_smartctl(&mapped.device, true, true) {
            Ok(value) => value,
            Err(err) => {
                let mut report = unavailable_report(
                    &mapped,
                    &power_state,
                    &format!(
                        "No se pudo leer SMART de {}. El puente USB-SATA puede bloquearlo. {err}",
                        mapped.device
                    ),
                );
                report.model = sysfs_model(&mapped.device);
                report.capacity_bytes = sysfs_capacity(&mapped.device);
                if was_sleeping {
                    report.message = format!("{} La lectura SMART puede despertar el disco.", report.message);
                }
                return Ok(report);
            }
        },
    };
    if smart_says_standby(&json) {
        let mut report = unavailable_report(
            &mapped,
            "standby",
            "El disco está en reposo. Pulsa Despertar disco para leer el informe SMART.",
        );
        report.model = sysfs_model(&mapped.device);
        return Ok(report);
    }
    let mut report = parse_smart_report(&mapped, &json, &power_state);
    if was_sleeping {
        report.message = "La lectura SMART puede despertar el disco.".into();
    }
    Ok(report)
}

fn command_succeeds(program: &str, args: &[&str]) -> bool {
    command_exists(program)
        && Command::new(program)
            .args(args)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
}

fn stop_disk(device: &str) -> bool {
    command_succeeds("sdparm", &["--command=stop", device])
        || command_succeeds("sg_start", &["--stop", device])
        || command_succeeds("hdparm", &["-y", device])
}

fn start_disk(device: &str) -> bool {
    command_succeeds("sdparm", &["--command=start", device])
        || command_succeeds("sg_start", &["--start", device])
}

fn remember_standby(device: &str) {
    thread::sleep(Duration::from_millis(400));
    let baseline = read_block_io(device).unwrap_or((0, 0));
    mark_sleeping(device, baseline);
    store_telemetry(device, "standby".into(), None);
}

pub fn standby_drive(nas_root: &Path, name: &str) -> Result<(String, String), String> {
    let mapped = require_independent_disk(nas_root, name)?;
    let _ = Command::new("sync").status();
    if stop_disk(&mapped.device) {
        remember_standby(&mapped.device);
        return Ok((
            "standby".into(),
            format!("{} quedó en reposo.", mapped.device),
        ));
    }
    if command_exists("smartctl") {
        for sat in [true, false] {
            let mut cmd = Command::new("smartctl");
            cmd.args(["-s", "standby,now"]);
            if sat {
                cmd.args(["-d", "sat"]);
            }
            cmd.arg(&mapped.device);
            if cmd.status().map(|status| status.success()).unwrap_or(false) {
                remember_standby(&mapped.device);
                return Ok((
                    "standby".into(),
                    format!("{} quedó en reposo.", mapped.device),
                ));
            }
        }
    }
    Err("No se pudo dormir el disco. Hace falta sdparm, sg_start o hdparm, y permisos sobre el dispositivo.".into())
}

pub fn wake_drive(nas_root: &Path, name: &str) -> Result<(String, String), String> {
    let mapped = require_independent_disk(nas_root, name)?;
    clear_sleeping(&mapped.device);
    invalidate_drive_telemetry(&mapped.device);
    let mut woke = start_disk(&mapped.device);
    if !mapped.mountpoint.is_empty() {
        woke = fs::read_dir(&mapped.mountpoint).is_ok() || woke;
        let _ = fs::metadata(&mapped.mountpoint);
    }
    if mapped.device.starts_with("/dev/") {
        let output = Command::new("dd")
            .args([
                &format!("if={}", mapped.device),
                "of=/dev/null",
                "bs=512",
                "count=1",
                "iflag=direct",
            ])
            .output();
        woke = output.map(|out| out.status.success()).unwrap_or(false) || woke;
    }
    if !woke && command_exists("smartctl") {
        woke = Command::new("smartctl")
            .args(["-i", &mapped.device])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
    }
    if !woke {
        return Err("No se pudo despertar el disco.".into());
    }
    let state = read_power_state(&mapped.device);
    if state == "standby" {
        return Err("El disco sigue en reposo después de intentar despertarlo.".into());
    }
    store_telemetry(&mapped.device, "active".into(), None);
    Ok(("active".into(), format!("{} está activo otra vez.", mapped.device)))
}

pub fn unmount_drive(nas_root: &Path, name: &str) -> Result<(bool, String), String> {
    let mapped = require_independent_disk(nas_root, name)?;
    let _ = Command::new("sync").status();
    let output = Command::new("umount")
        .arg(&mapped.mountpoint)
        .output()
        .map_err(|e| format!("No se pudo ejecutar umount: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let busy = err.to_lowercase().contains("busy") || err.to_lowercase().contains("ocupado");
        return Err(if busy {
            "El disco está ocupado. Cierra archivos, copias o extracciones y vuelve a intentarlo.".into()
        } else {
            format!("No se pudo desmontar {}: {}", mapped.mountpoint, err.trim())
        });
    }
    let spun = spin_down_after_unmount(&mapped.device);
    if spun {
        remember_standby(&mapped.device);
    } else {
        invalidate_drive_telemetry(&mapped.device);
    }
    Ok((
        spun,
        if spun {
            format!("{} se desmontó y el disco quedó detenido. Ya puedes retirarlo.", mapped.name)
        } else {
            format!("{} se desmontó. El disco no se pudo detener automáticamente.", mapped.name)
        },
    ))
}

pub fn parse_smart_report(mapped: &DriveDevice, json: &Value, power_state: &str) -> SmartReport {
    let attributes = parse_attributes(json);
    let health = compute_health(json, &attributes);
    let model = json_str(json, &["model_name"])
        .or_else(|| json_str(json, &["scsi_model_name"]))
        .unwrap_or_default();
    let serial = json_str(json, &["serial_number"]).unwrap_or_default();
    let firmware = json_str(json, &["firmware_version"]).unwrap_or_default();
    let capacity = json
        .pointer("/user_capacity/bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let rotation = json
        .get("rotation_rate")
        .and_then(Value::as_u64)
        .map(|rpm| {
            if rpm == 0 {
                "SSD".into()
            } else {
                format!("{rpm} RPM")
            }
        })
        .unwrap_or_else(|| "—".into());
    let interface = json_str(json, &["device", "protocol"])
        .or_else(|| json_str(json, &["interface_speed", "current", "string"]))
        .unwrap_or_else(|| "—".into());
    SmartReport {
        device: mapped.device.clone(),
        mountpoint: mapped.mountpoint.clone(),
        model,
        serial,
        firmware,
        capacity_bytes: capacity,
        rotation_rate: rotation,
        interface,
        power_state: power_state.to_string(),
        health,
        temperature_c: json
            .pointer("/temperature/current")
            .and_then(Value::as_i64)
            .or_else(|| attribute_raw(&attributes, 0xC2).map(|value| value as i64)),
        power_on_hours: json
            .pointer("/power_on_time/hours")
            .and_then(Value::as_u64)
            .or_else(|| attribute_raw(&attributes, 0x09)),
        power_cycle_count: json
            .get("power_cycle_count")
            .and_then(Value::as_u64)
            .or_else(|| attribute_raw(&attributes, 0x0C)),
        attributes,
        available: true,
        message: String::new(),
    }
}

pub fn parent_disk(partition: &str) -> String {
    let name = partition.trim().trim_start_matches("/dev/");
    if name.is_empty() {
        return partition.to_string();
    }
    if let Some(parent) = parent_disk_from_sysfs(name) {
        return parent;
    }
    if let Ok(output) = Command::new("lsblk")
        .args(["-no", "pkname", &format!("/dev/{name}")])
        .output()
    {
        if output.status.success() {
            let parent = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !parent.is_empty() {
                return format!("/dev/{parent}");
            }
        }
    }
    format!("/dev/{}", strip_partition_suffix(name))
}

fn parent_disk_from_sysfs(name: &str) -> Option<String> {
    let sys = PathBuf::from(format!("/sys/class/block/{name}"));
    if !sys.exists() {
        return None;
    }
    if sys.join("partition").exists() {
        let parent = fs::canonicalize(&sys).ok()?.parent()?.file_name()?.to_string_lossy().to_string();
        if !parent.is_empty() {
            return Some(format!("/dev/{parent}"));
        }
    }
    Some(format!("/dev/{name}"))
}

pub fn strip_partition_suffix(name: &str) -> String {
    let bytes = name.as_bytes();
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        if let Some(index) = name.rfind('p') {
            if name[index + 1..].chars().all(|ch| ch.is_ascii_digit()) && index > 0 {
                return name[..index].to_string();
            }
        }
        return name.to_string();
    }
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_digit() {
        end -= 1;
    }
    if end == 0 || end == bytes.len() {
        name.to_string()
    } else {
        name[..end].to_string()
    }
}

fn drive_folder(nas_root: &Path, name: &str) -> Result<PathBuf, String> {
    let trimmed = name.trim().trim_matches('/');
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains("..") {
        return Err("Nombre de unidad inválido".into());
    }
    let folder = nas_root.join(trimmed);
    let root = nas_root
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let canon = folder
        .canonicalize()
        .map_err(|_| "No existe esa unidad".to_string())?;
    if !canon.starts_with(&root) || !canon.is_dir() {
        return Err("Esa unidad no pertenece al NAS".into());
    }
    Ok(canon)
}

fn require_independent_disk(nas_root: &Path, name: &str) -> Result<DriveDevice, String> {
    let mapped = resolve_drive_device(nas_root, name)?;
    if !mapped.independent_mount {
        return Err("Esta carpeta no es un disco montado independiente, así que no se puede desmontar ni dormir desde aquí.".into());
    }
    if mapped.device.is_empty() || !mapped.device.starts_with("/dev/") {
        return Err("No se encontró el dispositivo de bloque de esa unidad.".into());
    }
    if is_system_disk(&mapped.device) {
        return Err("Ese dispositivo sostiene el sistema y no se puede desmontar ni dormir.".into());
    }
    Ok(mapped)
}

fn is_system_disk(device: &str) -> bool {
    let Ok(root) = find_mount(Path::new("/")) else {
        return false;
    };
    parent_disk(&normalize_device(&root.0)) == device
}

fn find_mount(path: &Path) -> Result<(String, String), String> {
    if let Ok(output) = Command::new("findmnt")
        .args(["-n", "-o", "SOURCE,TARGET", "--target"])
        .arg(path)
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut parts = text.split_whitespace();
            if let (Some(source), Some(target)) = (parts.next(), parts.next()) {
                return Ok((source.to_string(), target.to_string()));
            }
        }
    }
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mounts = fs::read_to_string("/proc/mounts").map_err(|e| e.to_string())?;
    let mut best: Option<(String, String)> = None;
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let Some(source) = parts.next() else { continue };
        let Some(target) = parts.next() else { continue };
        let target = target.replace("\\040", " ");
        if canon.starts_with(&target) {
            let better = best
                .as_ref()
                .map(|(_, current)| target.len() > current.len())
                .unwrap_or(true);
            if better {
                best = Some((source.to_string(), target));
            }
        }
    }
    best.ok_or_else(|| "No se encontró el montaje de esa unidad".into())
}

fn normalize_device(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.starts_with("/dev/") {
        trimmed.to_string()
    } else {
        trimmed.to_string()
    }
}

fn run_smartctl(device: &str, sat: bool, nocheck_standby: bool) -> Result<Value, String> {
    let mut cmd = Command::new("smartctl");
    if nocheck_standby {
        cmd.args(["-n", "standby"]);
    }
    cmd.args(["-a", "-j"]);
    if sat {
        cmd.args(["-d", "sat"]);
    }
    cmd.arg(device);
    let output = cmd.output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&text).map_err(|_| {
        let err = String::from_utf8_lossy(&output.stderr);
        format!("smartctl no devolvió JSON. {}", err.trim())
    })
}

fn read_temperature_without_wake(device: &str) -> Option<i64> {
    if !command_exists("smartctl") {
        return None;
    }
    for sat in [false, true] {
        let mut cmd = Command::new("smartctl");
        cmd.args(["-n", "standby", "-A", "-j"]);
        if sat {
            cmd.args(["-d", "sat"]);
        }
        cmd.arg(device);
        let Ok(output) = cmd.output() else { continue };
        let Ok(json) = serde_json::from_slice::<Value>(&output.stdout) else { continue };
        if smart_says_standby(&json) {
            return None;
        }
        if let Some(temp) = temperature_from_smart_json(&json) {
            return Some(temp);
        }
    }
    None
}

pub fn temperature_from_smart_json(json: &Value) -> Option<i64> {
    if let Some(temp) = json.pointer("/temperature/current").and_then(Value::as_i64) {
        return Some(temp);
    }
    if let Some(temp) = json
        .pointer("/nvme_smart_health_information_log/temperature")
        .and_then(Value::as_i64)
    {
        return Some(temp);
    }
    let rows = json.pointer("/ata_smart_attributes/table")?.as_array()?;
    for row in rows {
        let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
        if id == 0xC2 || id == 0xBE {
            if let Some(raw) = row.pointer("/raw/value").and_then(Value::as_u64) {
                return Some((raw & 0xff) as i64);
            }
        }
    }
    None
}

fn smart_says_standby(json: &Value) -> bool {
    json.pointer("/smartctl/messages")
        .and_then(Value::as_array)
        .map(|messages| {
            messages.iter().any(|message| {
                message
                    .get("string")
                    .and_then(Value::as_str)
                    .map(|text| {
                        let lower = text.to_ascii_lowercase();
                        lower.contains("standby") || lower.contains("sleep")
                    })
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn sysfs_model(device: &str) -> String {
    let name = device.trim_start_matches("/dev/");
    fs::read_to_string(format!("/sys/block/{name}/device/model"))
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn sysfs_capacity(device: &str) -> u64 {
    let name = device.trim_start_matches("/dev/");
    fs::read_to_string(format!("/sys/block/{name}/size"))
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map(|sectors| sectors.saturating_mul(512))
        .unwrap_or(0)
}

fn smart_has_attributes(json: &Value) -> bool {
    json.pointer("/ata_smart_attributes/table")
        .and_then(Value::as_array)
        .map(|rows| !rows.is_empty())
        .unwrap_or(false)
        || json.get("nvme_smart_health_information_log").is_some()
}

fn parse_attributes(json: &Value) -> Vec<SmartAttribute> {
    let Some(rows) = json
        .pointer("/ata_smart_attributes/table")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| {
            let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
            let current = row.get("value").and_then(Value::as_u64);
            let worst = row.get("worst").and_then(Value::as_u64);
            let threshold = row.get("thresh").and_then(Value::as_u64);
            let raw_value = row.pointer("/raw/value").and_then(Value::as_u64);
            let raw_string = row
                .pointer("/raw/string")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Atributo")
                .to_string();
            let status = attribute_status(id, current, threshold, raw_value.unwrap_or(0));
            SmartAttribute {
                id,
                id_hex: format!("{id:02X}"),
                name,
                current,
                worst,
                threshold,
                raw_value,
                raw_string,
                status,
            }
        })
        .collect()
}

pub fn attribute_status(id: u64, current: Option<u64>, threshold: Option<u64>, raw: u64) -> String {
    let critical = matches!(id, 0x05 | 0xC5 | 0xC6);
    if critical && raw > 0 {
        return if id == 0x05 && raw < 10 {
            "warn".into()
        } else {
            "fail".into()
        };
    }
    if let (Some(current), Some(threshold)) = (current, threshold) {
        if threshold > 0 && current <= threshold {
            return "fail".into();
        }
        if threshold > 0 && current <= threshold.saturating_add(10) {
            return "warn".into();
        }
    }
    "ok".into()
}

pub fn compute_health(json: &Value, attributes: &[SmartAttribute]) -> String {
    let passed = json.pointer("/smart_status/passed").and_then(Value::as_bool);
    if passed == Some(false) || attributes.iter().any(|attr| attr.status == "fail") {
        return "bad".into();
    }
    let caution = attributes.iter().any(|attr| {
        attr.status == "warn"
            || (matches!(attr.id, 0x05 | 0xC5 | 0xC6) && attr.raw_value.unwrap_or(0) > 0)
    });
    if caution {
        return "caution".into();
    }
    if passed == Some(true) || !attributes.is_empty() {
        return "good".into();
    }
    "unknown".into()
}

fn attribute_raw(attributes: &[SmartAttribute], id: u64) -> Option<u64> {
    attributes
        .iter()
        .find(|attr| attr.id == id)
        .and_then(|attr| attr.raw_value)
}

fn read_power_state(device: &str) -> String {
    if !command_exists("hdparm") {
        return "unknown".into();
    }
    let Ok(output) = Command::new("hdparm").args(["-C", device]).output() else {
        return "unknown".into();
    };
    parse_power_state(&String::from_utf8_lossy(&output.stdout))
}

pub fn parse_power_state(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("standby") {
        "standby".into()
    } else if lower.contains("active") || lower.contains("idle") {
        "active".into()
    } else {
        "unknown".into()
    }
}

fn spin_down_after_unmount(device: &str) -> bool {
    if stop_disk(device) {
        return true;
    }
    if command_succeeds("hdparm", &["-Y", device]) {
        return true;
    }
    if command_exists("smartctl") {
        for sat in [true, false] {
            let mut cmd = Command::new("smartctl");
            cmd.args(["-s", "standby,now"]);
            if sat {
                cmd.args(["-d", "sat"]);
            }
            cmd.arg(device);
            if cmd.status().map(|status| status.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn unavailable_report(mapped: &DriveDevice, power_state: &str, message: &str) -> SmartReport {
    SmartReport {
        device: mapped.device.clone(),
        mountpoint: mapped.mountpoint.clone(),
        model: String::new(),
        serial: String::new(),
        firmware: String::new(),
        capacity_bytes: 0,
        rotation_rate: "—".into(),
        interface: "—".into(),
        power_state: power_state.to_string(),
        health: "unknown".into(),
        temperature_c: None,
        power_on_hours: None,
        power_cycle_count: None,
        attributes: Vec::new(),
        available: false,
        message: message.to_string(),
    }
}

fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn json_str(json: &Value, path: &[&str]) -> Option<String> {
    let mut current = json;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_device() -> DriveDevice {
        DriveDevice {
            name: "HGST_1TB".into(),
            mountpoint: "/srv/hdds/HGST_1TB".into(),
            partition: "/dev/sdb1".into(),
            device: "/dev/sdb".into(),
            independent_mount: true,
        }
    }

    #[test]
    fn rechaza_serial_inode_y_carpeta_vacia_sin_montaje() {
        assert!(!is_real_catalog_serial(""));
        assert!(!is_real_catalog_serial("inode-45826-251989"));
        assert!(is_real_catalog_serial("JR1000"));
        assert!(is_real_catalog_serial("uuid:1234-ABCD"));
        let dir = tempfile::tempdir().unwrap();
        let nas = dir.path().join("hdds");
        std::fs::create_dir_all(nas.join("HGST_1TB")).unwrap();
        std::fs::create_dir_all(nas.join("disco1")).unwrap();
        std::fs::write(nas.join("disco1").join("nota.txt"), b"hola").unwrap();
        assert!(!is_connected_drive_mount(&nas, &nas.join("HGST_1TB")));
        assert!(!is_listable_nas_drive(&nas, &nas.join("HGST_1TB")));
        assert!(is_listable_nas_drive(&nas, &nas.join("disco1")));
        assert!(drive_identity(&nas, "HGST_1TB").serial.is_empty());
    }

    #[test]
    fn recorta_particion_al_disco_padre() {
        assert_eq!(strip_partition_suffix("sdb1"), "sdb");
        assert_eq!(strip_partition_suffix("sda"), "sda");
        assert_eq!(strip_partition_suffix("nvme0n1p2"), "nvme0n1");
        assert_eq!(strip_partition_suffix("mmcblk0p1"), "mmcblk0");
        assert_eq!(strip_partition_suffix("vdc"), "vdc");
    }

    #[test]
    fn interpreta_estado_de_energia() {
        assert_eq!(parse_power_state("drive state is:  active/idle"), "active");
        assert_eq!(parse_power_state("drive state is:  standby"), "standby");
        assert_eq!(parse_power_state("SG_IO"), "unknown");
    }

    #[test]
    fn lee_contadores_sysfs_sin_tocar_el_disco() {
        let stat = "10 0 80 4 3 0 24 1 0 5 5";
        assert_eq!(parse_block_io_stat(stat), Some((10, 3)));
        assert_eq!(parse_block_io_counters(stat), Some((80, 24, 5)));
        assert!(!sleep_io_advanced((10, 3), (12, 5), 8));
        assert!(sleep_io_advanced((10, 3), (13, 3), 3));
        assert!(sleep_io_advanced((10, 3), (10, 6), 4));
        assert!(!sleep_io_advanced((10, 3), (20, 20), 2));
    }

    #[test]
    fn salud_smart_buena_precaucion_y_critica() {
        let good = json!({
            "model_name": "HGST HTS721010A9E630",
            "serial_number": "JR1000",
            "firmware_version": "JB0OA3B0",
            "user_capacity": { "bytes": 1000204886016u64 },
            "rotation_rate": 7200,
            "device": { "protocol": "ATA" },
            "smart_status": { "passed": true },
            "temperature": { "current": 34 },
            "power_on_time": { "hours": 1200 },
            "power_cycle_count": 88,
            "ata_smart_attributes": { "table": [
                { "id": 5, "name": "Reallocated_Sector_Ct", "value": 100, "worst": 100, "thresh": 5, "raw": { "value": 0, "string": "0" } },
                { "id": 194, "name": "Temperature_Celsius", "value": 120, "worst": 90, "thresh": 0, "raw": { "value": 34, "string": "34" } }
            ]}
        });
        let report = parse_smart_report(&sample_device(), &good, "active");
        assert_eq!(report.health, "good");
        assert_eq!(report.temperature_c, Some(34));
        assert_eq!(report.power_on_hours, Some(1200));
        assert_eq!(report.attributes[0].status, "ok");
        assert_eq!(report.attributes[0].id_hex, "05");
        assert_eq!(temperature_from_smart_json(&good), Some(34));
        let raw_temp = json!({
            "ata_smart_attributes": { "table": [
                { "id": 194, "raw": { "value": 41 } }
            ]}
        });
        assert_eq!(temperature_from_smart_json(&raw_temp), Some(41));

        let caution = json!({
            "smart_status": { "passed": true },
            "ata_smart_attributes": { "table": [
                { "id": 5, "name": "Reallocated_Sector_Ct", "value": 100, "worst": 100, "thresh": 5, "raw": { "value": 3, "string": "3" } }
            ]}
        });
        let report = parse_smart_report(&sample_device(), &caution, "standby");
        assert_eq!(report.health, "caution");
        assert_eq!(report.attributes[0].status, "warn");

        let bad = json!({
            "smart_status": { "passed": false },
            "ata_smart_attributes": { "table": [
                { "id": 197, "name": "Current_Pending_Sector", "value": 100, "worst": 100, "thresh": 0, "raw": { "value": 12, "string": "12" } },
                { "id": 198, "name": "Offline_Uncorrectable", "value": 100, "worst": 100, "thresh": 0, "raw": { "value": 4, "string": "4" } }
            ]}
        });
        let report = parse_smart_report(&sample_device(), &bad, "unknown");
        assert_eq!(report.health, "bad");
        assert!(report.attributes.iter().all(|attr| attr.status == "fail"));
    }
}
