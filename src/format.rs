use chrono::{DateTime, Local, Utc};

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 0.0 {
        return "—".to_string();
    }
    format!("{}/s", format_bytes(bps as u64))
}

pub fn format_eta(remaining_bytes: u64, bps: f64) -> String {
    if bps <= 1.0 || remaining_bytes == 0 {
        return "—".to_string();
    }
    let secs = (remaining_bytes as f64 / bps).round() as u64;
    format_duration(secs)
}

pub fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h} h {m:02} min")
    } else if m > 0 {
        format!("{m} min {s:02} s")
    } else {
        format!("{s} s")
    }
}

pub fn format_datetime(dt: Option<DateTime<Utc>>) -> String {
    match dt {
        Some(dt) => dt.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string(),
        None => "—".to_string(),
    }
}

pub fn format_percent(ratio: f32) -> String {
    format!("{:.0} %", (ratio * 100.0).clamp(0.0, 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_humanos() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert!(format_bytes(2048).contains("KB"));
        assert!(format_bytes(5 * 1024 * 1024).contains("MB"));
    }

    #[test]
    fn eta_y_duracion() {
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(125), "2 min 05 s");
        assert_eq!(format_eta(0, 1000.0), "—");
    }
}
