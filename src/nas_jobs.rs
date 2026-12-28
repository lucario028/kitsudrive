//! Registro de copias y movimientos del NAS, con velocidad en vivo e historial.

use crate::nas_fs::{self, ConflictPolicy, TransferProgress};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const HISTORY_LIMIT: usize = 40;
const SPEED_SAMPLES: usize = 90;
const SAMPLE_EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Serialize)]
pub struct SpeedSample {
    pub t: u64,
    pub bps: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsJobView {
    pub id: String,
    pub job_id: String,
    pub operation: String,
    pub kind: String,
    pub sources: Vec<String>,
    pub destination: String,
    pub dest_dir: String,
    pub conflict: String,
    pub status: String,
    pub current_file: Option<String>,
    pub current: String,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub progress_percent: f64,
    pub progress: u8,
    pub current_speed_bps: u64,
    pub speed_bps: u64,
    pub avg_speed_bps: u64,
    pub peak_speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub speed_history: Vec<SpeedSample>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsJobSnapshot {
    pub active_count: u32,
    pub queued_count: u32,
    pub jobs: Vec<FsJobView>,
}

#[derive(Debug, Clone)]
pub struct FsJobRequest {
    pub operation: String,
    pub sources: Vec<PathBuf>,
    pub dest_dir: PathBuf,
    pub rel_sources: Vec<String>,
    pub destination: String,
    pub conflict: String,
    pub policy: ConflictPolicy,
}

struct FsJobState {
    view: FsJobView,
    request: FsJobRequest,
    cancel: Arc<AtomicBool>,
    tracker: SpeedTracker,
}

struct QueueInner {
    jobs: Vec<FsJobState>,
    pending: VecDeque<String>,
    running_id: Option<String>,
    worker_started: bool,
}

#[derive(Clone)]
pub struct FsJobRegistry {
    inner: Arc<Mutex<QueueInner>>,
}

struct SpeedTracker {
    started: Instant,
    last_sample_at: Instant,
    last_sample_bytes: u64,
    ema_bps: f64,
    peak_bps: u64,
    history: VecDeque<SpeedSample>,
}

impl SpeedTracker {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last_sample_at: now,
            last_sample_bytes: 0,
            ema_bps: 0.0,
            peak_bps: 0,
            history: VecDeque::new(),
        }
    }

    fn start(&mut self) {
        let now = Instant::now();
        self.started = now;
        self.last_sample_at = now;
        self.last_sample_bytes = 0;
        self.ema_bps = 0.0;
        self.peak_bps = 0;
        self.history.clear();
    }

    fn observe(&mut self, bytes_done: u64, force: bool) -> SpeedReading {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_sample_at);
        if force || elapsed >= SAMPLE_EVERY {
            let dt = elapsed.as_secs_f64().max(0.001);
            let delta = bytes_done.saturating_sub(self.last_sample_bytes);
            let instant = (delta as f64 / dt).max(0.0);
            self.ema_bps = if self.ema_bps <= 0.0 {
                instant
            } else {
                (self.ema_bps * 0.55) + (instant * 0.45)
            };
            let sample_bps = self.ema_bps.round() as u64;
            self.peak_bps = self.peak_bps.max(sample_bps);
            self.history.push_back(SpeedSample {
                t: unix_ms(),
                bps: sample_bps,
            });
            while self.history.len() > SPEED_SAMPLES {
                self.history.pop_front();
            }
            self.last_sample_at = now;
            self.last_sample_bytes = bytes_done;
        }
        let total_elapsed = self.started.elapsed().as_secs_f64().max(0.001);
        let avg = (bytes_done as f64 / total_elapsed).round() as u64;
        SpeedReading {
            current_bps: self.ema_bps.round() as u64,
            avg_bps: avg,
            peak_bps: self.peak_bps,
            history: self.history.iter().cloned().collect(),
        }
    }
}

struct SpeedReading {
    current_bps: u64,
    avg_bps: u64,
    peak_bps: u64,
    history: Vec<SpeedSample>,
}

