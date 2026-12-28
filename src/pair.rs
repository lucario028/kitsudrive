//! Emparejamiento de TV por código corto.

use rand::RngCore;
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const TTL: Duration = Duration::from_secs(5 * 60);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const RATE_MAX: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairStatus {
    Pending,
    Approved,
    Rejected,
    Consumed,
}

#[derive(Debug, Clone)]
struct PairRequest {
    device_id: String,
    code: String,
    client_ip: String,
    device_label: String,
    created: Instant,
    expires: Instant,
    status: PairStatus,
}

#[derive(Debug, Default)]
pub struct PairHub {
    requests: Vec<PairRequest>,
    starts: Vec<(String, Instant)>,
}

#[derive(Debug, Serialize)]
pub struct PairStart {
    pub device_id: String,
    pub code: String,
    pub expires_in: u64,
}

#[derive(Debug, Serialize)]
pub struct PairPending {
    pub code: String,
    pub client_ip: String,
    pub device_label: String,
    pub expires_in: u64,
}

#[derive(Debug)]
pub enum PollResult {
    Pending { expires_in: u64 },
    Approved { token: String },
    Expired,
}

impl PairHub {
    pub fn start(&mut self, client_ip: &str, user_agent: &str) -> Result<PairStart, String> {
        self.cleanup();
        let ip = if client_ip.trim().is_empty() {
            "desconocida".to_string()
        } else {
            client_ip.trim().to_string()
        };
        let recent = self
            .starts
            .iter()
            .filter(|(seen_ip, at)| seen_ip == &ip && at.elapsed() < RATE_WINDOW)
            .count();
        if recent >= RATE_MAX {
            return Err("Demasiados intentos de activación. Espera un minuto.".into());
        }
        self.starts.push((ip.clone(), Instant::now()));
        let code = unique_code(&self.requests);
        let device_id = Uuid::new_v4().to_string();
        let now = Instant::now();
        self.requests.push(PairRequest {
            device_id: device_id.clone(),
            code: code.clone(),
            client_ip: ip,
            device_label: summarize_agent(user_agent),
            created: now,
            expires: now + TTL,
            status: PairStatus::Pending,
        });
        Ok(PairStart {
            device_id,
            code: display_code(&code),
            expires_in: TTL.as_secs(),
        })
    }

    pub fn poll(&mut self, device_id: &str, token: &str) -> PollResult {
        self.cleanup();
        let Some(request) = self
            .requests
            .iter_mut()
            .find(|request| request.device_id == device_id)
        else {
            return PollResult::Expired;
        };
        if request.expires <= Instant::now() {
            request.status = PairStatus::Consumed;
            return PollResult::Expired;
        }
        match request.status {
            PairStatus::Pending => PollResult::Pending {
                expires_in: request.expires.saturating_duration_since(Instant::now()).as_secs(),
            },
            PairStatus::Approved => {
                request.status = PairStatus::Consumed;
                PollResult::Approved {
                    token: token.to_string(),
                }
            }
            PairStatus::Rejected | PairStatus::Consumed => PollResult::Expired,
        }
    }

    pub fn pending(&mut self) -> Vec<PairPending> {
        self.cleanup();
        let now = Instant::now();
        self.requests
            .iter()
            .filter(|request| request.status == PairStatus::Pending && request.expires > now)
            .map(|request| PairPending {
                code: display_code(&request.code),
                client_ip: request.client_ip.clone(),
                device_label: request.device_label.clone(),
                expires_in: request.expires.saturating_duration_since(now).as_secs(),
            })
            .collect()
    }

    pub fn approve(&mut self, code: &str) -> Result<(), String> {
        self.set_status(code, PairStatus::Approved)
    }

    pub fn reject(&mut self, code: &str) -> Result<(), String> {
        self.set_status(code, PairStatus::Rejected)
    }

    fn set_status(&mut self, code: &str, status: PairStatus) -> Result<(), String> {
        self.cleanup();
        let normalized = normalize_code(code);
        if normalized.len() != 6 {
            return Err("Código inválido".into());
        }
        let Some(request) = self.requests.iter_mut().find(|request| {
            request.code == normalized && request.status == PairStatus::Pending
        }) else {
            return Err("Código no encontrado o caducado".into());
        };
        if request.expires <= Instant::now() {
            return Err("Código no encontrado o caducado".into());
        }
        request.status = status;
        Ok(())
    }

    fn cleanup(&mut self) {
        let now = Instant::now();
        self.starts.retain(|(_, at)| now.duration_since(*at) < RATE_WINDOW);
        self.requests.retain(|request| {
            request.created.elapsed() < TTL + Duration::from_secs(60)
                && (request.status == PairStatus::Pending
                    || request.status == PairStatus::Approved
                    || request.expires > now)
        });
        for request in &mut self.requests {
            if request.status == PairStatus::Pending && request.expires <= now {
                request.status = PairStatus::Consumed;
            }
        }
    }
}

pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

pub fn display_code(code: &str) -> String {
    let normalized = normalize_code(code);
    if normalized.len() == 6 {
        format!("{}-{}", &normalized[..3], &normalized[3..])
    } else {
        normalized
    }
}

fn unique_code(existing: &[PairRequest]) -> String {
    for _ in 0..32 {
        let code = random_code();
        if !existing
            .iter()
            .any(|request| request.code == code && request.status == PairStatus::Pending)
        {
            return code;
        }
    }
    random_code()
}

fn random_code() -> String {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes
        .iter()
        .map(|byte| ALPHABET[(*byte as usize) % ALPHABET.len()] as char)
        .collect()
}

fn summarize_agent(user_agent: &str) -> String {
    let cleaned: String = user_agent
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "Dispositivo".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("tv") || lower.contains("smarttv") || lower.contains("tizen") || lower.contains("webos") {
        return "Televisor".into();
    }
    if lower.contains("android") {
        return "Android".into();
    }
    if lower.contains("iphone") || lower.contains("ipad") {
        return "iPhone o iPad".into();
    }
    if lower.contains("firefox") {
        return "Firefox".into();
    }
    if lower.contains("chrome") || lower.contains("chromium") {
        return "Chrome".into();
    }
    trimmed.chars().take(40).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigo_legible_sin_ambiguos_y_normaliza() {
        let mut hub = PairHub::default();
        let started = hub.start("10.0.0.8", "TV").unwrap();
        assert_eq!(started.code.len(), 7);
        assert_eq!(&started.code[3..4], "-");
        assert!(!started.code.contains('0'));
        assert!(!started.code.contains('O'));
        assert!(!started.code.contains('1'));
        assert!(!started.code.contains('I'));
        assert_eq!(normalize_code(&started.code.to_ascii_lowercase()), normalize_code(&started.code));
        hub.approve(&started.code.to_ascii_lowercase()).unwrap();
        match hub.poll(&started.device_id, "secreto") {
            PollResult::Approved { token } => assert_eq!(token, "secreto"),
            other => panic!("esperaba aprobado, fue {other:?}"),
        }
        assert!(matches!(hub.poll(&started.device_id, "secreto"), PollResult::Expired));
    }

    #[test]
    fn rechazo_y_codigo_invalido() {
        let mut hub = PairHub::default();
        let started = hub.start("10.0.0.9", "").unwrap();
        assert!(hub.approve("ZZZ").is_err());
        hub.reject(&started.code.replace('-', "")).unwrap();
        assert!(matches!(hub.poll(&started.device_id, "secreto"), PollResult::Expired));
        assert!(hub.pending().is_empty());
    }
}
