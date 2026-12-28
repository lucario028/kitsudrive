//! Sesiones HLS bajo demanda para Safari, iPadOS e iOS.

use crate::media;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const HLS_ROOT: &str = "/tmp/openlist-descargas-hls";
const IDLE_TTL: Duration = Duration::from_secs(120);

pub fn default_root() -> PathBuf {
    std::env::var_os("OPENLIST_HLS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(HLS_ROOT))
}

struct HlsSession {
    dir: PathBuf,
    child: Child,
    last_access: Instant,
}

#[derive(Clone)]
pub struct HlsRegistry {
    root: PathBuf,
    sessions: Arc<Mutex<HashMap<String, HlsSession>>>,
}

impl HlsRegistry {
    pub fn new(root: PathBuf) -> Self {
        let _ = fs::create_dir_all(&root);
        Self {
            root,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn start(
        &self,
        source: &Path,
        audio_index: usize,
        start: f64,
        video_codec: &str,
        transcode: bool,
    ) -> Result<String, String> {
        self.stop_all();
        self.cleanup_idle();
        let id = Uuid::new_v4().to_string();
        let dir = self.root.join(&id);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let playlist = dir.join("index.m3u8");
        let args = media::hls_args(
            source,
            audio_index,
            start,
            video_codec,
            transcode,
            &playlist,
            "seg_%05d.ts",
        );
        let child = Command::new(media::ffmpeg_bin())
            .args(&args)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
        self.sessions.lock().insert(
            id.clone(),
            HlsSession {
                dir,
                child,
                last_access: Instant::now(),
            },
        );
        Ok(id)
    }

    pub fn wait_ready(&self, id: &str, timeout: Duration) -> Result<PathBuf, String> {
        let dir = self.session_dir(id)?;
        let playlist = dir.join("index.m3u8");
        let started = Instant::now();
        while started.elapsed() < timeout {
            if playlist.is_file() && first_segment_ready(&dir) {
                self.touch(id);
                return Ok(playlist);
            }
            if self.ffmpeg_exited(id) && !(playlist.is_file() && first_segment_ready(&dir)) {
                return Err("ffmpeg no pudo preparar la lista HLS".into());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        Err("La lista HLS tardó demasiado en aparecer".into())
    }

    pub fn playlist_path(&self, id: &str) -> Option<PathBuf> {
        self.touch(id);
        let dir = self.session_dir(id).ok()?;
        let path = dir.join("index.m3u8");
        path.is_file().then_some(path)
    }

    pub fn segment_path(&self, id: &str, name: &str) -> Option<PathBuf> {
        if !media::hls_segment_name_ok(name) {
            return None;
        }
        self.touch(id);
        let dir = self.session_dir(id).ok()?;
        let path = dir.join(name);
        path.is_file().then_some(path)
    }

    pub fn stop(&self, id: &str) {
        if let Some(session) = self.sessions.lock().remove(id) {
            kill_session(session);
        }
    }

    pub fn stop_all(&self) {
        let ids: Vec<String> = self.sessions.lock().keys().cloned().collect();
        for id in ids {
            self.stop(&id);
        }
    }

    pub fn cleanup_idle(&self) {
        let stale: Vec<String> = self
            .sessions
            .lock()
            .iter()
            .filter(|(_, session)| session.last_access.elapsed() > IDLE_TTL)
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            self.stop(&id);
        }
        if let Ok(entries) = fs::read_dir(&self.root) {
            let live: Vec<String> = self.sessions.lock().keys().cloned().collect();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !live.iter().any(|id| id == &name) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
    }

    fn session_dir(&self, id: &str) -> Result<PathBuf, String> {
        if Uuid::parse_str(id).is_err() {
            return Err("Sesión HLS inválida".into());
        }
        self.sessions
            .lock()
            .get(id)
            .map(|session| session.dir.clone())
            .ok_or_else(|| "No existe esa sesión HLS".into())
    }

    fn touch(&self, id: &str) {
        if let Some(session) = self.sessions.lock().get_mut(id) {
            session.last_access = Instant::now();
        }
    }

    fn ffmpeg_exited(&self, id: &str) -> bool {
        let mut sessions = self.sessions.lock();
        let Some(session) = sessions.get_mut(id) else {
            return true;
        };
        matches!(session.child.try_wait(), Ok(Some(_)))
    }
}

fn first_segment_ready(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .map(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                media::hls_segment_name_ok(&name)
                    && entry.metadata().map(|meta| meta.len() > 0).unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn kill_session(mut session: HlsSession) {
    let _ = session.child.kill();
    let _ = session.child.wait();
    let _ = fs::remove_dir_all(&session.dir);
}

impl Drop for HlsRegistry {
    fn drop(&mut self) {
        if Arc::strong_count(&self.sessions) == 1 {
            self.stop_all();
        }
    }
}