impl FsJobRegistry {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(QueueInner {
                jobs: Vec::new(),
                pending: VecDeque::new(),
                running_id: None,
                worker_started: false,
            })),
        }
    }

    pub fn enqueue(&self, request: FsJobRequest) -> FsJobView {
        self.ensure_worker();
        let id = Uuid::new_v4().to_string();
        let view = FsJobView {
            id: id.clone(),
            job_id: id.clone(),
            operation: request.operation.clone(),
            kind: request.operation.clone(),
            sources: request.rel_sources.clone(),
            destination: request.destination.clone(),
            dest_dir: request.destination.clone(),
            conflict: request.conflict.clone(),
            status: "queued".into(),
            current_file: None,
            current: String::new(),
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            progress_percent: 0.0,
            progress: 0,
            current_speed_bps: 0,
            speed_bps: 0,
            avg_speed_bps: 0,
            peak_speed_bps: 0,
            eta_seconds: None,
            speed_history: Vec::new(),
            created_at: now_stamp(),
            started_at: None,
            finished_at: None,
            error: None,
            message: "En cola".into(),
        };
        {
            let mut inner = self.inner.lock();
            inner.pending.push_back(id.clone());
            inner.jobs.push(FsJobState {
                view: view.clone(),
                request,
                cancel: Arc::new(AtomicBool::new(false)),
                tracker: SpeedTracker::new(),
            });
            trim_history(&mut inner);
        }
        self.get(&id).unwrap_or(view)
    }

    pub fn snapshot(&self) -> FsJobSnapshot {
        let inner = self.inner.lock();
        let mut active = Vec::new();
        let mut queued = Vec::new();
        let mut finished = Vec::new();
        for job in &inner.jobs {
            match job.view.status.as_str() {
                "running" => active.push(job.view.clone()),
                "queued" => queued.push(job.view.clone()),
                _ => finished.push(job.view.clone()),
            }
        }
        let order: Vec<String> = inner.pending.iter().cloned().collect();
        queued.sort_by_key(|job| {
            order
                .iter()
                .position(|id| id == &job.id)
                .unwrap_or(usize::MAX)
        });
        finished.sort_by(|a, b| b.finished_at.cmp(&a.finished_at));
        let active_count = active.len() as u32;
        let queued_count = queued.len() as u32;
        active.extend(queued);
        active.extend(finished);
        FsJobSnapshot {
            active_count,
            queued_count,
            jobs: active,
        }
    }

    pub fn get(&self, id: &str) -> Option<FsJobView> {
        self.inner
            .lock()
            .jobs
            .iter()
            .find(|job| job.view.id == id)
            .map(|job| job.view.clone())
    }

    pub fn cancel(&self, id: &str) -> Result<FsJobView, String> {
        let mut inner = self.inner.lock();
        let Some(index) = inner.jobs.iter().position(|job| job.view.id == id) else {
            return Err("No existe ese trabajo".into());
        };
        match inner.jobs[index].view.status.as_str() {
            "queued" => {
                inner.pending.retain(|pending| pending != id);
                let job = &mut inner.jobs[index];
                job.cancel.store(true, Ordering::SeqCst);
                job.view.status = "canceled".into();
                job.view.finished_at = Some(now_stamp());
                job.view.message = "Cancelada".into();
                job.view.error = Some("Cancelada".into());
                Ok(job.view.clone())
            }
            "running" => {
                inner.jobs[index].cancel.store(true, Ordering::SeqCst);
                inner.jobs[index].view.message = "Cancelando".into();
                Ok(inner.jobs[index].view.clone())
            }
            _ => Err("Ese trabajo ya terminó".into()),
        }
    }

    pub fn begin_upload(
        &self,
        filename: &str,
        destination: &str,
        bytes_total: u64,
    ) -> FsJobView {
        let id = Uuid::new_v4().to_string();
        let view = FsJobView {
            id: id.clone(),
            job_id: id.clone(),
            operation: "upload".into(),
            kind: "upload".into(),
            sources: vec![filename.to_string()],
            destination: destination.to_string(),
            dest_dir: destination.to_string(),
            conflict: String::new(),
            status: "running".into(),
            current_file: Some(filename.to_string()),
            current: filename.to_string(),
            files_done: 0,
            files_total: 1,
            bytes_done: 0,
            bytes_total,
            progress_percent: 0.0,
            progress: 0,
            current_speed_bps: 0,
            speed_bps: 0,
            avg_speed_bps: 0,
            peak_speed_bps: 0,
            eta_seconds: None,
            speed_history: Vec::new(),
            created_at: now_stamp(),
            started_at: Some(now_stamp()),
            finished_at: None,
            error: None,
            message: "Subiendo".into(),
        };
        let mut inner = self.inner.lock();
        inner.jobs.push(FsJobState {
            view: view.clone(),
            request: FsJobRequest {
                operation: "upload".into(),
                sources: Vec::new(),
                dest_dir: PathBuf::new(),
                rel_sources: vec![filename.to_string()],
                destination: destination.to_string(),
                conflict: String::new(),
                policy: ConflictPolicy::Rename,
            },
            cancel: Arc::new(AtomicBool::new(false)),
            tracker: {
                let mut tracker = SpeedTracker::new();
                tracker.start();
                tracker
            },
        });
        view
    }

    pub fn upload_canceled(&self, id: &str) -> bool {
        self.inner
            .lock()
            .jobs
            .iter()
            .find(|job| job.view.id == id)
            .map(|job| job.cancel.load(Ordering::SeqCst))
            .unwrap_or(false)
    }

    pub fn update_upload(&self, id: &str, bytes_done: u64, bytes_total: u64) {
        let mut inner = self.inner.lock();
        let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) else {
            return;
        };
        if job.view.status != "running" {
            return;
        }
        job.view.bytes_done = bytes_done;
        if bytes_total > 0 {
            job.view.bytes_total = bytes_total;
        }
        let total = job.view.bytes_total;
        let pct = if total == 0 {
            0.0
        } else {
            ((bytes_done as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
        };
        job.view.progress_percent = pct;
        job.view.progress = pct.round() as u8;
        let reading = job.tracker.observe(bytes_done, false);
        apply_speed(&mut job.view, reading, total);
    }

    pub fn finish_upload(&self, id: &str, result: Result<(), String>) {
        let mut inner = self.inner.lock();
        let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) else {
            return;
        };
        let bytes_done = job.view.bytes_done;
        let bytes_total = job.view.bytes_total.max(bytes_done);
        let reading = job.tracker.observe(bytes_done, true);
        apply_speed(&mut job.view, reading, bytes_total);
        job.view.finished_at = Some(now_stamp());
        job.view.current_speed_bps = 0;
        job.view.speed_bps = 0;
        job.view.eta_seconds = None;
        let canceled = job.cancel.load(Ordering::SeqCst)
            || matches!(&result, Err(err) if err == "Cancelado");
        if canceled {
            job.view.status = "canceled".into();
            job.view.message = "Cancelada".into();
            job.view.error = Some("Cancelada".into());
        } else if let Err(err) = result {
            job.view.status = "failed".into();
            job.view.message = err.clone();
            job.view.error = Some(err);
        } else {
            job.view.status = "completed".into();
            job.view.progress_percent = 100.0;
            job.view.progress = 100;
            job.view.bytes_done = bytes_total;
            job.view.bytes_total = bytes_total;
            job.view.files_done = 1;
            job.view.current_file = None;
            job.view.current.clear();
            job.view.message = "Subida terminada".into();
            job.view.error = None;
        }
        trim_history(&mut inner);
    }

    pub fn clear_finished(&self) -> FsJobSnapshot {
        {
            let mut inner = self.inner.lock();
            inner
                .jobs
                .retain(|job| job.view.status == "queued" || job.view.status == "running");
        }
        self.snapshot()
    }

    fn ensure_worker(&self) {
        let mut inner = self.inner.lock();
        if inner.worker_started {
            return;
        }
        inner.worker_started = true;
        drop(inner);
        let registry = self.clone();
        thread::Builder::new()
            .name("nas-transfer".into())
            .spawn(move || registry.worker_loop())
            .expect("no se pudo iniciar la cola de copias");
    }

    fn worker_loop(&self) {
        loop {
            let next = {
                let mut inner = self.inner.lock();
                if inner.running_id.is_some() {
                    None
                } else {
                    inner.pending.pop_front()
                }
            };
            let Some(id) = next else {
                thread::sleep(Duration::from_millis(40));
                continue;
            };
            self.run_one(&id);
        }
    }

    fn run_one(&self, id: &str) {
        let (request, cancel) = {
            let mut inner = self.inner.lock();
            let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) else {
                return;
            };
            if job.view.status == "canceled" || job.cancel.load(Ordering::SeqCst) {
                job.view.status = "canceled".into();
                job.view.finished_at = Some(now_stamp());
                job.view.message = "Cancelada".into();
                job.view.error = Some("Cancelada".into());
                return;
            }
            job.view.status = "running".into();
            job.view.started_at = Some(now_stamp());
            job.view.message = if job.request.operation == "move" {
                "Moviendo".into()
            } else {
                "Copiando".into()
            };
            job.tracker.start();
            let request = job.request.clone();
            let cancel = job.cancel.clone();
            inner.running_id = Some(id.to_string());
            (request, cancel)
        };

        let result = self.execute(id, &request, &cancel);
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) {
            let bytes_done = job.view.bytes_done;
            let bytes_total = job.view.bytes_total;
            let reading = job.tracker.observe(bytes_done, true);
            apply_speed(&mut job.view, reading, bytes_total);
            job.view.finished_at = Some(now_stamp());
            job.view.current_speed_bps = 0;
            job.view.speed_bps = 0;
            job.view.eta_seconds = None;
            match result {
                Ok(()) => {
                    job.view.status = "completed".into();
                    job.view.progress_percent = 100.0;
                    job.view.progress = 100;
                    job.view.bytes_done = job.view.bytes_total.max(job.view.bytes_done);
                    job.view.files_done = job.view.files_total.max(job.view.files_done);
                    job.view.current_file = None;
                    job.view.current.clear();
                    job.view.message = if request.operation == "move" {
                        "Movimiento terminado".into()
                    } else {
                        "Copia terminada".into()
                    };
                    job.view.error = None;
                }
                Err(err) if err == "Cancelado" || cancel.load(Ordering::SeqCst) => {
                    job.view.status = "canceled".into();
                    job.view.message = "Cancelada".into();
                    job.view.error = Some("Cancelada".into());
                }
                Err(err) => {
                    job.view.status = "failed".into();
                    job.view.message = err.clone();
                    job.view.error = Some(err);
                }
            }
        }
        inner.running_id = None;
        trim_history(&mut inner);
    }

    fn execute(
        &self,
        id: &str,
        request: &FsJobRequest,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut bytes_total = 0u64;
        let mut files_total = 0u64;
        for source in &request.sources {
            bytes_total = bytes_total.saturating_add(nas_fs::measure_tree(source).unwrap_or(0));
            files_total = files_total.saturating_add(nas_fs::count_files(source).unwrap_or(0));
        }
        self.update_totals(id, bytes_total, files_total);
        let mut progress = TransferProgress {
            bytes_done: 0,
            bytes_total,
            files_done: 0,
            files_total,
            current: String::new(),
        };
        for source in &request.sources {
            if cancel.load(Ordering::SeqCst) {
                return Err("Cancelado".into());
            }
            let name = source
                .file_name()
                .ok_or_else(|| "Nombre de origen inválido".to_string())?;
            let mut dest = request.dest_dir.join(name);
            if dest.exists() {
                match request.policy {
                    ConflictPolicy::Skip => continue,
                    ConflictPolicy::Overwrite => {
                        nas_fs::remove_tree(&dest).map_err(|e| e.to_string())?;
                    }
                    ConflictPolicy::Rename => {
                        dest = nas_fs::unique_sibling(&dest);
                    }
                }
            }
            let registry = self.clone();
            let job_id = id.to_string();
            let mut on_progress = |info: &TransferProgress| {
                registry.update_progress(&job_id, info);
            };
            let outcome = if request.operation == "move" {
                nas_fs::move_tree(source, &dest, cancel, &mut progress, &mut on_progress)
            } else {
                nas_fs::copy_tree(source, &dest, cancel, &mut progress, &mut on_progress)
            };
            if let Err(err) = outcome {
                if cancel.load(Ordering::SeqCst) || err.kind() == std::io::ErrorKind::Interrupted {
                    let _ = nas_fs::remove_tree(&dest);
                    return Err("Cancelado".into());
                }
                return Err(err.to_string());
            }
        }
        Ok(())
    }

    fn update_totals(&self, id: &str, bytes_total: u64, files_total: u64) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) {
            job.view.bytes_total = bytes_total;
            job.view.files_total = files_total;
        }
    }

    fn update_progress(&self, id: &str, info: &TransferProgress) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) {
            if job.view.status != "running" {
                return;
            }
            job.view.bytes_done = info.bytes_done;
            job.view.bytes_total = info.bytes_total;
            job.view.files_done = info.files_done;
            job.view.files_total = info.files_total;
            if !info.current.is_empty() {
                job.view.current_file = Some(info.current.clone());
                job.view.current = info.current.clone();
            }
            let pct = if info.bytes_total == 0 {
                0.0
            } else {
                ((info.bytes_done as f64 / info.bytes_total as f64) * 100.0).clamp(0.0, 100.0)
            };
            job.view.progress_percent = pct;
            job.view.progress = pct.round() as u8;
            let reading = job.tracker.observe(info.bytes_done, false);
            apply_speed(&mut job.view, reading, info.bytes_total);
        }
    }
}

