//! Estado en vivo del mini PC leído de /proc y /sys, sin procesos externos.

use crate::mounts::space_for_path;
use serde::Serialize;
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const HISTORY: usize = 30;

#[derive(Debug, Clone, Default)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

#[derive(Default)]
struct Sampler {
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<CpuTimes>,
    history: VecDeque<f64>,
}

fn sampler() -> &'static Mutex<Sampler> {
    static SAMPLER: OnceLock<Mutex<Sampler>> = OnceLock::new();
    SAMPLER.get_or_init(|| Mutex::new(Sampler::default()))
}

#[derive(Debug, Clone, Serialize)]
pub struct SystemStatus {
    pub cpu: CpuStatus,
    pub memory: MemoryStatus,
    pub temperatures: Vec<TempSensor>,
    pub primary_temp_c: Option<f64>,
    pub storage: StorageStatus,
    pub uptime_secs: u64,
    pub hostname: String,
    pub kernel: String,
    pub arch: String,
    pub wireguard_up: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CpuStatus {
    pub usage_percent: f64,
    pub cores: Vec<f64>,
    pub history: Vec<f64>,
    pub model: String,
    pub core_count: usize,
    pub loadavg: LoadAvg,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct LoadAvg {
    #[serde(rename = "1m")]
    pub one: f64,
    #[serde(rename = "5m")]
    pub five: f64,
    #[serde(rename = "15m")]
    pub fifteen: f64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct MemoryStatus {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub cached_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TempSensor {
    pub name: String,
    pub celsius: f64,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct StorageStatus {
    pub mount_point: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
}

pub fn read_status() -> SystemStatus {
    let cpu = read_cpu();
    let temperatures = read_temperatures();
    let primary_temp_c = pick_primary_temp(&temperatures);
    SystemStatus {
        cpu,
        memory: read_memory(),
        temperatures,
        primary_temp_c,
        storage: read_storage(),
        uptime_secs: read_uptime(),
        hostname: read_trimmed("/proc/sys/kernel/hostname"),
        kernel: read_trimmed("/proc/sys/kernel/osrelease"),
        arch: std::env::consts::ARCH.to_string(),
        wireguard_up: Path::new("/sys/class/net/wg0").exists(),
    }
}

fn read_cpu() -> CpuStatus {
    let model = read_cpu_model();
    let loadavg = read_loadavg();
    let mut sample = sampler().lock().unwrap_or_else(|err| err.into_inner());
    if sample.prev_total.is_none() {
        let (total, cores) = read_proc_stat();
        sample.prev_total = Some(total);
        sample.prev_cores = cores;
        drop(sample);
        std::thread::sleep(std::time::Duration::from_millis(120));
        sample = sampler().lock().unwrap_or_else(|err| err.into_inner());
    }
    let (total, cores) = read_proc_stat();
    let usage = match &sample.prev_total {
        Some(prev) => usage_delta(prev, &total),
        None => 0.0,
    };
    let core_usage = cores
        .iter()
        .enumerate()
        .map(|(index, now)| {
            sample
                .prev_cores
                .get(index)
                .map(|prev| usage_delta(prev, now))
                .unwrap_or(0.0)
        })
        .collect::<Vec<_>>();
    if sample.prev_total.is_some() {
        sample.history.push_back(usage);
        while sample.history.len() > HISTORY {
            sample.history.pop_front();
        }
    }
    sample.prev_total = Some(total);
    sample.prev_cores = cores;
    let core_count = core_usage.len().max(1);
    CpuStatus {
        usage_percent: usage,
        cores: core_usage,
        history: sample.history.iter().copied().collect(),
        model,
        core_count,
        loadavg,
    }
}

fn usage_delta(prev: &CpuTimes, now: &CpuTimes) -> f64 {
    let total = now.total.saturating_sub(prev.total);
    let idle = now.idle.saturating_sub(prev.idle);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(idle) as f64;
    ((busy / total as f64) * 1000.0).round() / 10.0
}

fn read_proc_stat() -> (CpuTimes, Vec<CpuTimes>) {
    let text = fs::read_to_string("/proc/stat").unwrap_or_default();
    let mut total = CpuTimes::default();
    let mut cores = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            total = parse_cpu_times(rest);
        } else if line.starts_with("cpu") {
            if let Some((_, rest)) = line.split_once(' ') {
                cores.push(parse_cpu_times(rest));
            }
        }
    }
    (total, cores)
}

fn parse_cpu_times(rest: &str) -> CpuTimes {
    let values = rest
        .split_whitespace()
        .filter_map(|part| part.parse::<u64>().ok())
        .collect::<Vec<_>>();
    let idle = values.get(3).copied().unwrap_or(0) + values.get(4).copied().unwrap_or(0);
    let total = values.iter().sum();
    CpuTimes { total, idle }
}

fn read_cpu_model() -> String {
    let text = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            if key == "model name" || key == "Hardware" || key == "cpu model" {
                let model = value.trim();
                if !model.is_empty() {
                    return model.to_string();
                }
            }
        }
    }
    "CPU".into()
}

fn read_loadavg() -> LoadAvg {
    let text = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut parts = text.split_whitespace();
    LoadAvg {
        one: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
        five: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
        fifteen: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
    }
}

fn read_memory() -> MemoryStatus {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut map = std::collections::HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(value) = parts.next().and_then(|v| v.parse::<u64>().ok()) else { continue };
        map.insert(key.trim_end_matches(':').to_string(), value.saturating_mul(1024));
    }
    let total = *map.get("MemTotal").unwrap_or(&0);
    let available = *map.get("MemAvailable").unwrap_or(&0);
    let cached = map.get("Cached").copied().unwrap_or(0) + map.get("SReclaimable").copied().unwrap_or(0);
    let swap_total = *map.get("SwapTotal").unwrap_or(&0);
    let swap_free = *map.get("SwapFree").unwrap_or(&0);
    MemoryStatus {
        total_bytes: total,
        used_bytes: total.saturating_sub(available),
        available_bytes: available,
        cached_bytes: cached,
        swap_total_bytes: swap_total,
        swap_used_bytes: swap_total.saturating_sub(swap_free),
    }
}

