//! Cola global de descompresión: un solo proceso a la vez, con progreso en vivo.

use crate::extract::{
    collect_parts, extract_with_passwords_progress, extract_with_preferred_password_progress,
    waiting_for_parts, ExtractError, ExtractLiveProgress,
};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use uuid::Uuid;

const HISTORY_LIMIT: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractSource {
    Manual,
    Auto,
}

impl ExtractSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePasswordMode {
    Preferred,
    VaultFirst,
}

#[derive(Debug, Clone)]
pub struct ExtractEnqueue {
    pub archive: PathBuf,
    pub dest: PathBuf,
    pub archive_path: String,
    pub destination: String,
    pub source: ExtractSource,
    pub password: Option<String>,
    pub vault: Vec<String>,
    pub password_mode: QueuePasswordMode,
    pub delete_after: bool,
    pub nas_root: Option<PathBuf>,
    pub create_subfolder: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtractJobView {
    pub id: String,
    pub job_id: String,
    pub archive_name: String,
    pub archive_path: String,
    pub path: String,
    pub destination: String,
    pub dest_dir: String,
    pub source: String,
    pub status: String,
    pub queue_position: Option<u32>,
    pub tool: Option<String>,
    pub progress_percent: f64,
    pub current_file: Option<String>,
    pub files_extracted: u64,
    pub files_total: Option<u64>,
    pub bytes_extracted: u64,
    pub bytes_total: Option<u64>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub message: String,
    pub create_subfolder: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtractQueueSnapshot {
    pub max_concurrent: u32,
    pub active_count: u32,
    pub queued_count: u32,
    pub jobs: Vec<ExtractJobView>,
}

struct ExtractJobState {
    view: ExtractJobView,
    request: ExtractEnqueue,
    cancel: Arc<AtomicBool>,
}

struct QueueInner {
    jobs: Vec<ExtractJobState>,
    pending: VecDeque<String>,
    running_id: Option<String>,
    worker_started: bool,
}

#[derive(Clone)]
pub struct ExtractQueue {
    inner: Arc<Mutex<QueueInner>>,
}

impl ExtractQueue {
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

    pub fn enqueue(&self, request: ExtractEnqueue) -> ExtractJobView {
        self.ensure_worker();
        let id = Uuid::new_v4().to_string();
        let archive_name = Path::new(&request.archive_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(request.archive_path.as_str())
            .to_string();
        let view = ExtractJobView {
            id: id.clone(),
            job_id: id.clone(),
            archive_name,
            archive_path: request.archive_path.clone(),
            path: request.archive_path.clone(),
            destination: request.destination.clone(),
            dest_dir: request.destination.clone(),
            source: request.source.as_str().to_string(),
            status: "queued".into(),
            queue_position: None,
            tool: None,
            progress_percent: 0.0,
            current_file: None,
            files_extracted: 0,
            files_total: None,
            bytes_extracted: 0,
            bytes_total: None,
            created_at: now_stamp(),
            started_at: None,
            finished_at: None,
            error: None,
            message: "En cola".into(),
            create_subfolder: request.create_subfolder,
        };
        {
            let mut inner = self.inner.lock();
            inner.pending.push_back(id.clone());
            inner.jobs.push(ExtractJobState {
                view: view.clone(),
                request,
                cancel: Arc::new(AtomicBool::new(false)),
            });
            refresh_positions(&mut inner);
            trim_history(&mut inner);
        }
        self.snapshot()
            .jobs
            .into_iter()
            .find(|job| job.id == id)
            .unwrap_or(view)
    }

    pub fn snapshot(&self) -> ExtractQueueSnapshot {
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
        queued.sort_by_key(|job| job.queue_position.unwrap_or(u32::MAX));
        finished.sort_by(|a, b| b.finished_at.cmp(&a.finished_at));
        let active_count = active.len() as u32;
        let queued_count = queued.len() as u32;
        active.extend(queued);
        active.extend(finished);
        ExtractQueueSnapshot {
            max_concurrent: 1,
            active_count,
            queued_count,
            jobs: active,
        }
    }

    pub fn get(&self, id: &str) -> Option<ExtractJobView> {
        self.inner
            .lock()
            .jobs
            .iter()
            .find(|job| job.view.id == id)
            .map(|job| job.view.clone())
    }

    pub fn cancel(&self, id: &str) -> Result<ExtractJobView, String> {
        let mut inner = self.inner.lock();
        let Some(index) = inner.jobs.iter().position(|job| job.view.id == id) else {
            return Err("No existe esa extracción".into());
        };
        let status = inner.jobs[index].view.status.clone();
        match status.as_str() {
            "queued" => {
                inner.pending.retain(|pending| pending != id);
                let job = &mut inner.jobs[index];
                job.cancel.store(true, Ordering::SeqCst);
                job.view.status = "canceled".into();
                job.view.queue_position = None;
                job.view.finished_at = Some(now_stamp());
                job.view.message = "Cancelada".into();
                job.view.error = Some("Cancelada".into());
                refresh_positions(&mut inner);
                Ok(inner.jobs[index].view.clone())
            }
            "running" => {
                inner.jobs[index].cancel.store(true, Ordering::SeqCst);
                inner.jobs[index].view.message = "Cancelando".into();
                Ok(inner.jobs[index].view.clone())
            }
            _ => Err("Esa extracción ya terminó".into()),
        }
    }

    pub fn clear_finished(&self) -> ExtractQueueSnapshot {
        {
            let mut inner = self.inner.lock();
            inner.jobs.retain(|job| {
                job.view.status == "queued" || job.view.status == "running"
            });
        }
        self.snapshot()
    }

    pub fn wait_for(&self, id: &str, timeout: Duration) -> Option<ExtractJobView> {
        let start = std::time::Instant::now();
        loop {
            if let Some(job) = self.get(id) {
                if matches!(
                    job.status.as_str(),
                    "completed" | "failed" | "canceled"
                ) {
                    return Some(job);
                }
            } else {
                return None;
            }
            if start.elapsed() > timeout {
                return self.get(id);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn ensure_worker(&self) {
        let mut inner = self.inner.lock();
        if inner.worker_started {
            return;
        }
        inner.worker_started = true;
        drop(inner);
        let queue = self.clone();
        thread::Builder::new()
            .name("extract-queue".into())
            .spawn(move || queue.worker_loop())
            .expect("no se pudo iniciar la cola de descompresión");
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
                return;
            }
            job.view.status = "running".into();
            job.view.queue_position = None;
            job.view.started_at = Some(now_stamp());
            job.view.message = "Descomprimiendo".into();
            let request = job.request.clone();
            let cancel = job.cancel.clone();
            inner.running_id = Some(id.to_string());
            refresh_positions(&mut inner);
            (request, cancel)
        };

        let result = self.execute(&request, id, &cancel);
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) {
            job.view.finished_at = Some(now_stamp());
            job.view.queue_position = None;
            job.view.current_file = None;
            match result {
                Ok(()) => {
                    job.view.status = "completed".into();
                    job.view.progress_percent = 100.0;
                    job.view.message = "Descompresión terminada".into();
                    job.view.error = None;
                }
                Err(ExtractError::Canceled) => {
                    job.view.status = "canceled".into();
                    job.view.message = "Cancelada".into();
                    job.view.error = Some("Cancelada".into());
                }
                Err(err) => {
                    job.view.status = "failed".into();
                    job.view.message = err.to_string();
                    job.view.error = Some(err.to_string());
                }
            }
        }
        inner.running_id = None;
        refresh_positions(&mut inner);
        trim_history(&mut inner);
    }

    fn execute(
        &self,
        request: &ExtractEnqueue,
        id: &str,
        cancel: &AtomicBool,
    ) -> Result<(), ExtractError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(ExtractError::Canceled);
        }
        let parent = request.archive.parent().unwrap_or(request.archive.as_path());
        let sibling_names: Vec<String> = fs::read_dir(parent)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(|name| name.to_string()))
            .collect();
        if waiting_for_parts(&request.archive, &sibling_names) {
            return Err(ExtractError::Message(
                "Faltan partes del archivo comprimido".into(),
            ));
        }
        fs::create_dir_all(&request.dest).map_err(|e| ExtractError::Message(e.to_string()))?;
        let dest = request
            .dest
            .canonicalize()
            .unwrap_or_else(|_| request.dest.clone());
        if let Some(root) = &request.nas_root {
            if !path_inside(root, &dest) {
                return Err(ExtractError::Message(
                    "La carpeta destino sale de la raíz del NAS".into(),
                ));
            }
        }
        let queue = self.clone();
        let job_id = id.to_string();
        let progress = move |live: ExtractLiveProgress| {
            queue.update_progress(&job_id, live);
        };
        let outcome = match request.password_mode {
            QueuePasswordMode::Preferred => extract_with_preferred_password_progress(
                &request.archive,
                &dest,
                request.password.as_deref(),
                &request.vault,
                Some(&progress),
                Some(cancel),
            ),
            QueuePasswordMode::VaultFirst => extract_with_passwords_progress(
                &request.archive,
                &dest,
                &request.vault,
                Some(&progress),
                Some(cancel),
            ),
        };
        outcome?;
        if request.delete_after {
            for part in collect_parts(&request.archive).parts {
                if request
                    .nas_root
                    .as_ref()
                    .is_none_or(|root| path_inside(root, &part))
                {
                    let _ = fs::remove_file(part);
                }
            }
        }
        Ok(())
    }