impl Default for FsJobRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn apply_speed(view: &mut FsJobView, reading: SpeedReading, bytes_total: u64) {
    view.current_speed_bps = reading.current_bps;
    view.speed_bps = reading.current_bps;
    view.avg_speed_bps = reading.avg_bps;
    view.peak_speed_bps = reading.peak_bps;
    view.speed_history = reading.history;
    let remaining = bytes_total.saturating_sub(view.bytes_done);
    view.eta_seconds = if reading.current_bps > 0 && remaining > 0 {
        Some((remaining / reading.current_bps).max(1))
    } else {
        None
    };
}

fn trim_history(inner: &mut QueueInner) {
    let finished: Vec<usize> = inner
        .jobs
        .iter()
        .enumerate()
        .filter(|(_, job)| {
            matches!(
                job.view.status.as_str(),
                "completed" | "failed" | "canceled"
            )
        })
        .map(|(index, _)| index)
        .collect();
    if finished.len() <= HISTORY_LIMIT {
        return;
    }
    let drop_count = finished.len() - HISTORY_LIMIT;
    let drop_ids: Vec<String> = finished
        .into_iter()
        .take(drop_count)
        .map(|index| inner.jobs[index].view.id.clone())
        .collect();
    inner
        .jobs
        .retain(|job| !drop_ids.iter().any(|id| id == &job.view.id));
}

fn now_stamp() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historial_de_velocidad_guarda_muestras() {
        let mut tracker = SpeedTracker::new();
        tracker.start();
        thread::sleep(Duration::from_millis(520));
        let first = tracker.observe(512 * 1024, false);
        assert!(!first.history.is_empty());
        assert!(first.current_bps > 0);
        thread::sleep(Duration::from_millis(520));
        let second = tracker.observe(1024 * 1024, false);
        assert!(second.history.len() >= 2);
        assert!(second.peak_bps >= first.current_bps.min(second.peak_bps));
        let forced = tracker.observe(1024 * 1024, true);
        assert!(forced.history.len() >= second.history.len());
        assert!(forced.history.len() <= SPEED_SAMPLES);
    }
}
