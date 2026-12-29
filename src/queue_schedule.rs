//! Horarios locales de las colas: ventanas del mismo día y ventanas que cruzan medianoche.

use chrono::{Datelike, Local, Timelike, Weekday};

pub fn default_schedule_start() -> String {
    "00:00".into()
}

pub fn default_schedule_end() -> String {
    "07:00".into()
}

pub fn default_schedule_days() -> Vec<u8> {
    vec![1, 2, 3, 4, 5, 6, 7]
}

pub fn normalize_hhmm(value: &str, fallback: &str) -> String {
    parse_hhmm(value)
        .map(|(hour, minute)| format!("{hour:02}:{minute:02}"))
        .unwrap_or_else(|| fallback.to_string())
}

pub fn parse_hhmm(value: &str) -> Option<(u32, u32)> {
    let trimmed = value.trim();
    let (hour, minute) = trimmed.split_once(':')?;
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

/// Días ISO: 1 = lunes … 7 = domingo. Acepta también 0 = domingo.
pub fn normalize_days(days: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for day in days {
        let iso = match *day {
            0 => 7,
            1..=7 => *day,
            _ => continue,
        };
        if !out.contains(&iso) {
            out.push(iso);
        }
    }
    if out.is_empty() {
        default_schedule_days()
    } else {
        out.sort_unstable();
        out
    }
}

pub fn iso_weekday(day: Weekday) -> u8 {
    day.number_from_monday() as u8
}

pub fn previous_iso_weekday(day: u8) -> u8 {
    if day <= 1 {
        7
    } else {
        day - 1
    }
}

fn minutes_of(value: &str, fallback: &str) -> u32 {
    let (hour, minute) = parse_hhmm(value)
        .or_else(|| parse_hhmm(fallback))
        .unwrap_or((0, 0));
    hour * 60 + minute
}

/// `true` si `now` cae dentro de la ventana local de la cola.
pub fn schedule_is_active(
    start: &str,
    end: &str,
    days: &[u8],
    weekday: u8,
    minutes: u32,
) -> bool {
    let days = normalize_days(days);
    let start_m = minutes_of(start, "00:00");
    let end_m = minutes_of(end, "07:00");
    if start_m == end_m {
        return days.contains(&weekday);
    }
    if start_m < end_m {
        days.contains(&weekday) && minutes >= start_m && minutes < end_m
    } else {
        (days.contains(&weekday) && minutes >= start_m)
            || (days.contains(&previous_iso_weekday(weekday)) && minutes < end_m)
    }
}

pub fn local_parts(now: chrono::DateTime<Local>) -> (u8, u32) {
    (
        iso_weekday(now.weekday()),
        now.hour() * 60 + now.minute(),
    )
}

pub fn schedule_active_at(
    start: &str,
    end: &str,
    days: &[u8],
    now: chrono::DateTime<Local>,
) -> bool {
    let (weekday, minutes) = local_parts(now);
    schedule_is_active(start, end, days, weekday, minutes)
}

pub fn next_window_label(
    start: &str,
    end: &str,
    days: &[u8],
    now: chrono::DateTime<Local>,
) -> String {
    if schedule_active_at(start, end, days, now) {
        return "En horario".into();
    }
    let start_norm = normalize_hhmm(start, "00:00");
    let days = normalize_days(days);
    let (weekday, minutes) = local_parts(now);
    let start_m = minutes_of(&start_norm, "00:00");
    if days.contains(&weekday) && minutes < start_m {
        return format!("Esperando {start_norm}");
    }
    for offset in 1..=7 {
        let next = ((weekday - 1 + offset) % 7) + 1;
        if days.contains(&next) {
            return format!("Esperando {} {start_norm}", day_label(next));
        }
    }
    format!("Esperando {start_norm}")
}

fn day_label(day: u8) -> &'static str {
    match day {
        1 => "lun",
        2 => "mar",
        3 => "mié",
        4 => "jue",
        5 => "vie",
        6 => "sáb",
        _ => "dom",
    }
}

pub fn window_label(start: &str, end: &str) -> String {
    format!(
        "{}–{}",
        normalize_hhmm(start, "00:00"),
        normalize_hhmm(end, "07:00")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> chrono::DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .expect("hora local válida")
    }

    #[test]
    fn ventana_del_mismo_dia() {
        let days = default_schedule_days();
        // 2026-12-29 es martes.
        assert!(schedule_active_at("08:00", "18:00", &days, at(2026, 12, 29, 8, 0)));
        assert!(schedule_active_at("08:00", "18:00", &days, at(2026, 12, 29, 17, 59)));
        assert!(!schedule_active_at("08:00", "18:00", &days, at(2026, 12, 29, 7, 59)));
        assert!(!schedule_active_at("08:00", "18:00", &days, at(2026, 12, 29, 18, 0)));
    }

    #[test]
    fn ventana_nocturna_cruza_medianoche() {
        let days = default_schedule_days();
        assert!(schedule_active_at("23:00", "07:00", &days, at(2026, 12, 29, 23, 0)));
        assert!(schedule_active_at("23:00", "07:00", &days, at(2026, 12, 30, 6, 59)));
        assert!(!schedule_active_at("23:00", "07:00", &days, at(2026, 12, 30, 7, 0)));
        assert!(!schedule_active_at("23:00", "07:00", &days, at(2026, 12, 29, 22, 59)));
    }

    #[test]
    fn filtra_por_dia_y_usa_el_dia_anterior_en_la_madrugada() {
        // Solo martes = 2. 2026-12-29 martes, 2026-12-30 miércoles.
        let tuesday = vec![2];
        assert!(schedule_active_at("23:00", "07:00", &tuesday, at(2026, 12, 29, 23, 30)));
        assert!(schedule_active_at("23:00", "07:00", &tuesday, at(2026, 12, 30, 3, 0)));
        assert!(!schedule_active_at("23:00", "07:00", &tuesday, at(2026, 12, 30, 23, 30)));
        assert!(!schedule_active_at("08:00", "18:00", &tuesday, at(2026, 12, 30, 10, 0)));
        assert!(schedule_active_at("08:00", "18:00", &tuesday, at(2026, 12, 29, 10, 0)));
    }

    #[test]
    fn transiciones_de_borde() {
        let days = default_schedule_days();
        assert!(!schedule_active_at("23:00", "07:00", &days, at(2026, 12, 29, 22, 59)));
        assert!(schedule_active_at("23:00", "07:00", &days, at(2026, 12, 29, 23, 0)));
        assert!(schedule_active_at("23:00", "07:00", &days, at(2026, 12, 30, 6, 59)));
        assert!(!schedule_active_at("23:00", "07:00", &days, at(2026, 12, 30, 7, 0)));
        assert_eq!(
            next_window_label("23:00", "07:00", &days, at(2026, 12, 29, 22, 0)),
            "Esperando 23:00"
        );
        assert_eq!(
            next_window_label("23:00", "07:00", &days, at(2026, 12, 29, 23, 30)),
            "En horario"
        );
    }

    #[test]
    fn normaliza_dias_y_horas() {
        assert_eq!(normalize_days(&[0, 1, 1, 9]), vec![1, 7]);
        assert_eq!(normalize_hhmm("7:05", "00:00"), "07:05");
        assert_eq!(normalize_hhmm("nope", "07:00"), "07:00");
    }
}
