//! Presencia en vivo: quién navega y quién está reproduciendo.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const STALE_SECS: u64 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresenceBeat {
    pub client_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub device_label: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub current_path: String,
    #[serde(default)]
    pub media_title: String,
    #[serde(default)]
    pub media_path: String,
    #[serde(default)]
    pub position_sec: f64,
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default)]
    pub stream_mode: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PresenceUser {
    pub client_id: String,
    pub user_id: String,
    pub user_name: String,
    pub device_label: String,
    pub ip: String,
    pub state: String,
    pub section: String,
    pub current_path: String,
    pub media_title: String,
    pub media_path: String,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub stream_mode: String,
    pub last_seen: u64,
    pub streaming: bool,
}

#[derive(Debug, Clone)]
struct PresenceEntry {
    user: PresenceUser,
    last_heartbeat: u64,
    last_stream: u64,
}

#[derive(Default)]
pub struct PresenceHub {
    inner: Mutex<HashMap<String, PresenceEntry>>,
}

impl PresenceHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn heartbeat(&self, beat: PresenceBeat, ip: &str) {
        let client_id = beat.client_id.trim();
        if client_id.is_empty() {
            return;
        }
        let now = unix_now();
        let state = normalize_state(&beat.state);
        let mut inner = self.inner.lock().unwrap();
        let entry = inner.entry(client_id.to_string()).or_insert_with(|| PresenceEntry {
            user: PresenceUser {
                client_id: client_id.to_string(),
                user_id: String::new(),
                user_name: String::new(),
                device_label: String::new(),
                ip: String::new(),
                state: "browsing".into(),
                section: String::new(),
                current_path: String::new(),
                media_title: String::new(),
                media_path: String::new(),
                position_sec: 0.0,
                duration_sec: 0.0,
                stream_mode: String::new(),
                last_seen: now,
                streaming: false,
            },
            last_heartbeat: 0,
            last_stream: 0,
        });
        entry.last_heartbeat = now;
        entry.user.user_id = beat.user_id;
        entry.user.user_name = if beat.user_name.trim().is_empty() {
            "Invitado".into()
        } else {
            beat.user_name
        };
        entry.user.device_label = beat.device_label;
        entry.user.ip = ip.to_string();
        entry.user.state = state;
        entry.user.section = beat.section;
        entry.user.current_path = beat.current_path;
        entry.user.media_title = beat.media_title;
        entry.user.media_path = beat.media_path;
        entry.user.position_sec = beat.position_sec.max(0.0);
        entry.user.duration_sec = beat.duration_sec.max(0.0);
        entry.user.stream_mode = beat.stream_mode;
        entry.user.last_seen = now;
        entry.user.streaming = matches!(entry.user.state.as_str(), "streaming" | "paused");
    }

    pub fn note_stream(&self, ip: &str, media_path: &str, stream_mode: &str) {
        let ip = ip.trim();
        if ip.is_empty() {
            return;
        }
        let now = unix_now();
        let mut inner = self.inner.lock().unwrap();
        if let Some(entry) = inner.values_mut().find(|entry| entry.user.ip == ip && entry.last_heartbeat + STALE_SECS >= now)
        {
            entry.last_stream = now;
            entry.user.last_seen = now;
            if !media_path.is_empty() && entry.user.media_path.is_empty() {
                entry.user.media_path = media_path.to_string();
                entry.user.media_title = media_path.rsplit('/').next().unwrap_or(media_path).to_string();
            }
            if entry.user.stream_mode.is_empty() {
                entry.user.stream_mode = stream_mode.to_string();
            }
            if entry.user.state == "browsing" {
                entry.user.state = "streaming".into();
            }
            entry.user.streaming = true;
            return;
        }
        let key = format!("stream:{ip}");
        let entry = inner.entry(key.clone()).or_insert_with(|| PresenceEntry {
            user: PresenceUser {
                client_id: key,
                user_id: String::new(),
                user_name: "Reproductor".into(),
                device_label: "Red".into(),
                ip: ip.to_string(),
                state: "streaming".into(),
                section: "Archivos".into(),
                current_path: String::new(),
                media_title: String::new(),
                media_path: String::new(),
                position_sec: 0.0,
                duration_sec: 0.0,
                stream_mode: stream_mode.to_string(),
                last_seen: now,
                streaming: true,
            },
            last_heartbeat: 0,
            last_stream: now,
        });
        entry.last_stream = now;
        entry.user.last_seen = now;
        entry.user.streaming = true;
        entry.user.state = "streaming".into();
        if !media_path.is_empty() {
            entry.user.media_path = media_path.to_string();
            entry.user.media_title = media_path.rsplit('/').next().unwrap_or(media_path).to_string();
        }
        if !stream_mode.is_empty() {
            entry.user.stream_mode = stream_mode.to_string();
        }
    }

    pub fn snapshot(&self) -> serde_json::Value {
        let now = unix_now();
        let mut inner = self.inner.lock().unwrap();
        inner.retain(|_, entry| {
            now.saturating_sub(entry.last_heartbeat.max(entry.last_stream)) <= STALE_SECS
        });
        let mut users: Vec<PresenceUser> = inner
            .values()
            .map(|entry| {
                let mut user = entry.user.clone();
                let stream_fresh = now.saturating_sub(entry.last_stream) <= STALE_SECS && entry.last_stream > 0;
                user.streaming = stream_fresh || matches!(user.state.as_str(), "streaming" | "paused");
                if user.streaming && user.state == "browsing" {
                    user.state = "streaming".into();
                }
                user
            })
            .collect();
        users.sort_by(|a, b| b.streaming.cmp(&a.streaming).then(b.last_seen.cmp(&a.last_seen)));
        let streaming_count = users.iter().filter(|user| user.streaming).count();
        let browsing_count = users.len().saturating_sub(streaming_count);
        serde_json::json!({
            "streaming_count": streaming_count,
            "browsing_count": browsing_count,
            "total_count": users.len(),
            "users": users,
        })
    }
}

fn normalize_state(state: &str) -> String {
    match state.trim() {
        "streaming" => "streaming".into(),
        "paused" => "paused".into(),
        _ => "browsing".into(),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordena_streameando_antes_que_navegando() {
        let hub = PresenceHub::new();
        hub.heartbeat(
            PresenceBeat {
                client_id: "a".into(),
                user_id: "1".into(),
                user_name: "Sala".into(),
                device_label: "LG TV".into(),
                state: "browsing".into(),
                section: "Archivos".into(),
                current_path: "disco1".into(),
                media_title: String::new(),
                media_path: String::new(),
                position_sec: 0.0,
                duration_sec: 0.0,
                stream_mode: String::new(),
            },
            "10.0.0.2",
        );
        hub.heartbeat(
            PresenceBeat {
                client_id: "b".into(),
                user_id: "2".into(),
                user_name: "Luk".into(),
                device_label: "PC".into(),
                state: "streaming".into(),
                section: "Archivos".into(),
                current_path: "disco1/Anime".into(),
                media_title: "cap.mkv".into(),
                media_path: "disco1/Anime/cap.mkv".into(),
                position_sec: 12.0,
                duration_sec: 100.0,
                stream_mode: "Remux".into(),
            },
            "10.0.0.3",
        );
        let snap = hub.snapshot();
        assert_eq!(snap["streaming_count"], 1);
        assert_eq!(snap["browsing_count"], 1);
        assert_eq!(snap["users"][0]["user_name"], "Luk");
        hub.note_stream("10.0.0.9", "disco1/peli.mkv", "Directo");
        let snap = hub.snapshot();
        assert_eq!(snap["streaming_count"], 2);
    }
}