    fn update_progress(&self, id: &str, live: ExtractLiveProgress) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.view.id == id) {
            if job.view.status != "running" {
                return;
            }
            if !live.tool.is_empty() {
                job.view.tool = Some(live.tool);
            }
            job.view.progress_percent = live.progress_percent.clamp(0.0, 100.0);
            if live.current_file.is_some() {
                job.view.current_file = live.current_file;
            }
            job.view.files_extracted = live.files_extracted;
            if live.files_total.is_some() {
                job.view.files_total = live.files_total;
            }
            job.view.bytes_extracted = live.bytes_extracted;
            if live.bytes_total.is_some() {
                job.view.bytes_total = live.bytes_total;
            }
        }
    }
}

impl Default for ExtractQueue {
    fn default() -> Self {
        Self::new()
    }
}

fn refresh_positions(inner: &mut QueueInner) {
    let order: HashMap<String, u32> = inner
        .pending
        .iter()
        .enumerate()
        .map(|(index, id)| (id.clone(), (index as u32) + 1))
        .collect();
    for job in &mut inner.jobs {
        if job.view.status == "queued" {
            job.view.queue_position = order.get(&job.view.id).copied();
        } else {
            job.view.queue_position = None;
        }
    }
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

fn path_inside(root: &Path, path: &Path) -> bool {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    path.starts_with(root)
}
