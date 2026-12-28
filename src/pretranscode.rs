//! Pre-transcodificación completa a un MP4 temporal, con progreso y cancelación.

use crate::media;
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct PretranscodeView {
    pub id: String,
    pub path: String,
    pub audio: usize,
    pub status: String,
    pub progress_percent: f64,
    pub duration: f64,
    pub bytes: u64,
    pub error: Option<String>,
}

struct Job {
    view: PretranscodeView,
    output: PathBuf,
    cancel: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
}

#[derive(Clone)]
pub struct PretranscodeRegistry {
    cache_dir: PathBuf,
    jobs: Arc<Mutex<HashMap<String, Job>>>,
}

impl PretranscodeRegistry {
    pub fn new(cache_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&cache_dir);
        Self {
            cache_dir,
            jobs: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn start(&self, source: PathBuf, rel_path: String, audio: usize) -> Result<PretranscodeView, String> {
        if !source.is_file() {
            return Err("Esa ruta no es un archivo".into());
        }
        fs::create_dir_all(&self.cache_dir).map_err(|e| e.to_string())?;
        let tracks = media::probe_tracks(&source)?;
        let duration = tracks
            .video
            .as_ref()
            .map(|video| video.duration)
            .unwrap_or(0.0)
            .max(0.0);
        let id = Uuid::new_v4().to_string();
        let output = self.cache_dir.join(format!("{id}.mp4"));
        let view = PretranscodeView {
            id: id.clone(),
            path: rel_path,
            audio,
            status: "running".into(),
            progress_percent: 0.0,
            duration,
            bytes: 0,
            error: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicU32::new(0));
        self.jobs.lock().insert(
            id.clone(),
            Job {
                view: view.clone(),
                output: output.clone(),
                cancel: cancel.clone(),
                pid: pid.clone(),
            },
        );
        let registry = self.clone();
        thread::Builder::new()
            .name("pretranscode".into())
            .spawn(move || registry.run(id, source, audio, output, duration, cancel, pid))
            .map_err(|e| e.to_string())?;
        Ok(view)
    }

    pub fn get(&self, id: &str) -> Option<PretranscodeView> {
        self.jobs.lock().get(id).map(|job| {
            let mut view = job.view.clone();
            if let Ok(meta) = fs::metadata(&job.output) {
                view.bytes = meta.len();
            }
            view
        })
    }

    pub fn output_path(&self, id: &str) -> Option<PathBuf> {
        let jobs = self.jobs.lock();
        let job = jobs.get(id)?;
        if job.view.status == "completed" && job.output.is_file() {
            Some(job.output.clone())
        } else {
            None
        }
    }

    pub fn cancel(&self, id: &str) -> Result<PretranscodeView, String> {
        let mut jobs = self.jobs.lock();
        let Some(job) = jobs.get_mut(id) else {
            return Err("No existe ese trabajo".into());
        };
        if job.view.status == "completed" || job.view.status == "failed" || job.view.status == "canceled" {
            return Ok(job.view.clone());
        }
        job.cancel.store(true, Ordering::SeqCst);
        let pid = job.pid.load(Ordering::SeqCst);
        if pid > 0 {
            let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
        }
        job.view.status = "canceled".into();
        job.view.error = Some("Cancelada".into());
        let output = job.output.clone();
        let view = job.view.clone();
        drop(jobs);
        let _ = fs::remove_file(output);
        Ok(view)
    }

    fn run(
        &self,
        id: String,
        source: PathBuf,
        audio: usize,
        output: PathBuf,
        duration: f64,
        cancel: Arc<AtomicBool>,
        pid_slot: Arc<AtomicU32>,
    ) {
        let result = transcode_file(&source, &output, audio, duration, &cancel, &pid_slot, |percent| {
            if let Some(job) = self.jobs.lock().get_mut(&id) {
                if job.view.status == "running" {
                    job.view.progress_percent = percent;
                }
            }
        });
        let mut jobs = self.jobs.lock();
        let Some(job) = jobs.get_mut(&id) else {
            let _ = fs::remove_file(&output);
            return;
        };
        if cancel.load(Ordering::SeqCst) || job.view.status == "canceled" {
            job.view.status = "canceled".into();
            job.view.error = Some("Cancelada".into());
            let _ = fs::remove_file(&output);
            return;
        }
        match result {
            Ok(()) => {
                job.view.status = "completed".into();
                job.view.progress_percent = 100.0;
                job.view.bytes = fs::metadata(&output).map(|meta| meta.len()).unwrap_or(0);
                job.view.error = None;
            }
            Err(err) => {
                job.view.status = "failed".into();
                job.view.error = Some(err);
                let _ = fs::remove_file(&output);
            }
        }
    }
}

fn transcode_file(
    source: &Path,
    output: &Path,
    audio: usize,
    duration: f64,
    cancel: &AtomicBool,
    pid_slot: &AtomicU32,
    mut on_progress: impl FnMut(f64),
) -> Result<(), String> {
    let mut child = Command::new(media::ffmpeg_bin())
        .args([
            "-hide_banner",
            "-nostdin",
            "-y",
            "-i",
        ])
        .arg(source)
        .args([
            "-map",
            "0:v:0",
            "-map",
            &format!("0:a:{audio}?"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "23",
            "-c:a",
            "aac",
            "-ac",
            "2",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
    pid_slot.store(child.id(), Ordering::SeqCst);
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                break;
            }
            if let Some(raw) = line.strip_prefix("out_time_ms=") {
                if let Ok(ms) = raw.trim().parse::<f64>() {
                    let seconds = ms / 1_000_000.0;
                    let percent = if duration > 0.2 {
                        ((seconds / duration) * 100.0).clamp(0.0, 99.0)
                    } else {
                        0.0
                    };
                    on_progress(percent);
                }
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    pid_slot.store(0, Ordering::SeqCst);
    if cancel.load(Ordering::SeqCst) {
        return Err("Cancelada".into());
    }
    if !status.success() {
        return Err("ffmpeg no pudo pre-transcodificar el video".into());
    }
    if !output.is_file() {
        return Err("No se creó el archivo pre-transcodificado".into());
    }
    Ok(())
}