fn read_temperatures() -> Vec<TempSensor> {
    let mut sensors = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/class/thermal") {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("thermal_zone") {
                continue;
            }
            let Some(celsius) = read_millidegrees(&path.join("temp")) else { continue };
            let kind = fs::read_to_string(path.join("type"))
                .unwrap_or_else(|_| name.clone())
                .trim()
                .to_string();
            sensors.push(TempSensor {
                name: kind,
                celsius,
                source: "thermal".into(),
            });
        }
    }
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            let path = entry.path();
            let chip = fs::read_to_string(path.join("name"))
                .unwrap_or_else(|_| entry.file_name().to_string_lossy().to_string())
                .trim()
                .to_string();
            let Ok(files) = fs::read_dir(&path) else { continue };
            for file in files.flatten() {
                let file_name = file.file_name().to_string_lossy().to_string();
                if !file_name.starts_with("temp") || !file_name.ends_with("_input") {
                    continue;
                }
                let Some(celsius) = read_millidegrees(&file.path()) else { continue };
                let label_name = file_name.replace("_input", "_label");
                let label = fs::read_to_string(path.join(label_name))
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or(file_name);
                sensors.push(TempSensor {
                    name: format!("{chip} {label}"),
                    celsius,
                    source: "hwmon".into(),
                });
            }
        }
    }
    sensors
}

fn read_millidegrees(path: &Path) -> Option<f64> {
    let raw = fs::read_to_string(path).ok()?;
    let value = raw.trim().parse::<f64>().ok()?;
    let celsius = if value.abs() > 200.0 { value / 1000.0 } else { value };
    if !celsius.is_finite() || celsius < -20.0 || celsius > 150.0 {
        return None;
    }
    Some((celsius * 10.0).round() / 10.0)
}

fn pick_primary_temp(sensors: &[TempSensor]) -> Option<f64> {
    let rank = |name: &str| {
        let lower = name.to_ascii_lowercase();
        if lower.contains("x86_pkg") || lower.contains("package") || lower.contains("cpu") || lower.contains("soc") || lower.contains("coretemp") {
            0
        } else if lower.contains("acpitz") {
            1
        } else {
            2
        }
    };
    sensors
        .iter()
        .min_by_key(|sensor| rank(&sensor.name))
        .map(|sensor| sensor.celsius)
}

fn read_storage() -> StorageStatus {
    let (total, free, avail) = space_for_path(Path::new("/")).unwrap_or((0, 0, 0));
    let free_bytes = avail.max(free);
    StorageStatus {
        mount_point: "/".into(),
        total_bytes: total,
        used_bytes: total.saturating_sub(free_bytes),
        free_bytes,
    }
}

fn read_uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
        .map(|value| value as u64)
        .unwrap_or(0)
}

fn read_trimmed(path: &str) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_cpu_memoria_y_uptime_del_sistema() {
        let first = read_status();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let second = read_status();
        assert!(second.memory.total_bytes > 0);
        assert!(second.cpu.core_count >= 1);
        assert!(!second.cpu.model.is_empty());
        assert!(second.uptime_secs > 0);
        assert_eq!(second.storage.mount_point, "/");
        assert!(second.storage.total_bytes > 0);
        assert!(second.cpu.usage_percent >= 0.0 && second.cpu.usage_percent <= 100.0);
        let _ = first;
    }
}
