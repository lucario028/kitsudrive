use crate::extract::{
    classify_path, default_extract_dir, waiting_for_parts, ArchiveRole, ExtractError,
};
use crate::extract_queue::{ExtractEnqueue, ExtractQueue, ExtractSource, QueuePasswordMode};
use crate::gdrive::{profile_key, DriveClient, DriveEndpoints};
use crate::gdrive_oauth::TokenSet;
use crate::kumoyami::{KumoClient, KumoEndpoints};
use crate::models::{
    sanitize_relative, AuthMode, ConnectionProfile, DownloadQueue, DownloadTask,
    ExistingFilePolicy, ExtractStatus, QueueStartMode, QueuesState, SourceKind, TaskStatus,
};
use crate::queue_schedule::schedule_active_at;
use crate::rate_limit::{kbps_to_bps, Pace, QueueRateLimiter};
use crate::openlist::OpenListClient;
use crate::persist::{self, StorePaths};
use crate::recursive::QueuedFile;
use crate::vault;
use futures_util::StreamExt;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;
use uuid::Uuid;

const MAX_RETRIES: u32 = 4;
const PROGRESS_FLUSH: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub struct DownloadManager {
    inner: Arc<ManagerInner>,
}

struct ManagerInner {
    queues: Mutex<Vec<DownloadQueue>>,
    paths: StorePaths,
    persist_enabled: bool,
    runtime: tokio::runtime::Handle,
    clients: Mutex<HashMap<String, OpenListClient>>,
    drive_clients: Mutex<HashMap<String, DriveClient>>,
    drive_endpoints: Mutex<DriveEndpoints>,
    kumo_clients: Mutex<HashMap<String, KumoClient>>,
    kumo_endpoints: Mutex<KumoEndpoints>,
    profiles: Mutex<Vec<ConnectionProfile>>,
    active_drive_profile: Mutex<Option<Uuid>>,
    active_kumo_profile: Mutex<Option<Uuid>>,
    workers: Mutex<HashMap<Uuid, Arc<QueueWorker>>>,
    persist_lock: Mutex<()>,
    extract_queue: ExtractQueue,
}

struct QueueWorker {
    notify: Notify,
    stop: AtomicBool,
    max_parallel: AtomicU64,
    paused: AtomicBool,
    inflight: Mutex<HashMap<Uuid, Arc<TaskControl>>>,
    limiter: Arc<QueueRateLimiter>,
}

struct TaskControl {
    pause: AtomicBool,
    cancel: AtomicBool,
}

impl DownloadManager {
    pub fn new(paths: StorePaths, persist_enabled: bool, runtime: tokio::runtime::Handle) -> Self {
        let queues = if persist_enabled {
            persist::load_queues(&paths).queues
        } else {
            Vec::new()
        };
        let config = persist::load_config(&paths);
        let manager = Self {
            inner: Arc::new(ManagerInner {
                queues: Mutex::new(queues),
                paths,
                persist_enabled,
                runtime,
                clients: Mutex::new(HashMap::new()),
                drive_clients: Mutex::new(HashMap::new()),
                drive_endpoints: Mutex::new(DriveEndpoints::default()),
                kumo_clients: Mutex::new(HashMap::new()),
                kumo_endpoints: Mutex::new(KumoEndpoints::default()),
                profiles: Mutex::new(config.profiles),
                active_drive_profile: Mutex::new(config.last_drive_profile_id),
                active_kumo_profile: Mutex::new(config.last_kumo_profile_id),
                workers: Mutex::new(HashMap::new()),
                persist_lock: Mutex::new(()),
                extract_queue: ExtractQueue::new(),
            }),
        };
        manager.spawn_all_workers();
        manager.spawn_extract_loop();
        manager.apply_queue_schedules();
        manager.spawn_schedule_loop();
        manager
    }

    pub fn extract_queue(&self) -> ExtractQueue {
        self.inner.extract_queue.clone()
    }

    pub fn snapshot(&self) -> Vec<DownloadQueue> {
        self.inner.queues.lock().clone()
    }

    pub fn queue(&self, id: Uuid) -> Option<DownloadQueue> {
        self.inner
            .queues
            .lock()
            .iter()
            .find(|q| q.id == id)
            .cloned()
    }

    pub fn create_queue(&self, mut queue: DownloadQueue) -> Uuid {
        queue.max_parallel = DownloadQueue::clamp_parallel(queue.max_parallel);
        queue.normalize_schedule();
        self.apply_start_policy(&mut queue, chrono::Local::now());
        let id = queue.id;
        self.inner.queues.lock().push(queue);
        self.spawn_worker(id);
        self.persist();
        id
    }

    pub fn rename_queue(&self, id: Uuid, name: String) {
        if let Some(q) = self.inner.queues.lock().iter_mut().find(|q| q.id == id) {
            q.name = name;
        }
        self.persist();
    }

    pub fn update_queue<F: FnOnce(&mut DownloadQueue)>(&self, id: Uuid, f: F) {
        let mut queues = self.inner.queues.lock();
        if let Some(q) = queues.iter_mut().find(|q| q.id == id) {
            f(q);
            q.max_parallel = DownloadQueue::clamp_parallel(q.max_parallel);
            q.normalize_schedule();
            if let Some(worker) = self.inner.workers.lock().get(&id) {
                worker
                    .max_parallel
                    .store(q.max_parallel as u64, Ordering::SeqCst);
                worker.paused.store(q.paused, Ordering::SeqCst);
                worker
                    .limiter
                    .set_limit_bps(kbps_to_bps(q.speed_limit_kbps));
                worker.notify.notify_waiters();
            }
        }
        drop(queues);
        self.persist();
    }

    pub fn set_max_parallel(&self, id: Uuid, max_parallel: usize) {
        self.update_queue(id, |q| {
            q.max_parallel = DownloadQueue::clamp_parallel(max_parallel);
        });
    }

    pub fn set_destination(&self, id: Uuid, dest: PathBuf) {
        self.update_queue(id, |q| q.dest_dir = dest);
    }

    pub fn pause_queue(&self, id: Uuid) {
        self.update_queue(id, |q| {
            q.paused = true;
            q.schedule_override = false;
            if q.start_mode == QueueStartMode::Scheduled && q.schedule_window_open {
                q.schedule_user_hold = true;
            }
            for task in &mut q.tasks {
                if task.status.is_active() || task.status == TaskStatus::Pending {
                    if task.status.is_active() {
                        // el trabajador marcará Paused al detenerse
                    } else {
                        task.status = TaskStatus::Paused;
                    }
                }
            }
        });
        if let Some(worker) = self.inner.workers.lock().get(&id).cloned() {
            worker.paused.store(true, Ordering::SeqCst);
            for control in worker.inflight.lock().values() {
                control.pause.store(true, Ordering::SeqCst);
            }
            worker.notify.notify_waiters();
        }
    }

    pub fn resume_queue(&self, id: Uuid) {
        let outside_window = self
            .queue(id)
            .map(|queue| queue.start_mode == QueueStartMode::Scheduled && !queue.schedule_window_open)
            .unwrap_or(false);
        self.resume_queue_inner(id, outside_window);
    }

    fn resume_queue_inner(&self, id: Uuid, schedule_override: bool) {
        self.update_queue(id, |q| {
            q.paused = false;
            q.schedule_user_hold = false;
            q.schedule_override = schedule_override;
            for task in &mut q.tasks {
                if task.status == TaskStatus::Paused {
                    task.status = TaskStatus::Pending;
                }
            }
        });
        if let Some(worker) = self.inner.workers.lock().get(&id) {
            worker.paused.store(false, Ordering::SeqCst);
            worker.notify.notify_waiters();
        }
    }

    pub fn delete_queue(&self, id: Uuid) {
        if let Some(worker) = self.inner.workers.lock().remove(&id) {
            worker.stop.store(true, Ordering::SeqCst);
            for control in worker.inflight.lock().values() {
                control.cancel.store(true, Ordering::SeqCst);
            }
            worker.notify.notify_waiters();
        }
        self.inner.queues.lock().retain(|q| q.id != id);
        self.persist();
    }

    pub fn clear_completed(&self, id: Uuid) {
        self.update_queue(id, |q| {
            q.tasks.retain(|t| {
                !matches!(
                    t.status,
                    TaskStatus::Completed | TaskStatus::Skipped | TaskStatus::Cancelled
                )
            });
        });
    }

    pub fn set_profiles(&self, profiles: Vec<ConnectionProfile>) {
        *self.inner.profiles.lock() = profiles;
    }

    pub fn set_kumo_endpoints(&self, endpoints: KumoEndpoints) {
        *self.inner.kumo_endpoints.lock() = endpoints;
        self.inner.kumo_clients.lock().clear();
    }

    pub fn set_active_kumo_profile(&self, id: Option<Uuid>) {
        *self.inner.active_kumo_profile.lock() = id;
    }

    pub fn invalidate_kumo_clients(&self) {
        self.inner.kumo_clients.lock().clear();
    }

    pub fn set_drive_endpoints(&self, endpoints: DriveEndpoints) {
        *self.inner.drive_endpoints.lock() = endpoints;
        self.inner.drive_clients.lock().clear();
    }

    pub fn set_active_drive_profile(&self, id: Option<Uuid>) {
        *self.inner.active_drive_profile.lock() = id;
    }

    pub fn invalidate_drive_clients(&self) {
        self.inner.drive_clients.lock().clear();
    }

    pub fn enqueue_files(
        &self,
        queue_id: Uuid,
        files: Vec<QueuedFile>,
        password: String,
        base_url: String,
        auth: AuthMode,
        profile_id: Option<Uuid>,
    ) {
        let drive_profile = *self.inner.active_drive_profile.lock();
        let kumo_profile = *self.inner.active_kumo_profile.lock();
        self.update_queue(queue_id, |q| {
            let has_openlist = files.iter().any(|f| f.source == SourceKind::OpenList);
            let has_drive = files.iter().any(|f| f.source == SourceKind::GoogleDrive);
            let has_kumo = files.iter().any(|f| f.source == SourceKind::KumoYami);
            if has_openlist && (!base_url.is_empty()) {
                if q.base_url.is_empty() {
                    q.base_url = base_url.clone();
                    q.auth = auth.clone();
                    q.profile_id = profile_id;
                }
            }
            if has_drive && q.drive_profile_id.is_none() {
                q.drive_profile_id = profile_id.or(drive_profile);
            }
            if has_kumo && q.kumo_profile_id.is_none() {
                q.kumo_profile_id = profile_id.or(kumo_profile);
            }
            for file in files {
                let relative = sanitize_relative(&file.relative_path);
                if relative.is_empty() {
                    continue;
                }
                let exists = q.tasks.iter().any(|t| {
                    t.remote_path == file.remote_path
                        && t.source == file.source
                        && !matches!(
                            t.status,
                            TaskStatus::Completed | TaskStatus::Skipped | TaskStatus::Cancelled
                        )
                });
                if exists {
                    continue;
                }
                let mut task = DownloadTask::new(
                    file.remote_path,
                    relative,
                    file.size,
                    file.sign,
                    password.clone(),
                );
                task.source = file.source;
                task.resource_key = file.resource_key;
                task.mime_type = file.mime_type;
                q.tasks.push(task);
            }
            if q.start_mode == QueueStartMode::Manual && q.paused {
                q.paused = true;
            }
        });
        if let Some(queue) = self.queue(queue_id) {
            if queue.start_mode == QueueStartMode::Manual && queue.paused {
                if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
                    worker.paused.store(true, Ordering::SeqCst);
                }
            }
        }
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            worker.notify.notify_waiters();
        }
    }

    pub fn pause_task(&self, queue_id: Uuid, task_id: Uuid) {
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            if let Some(control) = worker.inflight.lock().get(&task_id) {
                control.pause.store(true, Ordering::SeqCst);
            }
        }
        self.update_queue(queue_id, |q| {
            if let Some(task) = q.tasks.iter_mut().find(|t| t.id == task_id) {
                if !task.status.is_terminal() {
                    task.status = TaskStatus::Paused;
                    task.speed_bps = 0.0;
                }
            }
        });
    }

    pub fn resume_task(&self, queue_id: Uuid, task_id: Uuid) {
        self.update_queue(queue_id, |q| {
            if q.paused {
                q.paused = false;
            }
            if let Some(task) = q.tasks.iter_mut().find(|t| t.id == task_id) {
                if matches!(
                    task.status,
                    TaskStatus::Paused | TaskStatus::Failed | TaskStatus::Cancelled
                ) {
                    task.status = TaskStatus::Pending;
                    task.error = None;
                }
            }
        });
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            worker.paused.store(false, Ordering::SeqCst);
            worker.notify.notify_waiters();
        }
    }

    pub fn cancel_task(&self, queue_id: Uuid, task_id: Uuid) {
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            if let Some(control) = worker.inflight.lock().get(&task_id) {
                control.cancel.store(true, Ordering::SeqCst);
            }
        }
        self.update_queue(queue_id, |q| {
            if let Some(task) = q.tasks.iter_mut().find(|t| t.id == task_id) {
                if !matches!(task.status, TaskStatus::Completed | TaskStatus::Skipped) {
                    task.status = TaskStatus::Cancelled;
                    task.speed_bps = 0.0;
                }
            }
        });
    }

    pub fn retry_task(&self, queue_id: Uuid, task_id: Uuid) {
        self.resume_task(queue_id, task_id);
    }

    pub fn retry_failed(&self, queue_id: Uuid) {
        self.update_queue(queue_id, |q| {
            for task in &mut q.tasks {
                if task.status == TaskStatus::Failed {
                    task.status = TaskStatus::Pending;
                    task.error = None;
                }
            }
        });
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            worker.notify.notify_waiters();
        }
    }

    pub fn persist_now(&self) {
        self.persist();
    }

    pub fn retry_extract(&self, queue_id: Uuid, task_id: Uuid) -> bool {
        let mut found = false;
        self.update_queue(queue_id, |queue| {
            if let Some(task) = queue.tasks.iter_mut().find(|task| task.id == task_id) {
                if matches!(task.status, TaskStatus::Completed | TaskStatus::Skipped) {
                    task.extract_status = ExtractStatus::Pending;
                    task.extract_error = None;
                    found = true;
                }
            }
        });
        found
    }

    fn spawn_extract_loop(&self) {
        let manager = self.clone();
        self.inner.runtime.spawn(async move {
            loop {
                manager.tick_extract().await;
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        });
    }

    async fn tick_extract(&self) {
        let config = persist::load_config(&self.inner.paths);
        let jobs = self.collect_extract_jobs(&config);
        let mut queued = Vec::new();
        for job in jobs {
            if let Some(ready) = self.prepare_extract_job(job) {
                queued.push(ready);
            }
        }
        for ready in queued {
            self.finish_extract_job(ready).await;
        }
    }

    fn collect_extract_jobs(&self, config: &crate::models::AppConfig) -> Vec<ExtractJob> {
        let queues = self.inner.queues.lock();
        let mut jobs = Vec::new();
        for queue in queues.iter() {
            let auto = queue.auto_extract.unwrap_or(config.default_auto_extract);
            for task in &queue.tasks {
                if !matches!(task.status, TaskStatus::Completed | TaskStatus::Skipped) {
                    continue;
                }
                let archive = queue.dest_dir.join(&task.relative_path);
                let Some(role) = classify_path(&archive) else {
                    continue;
                };
                if matches!(role, ArchiveRole::Secondary { .. }) {
                    continue;
                }
                let wanted = match task.extract_status {
                    ExtractStatus::Pending | ExtractStatus::WaitingParts => true,
                    ExtractStatus::None => auto,
                    _ => false,
                };
                if !wanted {
                    continue;
                }
                jobs.push(ExtractJob {
                    queue_id: queue.id,
                    task_id: task.id,
                    archive,
                    extract_dir: queue
                        .extract_dir
                        .clone()
                        .or_else(|| config.default_extract_dir.clone()),
                    delete_after: queue
                        .delete_archive_after_extract
                        .unwrap_or(config.default_delete_archive_after_extract),
                    sibling_names: sibling_archive_names(queue, task),
                });
            }
        }
        jobs
    }

    fn prepare_extract_job(&self, job: ExtractJob) -> Option<ReadyExtract> {
        if waiting_for_parts(&job.archive, &job.sibling_names) {
            self.set_extract_status(
                job.queue_id,
                job.task_id,
                ExtractStatus::WaitingParts,
                None,
                None,
            );
            return None;
        }
        if !job.archive.exists() {
            self.set_extract_status(
                job.queue_id,
                job.task_id,
                ExtractStatus::Failed,
                None,
                Some("No se encontró el archivo descargado".into()),
            );
            return None;
        }
        let create_subfolder = job.extract_dir.is_none();
        let dest = job
            .extract_dir
            .clone()
            .unwrap_or_else(|| default_extract_dir(&job.archive));
        let archive_name = job
            .archive
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("archivo")
            .to_string();
        let queued = self.inner.extract_queue.enqueue(ExtractEnqueue {
            archive: job.archive.clone(),
            dest: dest.clone(),
            archive_path: archive_name,
            destination: dest.display().to_string(),
            source: ExtractSource::Auto,
            password: None,
            vault: vault::password_list(&self.inner.paths),
            password_mode: QueuePasswordMode::VaultFirst,
            delete_after: job.delete_after,
            nas_root: None,
            create_subfolder,
        });
        self.set_extract_status(
            job.queue_id,
            job.task_id,
            ExtractStatus::Queued,
            None,
            None,
        );
        Some(ReadyExtract {
            queue_id: job.queue_id,
            task_id: job.task_id,
            dest,
            job_id: queued.id,
        })
    }

    async fn finish_extract_job(&self, ready: ReadyExtract) {
        let queue = self.inner.extract_queue.clone();
        let job_id = ready.job_id.clone();
        let queue_id = ready.queue_id;
        let task_id = ready.task_id;
        let manager = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            loop {
                if let Some(job) = queue.get(&job_id) {
                    if job.status == "running" {
                        manager.set_extract_status(
                            queue_id,
                            task_id,
                            ExtractStatus::Extracting,
                            None,
                            None,
                        );
                    }
                    if matches!(job.status.as_str(), "completed" | "failed" | "canceled") {
                        return job;
                    }
                } else {
                    return crate::extract_queue::ExtractJobView {
                        id: job_id.clone(),
                        job_id: job_id.clone(),
                        archive_name: String::new(),
                        archive_path: String::new(),
                        path: String::new(),
                        destination: String::new(),
                        dest_dir: String::new(),
                        source: "auto".into(),
                        status: "failed".into(),
                        queue_position: None,
                        tool: None,
                        progress_percent: 0.0,
                        current_file: None,
                        files_extracted: 0,
                        files_total: None,
                        bytes_extracted: 0,
                        bytes_total: None,
                        created_at: String::new(),
                        started_at: None,
                        finished_at: None,
                        error: Some("La extracción desapareció de la cola".into()),
                        message: "La extracción desapareció de la cola".into(),
                        create_subfolder: true,
                    };
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        })
        .await;
        let job = match result {
            Ok(job) => job,
            Err(err) => {
                self.set_extract_status(
                    ready.queue_id,
                    ready.task_id,
                    ExtractStatus::Failed,
                    None,
                    Some(err.to_string()),
                );
                return;
            }
        };
        match job.status.as_str() {
            "completed" => {
                self.set_extract_status(
                    ready.queue_id,
                    ready.task_id,
                    ExtractStatus::Done,
                    Some(ready.dest),
                    None,
                );
            }
            "canceled" => {
                self.set_extract_status(
                    ready.queue_id,
                    ready.task_id,
                    ExtractStatus::Failed,
                    None,
                    Some("Cancelada".into()),
                );
            }
            _ => {
                let message = job.error.unwrap_or(job.message);
                if message.to_lowercase().contains("contraseña")
                    || message.contains("password")
                    || message == ExtractError::NeedsPassword.to_string()
                {
                    self.set_extract_status(
                        ready.queue_id,
                        ready.task_id,
                        ExtractStatus::NeedsPassword,
                        None,
                        Some("Error / Requiere contraseña".into()),
                    );
                } else {
                    self.set_extract_status(
                        ready.queue_id,
                        ready.task_id,
                        ExtractStatus::Failed,
                        None,
                        Some(message),
                    );
                }
            }
        }
    }

    fn set_extract_status(
        &self,
        queue_id: Uuid,
        task_id: Uuid,
        status: ExtractStatus,
        path: Option<PathBuf>,
        error: Option<String>,
    ) {
        let mut changed = false;
        {
            let mut queues = self.inner.queues.lock();
            if let Some(queue) = queues.iter_mut().find(|queue| queue.id == queue_id) {
                if let Some(task) = queue.tasks.iter_mut().find(|task| task.id == task_id) {
                    if task.extract_status != status
                        || task.extract_path != path
                        || task.extract_error != error
                    {
                        task.extract_status = status;
                        task.extract_path = path;
                        task.extract_error = error;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.persist();
        }
    }

    fn spawn_all_workers(&self) {
        let ids: Vec<Uuid> = self.inner.queues.lock().iter().map(|q| q.id).collect();
        for id in ids {
            self.spawn_worker(id);
        }
    }

    fn spawn_schedule_loop(&self) {
        let manager = self.clone();
        self.inner.runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                manager.apply_queue_schedules();
            }
        });
    }

    pub fn apply_queue_schedules(&self) {
        self.apply_queue_schedules_at(chrono::Local::now());
    }

    pub fn apply_queue_schedules_at(&self, now: chrono::DateTime<chrono::Local>) {
        let ids: Vec<Uuid> = self
            .inner
            .queues
            .lock()
            .iter()
            .filter(|queue| queue.start_mode == QueueStartMode::Scheduled)
            .map(|queue| queue.id)
            .collect();
        for id in ids {
            let snapshot = match self.queue(id) {
                Some(queue) => queue,
                None => continue,
            };
            let active = schedule_active_at(
                &snapshot.schedule_start,
                &snapshot.schedule_end,
                &snapshot.schedule_days,
                now,
            );
            self.update_queue(id, |queue| queue.schedule_window_open = active);
            let snapshot = match self.queue(id) {
                Some(queue) => queue,
                None => continue,
            };
            if active {
                if snapshot.schedule_override {
                    self.update_queue(id, |queue| queue.schedule_override = false);
                }
                if !snapshot.schedule_user_hold && snapshot.paused {
                    self.resume_queue_inner(id, false);
                }
            } else if snapshot.schedule_override {
                continue;
            } else {
                if snapshot.schedule_user_hold {
                    self.update_queue(id, |queue| queue.schedule_user_hold = false);
                }
                if !snapshot.paused {
                    self.pause_queue_from_schedule(id);
                }
            }
        }
    }

    fn pause_queue_from_schedule(&self, id: Uuid) {
        self.update_queue(id, |q| {
            q.paused = true;
            q.schedule_override = false;
            q.schedule_user_hold = false;
            for task in &mut q.tasks {
                if task.status.is_active() || task.status == TaskStatus::Pending {
                    if task.status.is_active() {
                    } else {
                        task.status = TaskStatus::Paused;
                    }
                }
            }
        });
        if let Some(worker) = self.inner.workers.lock().get(&id).cloned() {
            worker.paused.store(true, Ordering::SeqCst);
            for control in worker.inflight.lock().values() {
                control.pause.store(true, Ordering::SeqCst);
            }
            worker.notify.notify_waiters();
        }
    }

    fn apply_start_policy(&self, queue: &mut DownloadQueue, now: chrono::DateTime<chrono::Local>) {
        let _ = self;
        queue.normalize_schedule();
        match queue.start_mode {
            QueueStartMode::Auto => {}
            QueueStartMode::Manual => {
                queue.paused = true;
            }
            QueueStartMode::Scheduled => {
                let active = schedule_active_at(
                    &queue.schedule_start,
                    &queue.schedule_end,
                    &queue.schedule_days,
                    now,
                );
                queue.schedule_window_open = active;
                if !active {
                    queue.paused = true;
                }
            }
        }
    }

    fn hold_manual_if_drained(&self, id: Uuid) {
        let Some(queue) = self.queue(id) else {
            return;
        };
        if queue.start_mode != QueueStartMode::Manual || queue.paused || queue.has_unfinished_tasks()
        {
            return;
        }
        self.pause_queue(id);
    }

    pub fn sync_queue_mode(&self, id: Uuid) {
        let Some(mut queue) = self.queue(id) else {
            return;
        };
        queue.normalize_schedule();
        match queue.start_mode {
            QueueStartMode::Auto => {
                self.update_queue(id, |item| {
                    item.schedule_user_hold = false;
                    item.schedule_override = false;
                });
            }
            QueueStartMode::Manual => {
                if !queue.has_unfinished_tasks() || queue.paused {
                    self.pause_queue(id);
                }
            }
            QueueStartMode::Scheduled => {
                self.apply_queue_schedules();
            }
        }
    }

    fn spawn_worker(&self, queue_id: Uuid) {
        let mut workers = self.inner.workers.lock();
        if workers.contains_key(&queue_id) {
            return;
        }
        let queue = self
            .inner
            .queues
            .lock()
            .iter()
            .find(|q| q.id == queue_id)
            .cloned();
        let Some(queue) = queue else { return };
        let worker = Arc::new(QueueWorker {
            notify: Notify::new(),
            stop: AtomicBool::new(false),
            max_parallel: AtomicU64::new(queue.max_parallel as u64),
            paused: AtomicBool::new(queue.paused),
            inflight: Mutex::new(HashMap::new()),
            limiter: QueueRateLimiter::new(kbps_to_bps(queue.speed_limit_kbps)),
        });
        workers.insert(queue_id, worker.clone());
        drop(workers);
        let manager = self.clone();
        self.inner.runtime.spawn(async move {
            manager.queue_loop(queue_id, worker).await;
        });
    }

    async fn queue_loop(&self, queue_id: Uuid, worker: Arc<QueueWorker>) {
        loop {
            if worker.stop.load(Ordering::SeqCst) {
                break;
            }
            if !worker.paused.load(Ordering::SeqCst) {
                self.try_start_tasks(queue_id, &worker).await;
            }
            tokio::select! {
                _ = worker.notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
    }

    async fn try_start_tasks(&self, queue_id: Uuid, worker: &Arc<QueueWorker>) {
        loop {
            if worker.stop.load(Ordering::SeqCst) || worker.paused.load(Ordering::SeqCst) {
                return;
            }
            let max = worker.max_parallel.load(Ordering::SeqCst) as usize;
            let inflight = worker.inflight.lock().len();
            if inflight >= max {
                return;
            }
            let next = {
                let mut queues = self.inner.queues.lock();
                let Some(queue) = queues.iter_mut().find(|q| q.id == queue_id) else {
                    return;
                };
                if queue.paused {
                    return;
                }
                queue
                    .tasks
                    .iter_mut()
                    .find(|t| t.status == TaskStatus::Pending)
                    .map(|t| {
                        t.status = TaskStatus::Resolving;
                        t.clone()
                    })
            };
            let Some(task) = next else { return };
            let control = Arc::new(TaskControl {
                pause: AtomicBool::new(false),
                cancel: AtomicBool::new(false),
            });
            worker.inflight.lock().insert(task.id, control.clone());
            let manager = self.clone();
            let worker_cloned = worker.clone();
            let task_id = task.id;
            self.inner.runtime.spawn(async move {
                manager.run_task(queue_id, task, control).await;
                worker_cloned.inflight.lock().remove(&task_id);
                worker_cloned.notify.notify_waiters();
            });
        }
    }

    async fn run_task(&self, queue_id: Uuid, task: DownloadTask, control: Arc<TaskControl>) {
        let result = self.download_with_retries(queue_id, &task, &control).await;
        let mut queues = self.inner.queues.lock();
        if let Some(queue) = queues.iter_mut().find(|q| q.id == queue_id) {
            if let Some(slot) = queue.tasks.iter_mut().find(|t| t.id == task.id) {
                match result {
                    Ok(TaskOutcome::Completed { downloaded }) => {
                        slot.status = TaskStatus::Completed;
                        slot.downloaded = downloaded;
                        slot.speed_bps = 0.0;
                        slot.error = None;
                    }
                    Ok(TaskOutcome::Skipped { size }) => {
                        slot.status = TaskStatus::Skipped;
                        slot.downloaded = size;
                        slot.size = size.max(slot.size);
                        slot.speed_bps = 0.0;
                    }
                    Ok(TaskOutcome::Paused { downloaded }) => {
                        slot.status = TaskStatus::Paused;
                        slot.downloaded = downloaded;
                        slot.speed_bps = 0.0;
                    }
                    Ok(TaskOutcome::Cancelled) => {
                        slot.status = TaskStatus::Cancelled;
                        slot.speed_bps = 0.0;
                    }
                    Err(err) => {
                        if control.cancel.load(Ordering::SeqCst) {
                            slot.status = TaskStatus::Cancelled;
                        } else if control.pause.load(Ordering::SeqCst) || queue.paused {
                            slot.status = TaskStatus::Paused;
                        } else {
                            slot.status = TaskStatus::Failed;
                            slot.error = Some(err);
                        }
                        slot.speed_bps = 0.0;
                    }
                }
            }
        }
        drop(queues);
        self.hold_manual_if_drained(queue_id);
        self.persist();
        if let Some(worker) = self.inner.workers.lock().get(&queue_id) {
            worker.inflight.lock().remove(&task.id);
            worker.notify.notify_waiters();
        }
    }

    async fn download_with_retries(
        &self,
        queue_id: Uuid,
        task: &DownloadTask,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let mut last_err = String::new();
        for attempt in 0..=MAX_RETRIES {
            if control.cancel.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Cancelled);
            }
            if control.pause.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Paused {
                    downloaded: self.current_downloaded(queue_id, task.id),
                });
            }
            match self.download_once(queue_id, task, control).await {
                Ok(outcome) => return Ok(outcome),
                Err(err) => {
                    last_err = err;
                    self.update_task(queue_id, task.id, |t| {
                        t.retries = attempt + 1;
                        t.error = Some(last_err.clone());
                    });
                    if attempt < MAX_RETRIES {
                        tokio::time::sleep(Duration::from_millis(400 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(last_err)
    }

    async fn download_once(
        &self,
        queue_id: Uuid,
        task: &DownloadTask,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let queue = self
            .queue(queue_id)
            .ok_or_else(|| "La cola ya no existe".to_string())?;
        if task.source == SourceKind::GoogleDrive {
            return self
                .download_drive_once(queue_id, task, control, &queue)
                .await;
        }
        if task.source == SourceKind::KumoYami {
            return self
                .download_kumo_once(queue_id, task, control, &queue)
                .await;
        }
        if queue.base_url.is_empty() {
            return Err("La cola no tiene una conexión OpenList asociada".into());
        }
        let client = self.client_for(&queue).await.map_err(|e| e.to_string())?;
        let dest_path = queue.dest_dir.join(&task.relative_path);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("No se pudo crear {}: {e}", parent.display()))?;
        }

        let info = client
            .get(&task.remote_path, &task.password)
            .await
            .map_err(|e| e.to_string())?;
        let expected = if info.entry.size > 0 {
            info.entry.size
        } else {
            task.size
        };
        self.update_task(queue_id, task.id, |t| {
            if expected > 0 {
                t.size = expected;
            }
            t.status = TaskStatus::Downloading;
        });

        let final_path = resolve_existing_path(&dest_path, expected, queue.existing_policy).await?;
        if final_path != dest_path && queue.existing_policy == ExistingFilePolicy::SkipIfComplete {
            if file_complete(&dest_path, expected).await {
                return Ok(TaskOutcome::Skipped {
                    size: expected.max(file_size(&dest_path).await.unwrap_or(0)),
                });
            }
        }
        if queue.existing_policy == ExistingFilePolicy::SkipIfComplete
            && file_complete(&dest_path, expected).await
        {
            return Ok(TaskOutcome::Skipped {
                size: expected.max(file_size(&dest_path).await.unwrap_or(0)),
            });
        }

        let part_path = part_path_for(&final_path);
        let mut existing = file_size(&part_path).await.unwrap_or(0);
        if queue.existing_policy == ExistingFilePolicy::Overwrite
            && existing > 0
            && expected > 0
            && existing >= expected
        {
            existing = 0;
            let _ = fs::remove_file(&part_path).await;
        }

        let mut urls = Vec::new();
        let primary = client.resolve_download_url(&info);
        urls.push(primary);
        let sign = if !info.sign.is_empty() {
            info.sign.clone()
        } else if !task.sign.is_empty() {
            task.sign.clone()
        } else {
            info.entry.sign.clone()
        };
        let fallback = client.fallback_download_url(&task.remote_path, &sign);
        if !urls.contains(&fallback) {
            urls.push(fallback);
        }
        let proxy = client.proxy_download_url(&task.remote_path, &sign);
        if !urls.contains(&proxy) {
            urls.push(proxy);
        }

        let mut last_err = "No se pudo iniciar la descarga".to_string();
        for url in urls {
            match self
                .stream_to_part(
                    queue_id, task.id, &client, &url, &part_path, existing, expected, control,
                )
                .await
            {
                Ok(outcome) => {
                    if matches!(outcome, TaskOutcome::Completed { .. }) {
                        atomic_rename(&part_path, &final_path).await?;
                    }
                    return Ok(outcome);
                }
                Err(err) => {
                    last_err = err;
                    existing = file_size(&part_path).await.unwrap_or(0);
                }
            }
        }
        Err(last_err)
    }

    async fn stream_to_part(
        &self,
        queue_id: Uuid,
        task_id: Uuid,
        client: &OpenListClient,
        url: &str,
        part_path: &Path,
        existing: u64,
        expected: u64,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let headers = client.download_headers_for(url, Some(existing)).await;
        let resp = client
            .download_http()
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| format!("Error de red: {e}"))?;
        let status = resp.status();
        if status.as_u16() == 416 && expected > 0 && existing >= expected {
            return Ok(TaskOutcome::Completed {
                downloaded: existing,
            });
        }
        if !status.is_success() && status.as_u16() != 206 {
            return Err(format!("HTTP {status} al descargar"));
        }

        let resume = status.as_u16() == 206 && existing > 0;
        let mut file = if resume {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(part_path)
                .await
                .map_err(|e| format!("No se pudo abrir {}: {e}", part_path.display()))?
        } else {
            if existing > 0 {
                // El servidor ignoró Range: reiniciar.
            }
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(part_path)
                .await
                .map_err(|e| format!("No se pudo crear {}: {e}", part_path.display()))?
        };

        let mut downloaded = if resume { existing } else { 0 };
        self.update_task(queue_id, task_id, |t| {
            t.downloaded = downloaded;
            t.status = TaskStatus::Downloading;
        });

        let mut stream = resp.bytes_stream();
        let mut window_start = Instant::now();
        let mut window_bytes = 0u64;
        let mut last_flush = Instant::now();
        let mut ema_speed = 0.0f64;

        while let Some(chunk) = stream.next().await {
            if control.cancel.load(Ordering::SeqCst) {
                file.flush().await.ok();
                return Ok(TaskOutcome::Cancelled);
            }
            if control.pause.load(Ordering::SeqCst) {
                file.flush().await.ok();
                return Ok(TaskOutcome::Paused { downloaded });
            }
            let chunk = chunk.map_err(|e| format!("Corte de descarga: {e}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Error de escritura: {e}"))?;
            downloaded += chunk.len() as u64;
            window_bytes += chunk.len() as u64;
            match self.pace_queue(queue_id, chunk.len() as u64, control).await {
                Pace::Ready => {}
                Pace::Paused => {
                    file.flush().await.ok();
                    return Ok(TaskOutcome::Paused { downloaded });
                }
                Pace::Cancelled => {
                    file.flush().await.ok();
                    return Ok(TaskOutcome::Cancelled);
                }
            }
            let elapsed = window_start.elapsed();
            if elapsed >= Duration::from_millis(400) {
                let instant = window_bytes as f64 / elapsed.as_secs_f64();
                ema_speed = if ema_speed == 0.0 {
                    instant
                } else {
                    ema_speed * 0.6 + instant * 0.4
                };
                window_start = Instant::now();
                window_bytes = 0;
            }
            if last_flush.elapsed() >= PROGRESS_FLUSH {
                let speed = ema_speed;
                self.update_task(queue_id, task_id, |t| {
                    t.downloaded = downloaded;
                    t.speed_bps = speed;
                    t.status = TaskStatus::Downloading;
                });
                last_flush = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("Error al vaciar buffer: {e}"))?;
        drop(file);

        if expected > 0 && downloaded < expected {
            return Err(format!(
                "Descarga incompleta: {downloaded} de {expected} bytes"
            ));
        }
        Ok(TaskOutcome::Completed { downloaded })
    }

    async fn download_drive_once(
        &self,
        queue_id: Uuid,
        task: &DownloadTask,
        control: &TaskControl,
        queue: &DownloadQueue,
    ) -> Result<TaskOutcome, String> {
        let client = self.drive_client_for(queue).await?;
        let dest_path = queue.dest_dir.join(&task.relative_path);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("No se pudo crear {}: {e}", parent.display()))?;
        }

        let resolved = client
            .resolve_item(
                &task.remote_path,
                if task.resource_key.is_empty() {
                    None
                } else {
                    Some(task.resource_key.as_str())
                },
            )
            .await
            .map_err(|e| e.to_string())?;
        if resolved.is_dir {
            return Err("No se puede descargar una carpeta como archivo".into());
        }
        let expected = if resolved.size > 0 {
            resolved.size
        } else {
            task.size
        };
        self.update_task(queue_id, task.id, |t| {
            if expected > 0 {
                t.size = expected;
            }
            t.mime_type = resolved.mime_type.clone();
            t.resource_key = resolved.resource_key.clone();
            t.status = TaskStatus::Downloading;
        });

        let final_path = resolve_existing_path(&dest_path, expected, queue.existing_policy).await?;
        if queue.existing_policy == ExistingFilePolicy::SkipIfComplete
            && file_complete(&dest_path, expected).await
        {
            return Ok(TaskOutcome::Skipped {
                size: expected.max(file_size(&dest_path).await.unwrap_or(0)),
            });
        }

        let part_path = part_path_for(&final_path);
        let mut existing = file_size(&part_path).await.unwrap_or(0);
        if queue.existing_policy == ExistingFilePolicy::Overwrite
            && existing > 0
            && expected > 0
            && existing >= expected
        {
            existing = 0;
            let _ = fs::remove_file(&part_path).await;
        }

        let (url, is_export) = client.download_url(&resolved);
        if is_export {
            existing = 0;
            let _ = fs::remove_file(&part_path).await;
        }

        let outcome = self
            .stream_drive_to_part(
                queue_id,
                task.id,
                &client,
                &url,
                &resolved.id,
                &resolved.resource_key,
                &part_path,
                existing,
                expected,
                control,
            )
            .await?;
        if matches!(outcome, TaskOutcome::Completed { .. }) {
            atomic_rename(&part_path, &final_path).await?;
        }
        Ok(outcome)
    }

    async fn stream_drive_to_part(
        &self,
        queue_id: Uuid,
        task_id: Uuid,
        client: &DriveClient,
        url: &str,
        file_id: &str,
        resource_key: &str,
        part_path: &Path,
        mut existing: u64,
        expected: u64,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let mut refreshed = false;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            if control.cancel.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Cancelled);
            }
            if control.pause.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Paused {
                    downloaded: existing,
                });
            }
            let headers = client
                .download_headers(resource_key, file_id, Some(existing))
                .await
                .map_err(|e| e.to_string())?;
            let resp = client
                .download_http()
                .get(url)
                .headers(headers)
                .send()
                .await
                .map_err(|e| format!("Error de red: {e}"))?;
            let status = resp.status();
            if status.as_u16() == 401 && !refreshed {
                client.refresh().await.map_err(|e| e.to_string())?;
                refreshed = true;
                continue;
            }
            if matches!(status.as_u16(), 429 | 503) && attempt < 8 {
                let wait = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(Duration::from_secs)
                    .unwrap_or(Duration::from_millis(250 * attempt as u64));
                tokio::time::sleep(wait).await;
                existing = file_size(part_path).await.unwrap_or(existing);
                continue;
            }
            if status.as_u16() == 416 && expected > 0 && existing >= expected {
                return Ok(TaskOutcome::Completed {
                    downloaded: existing,
                });
            }
            if !status.is_success() && status.as_u16() != 206 {
                return Err(format!("HTTP {status} al descargar de Google Drive"));
            }
            return self
                .write_response_to_part(
                    queue_id, task_id, resp, part_path, existing, expected, control,
                )
                .await;
        }
    }

    async fn write_response_to_part(
        &self,
        queue_id: Uuid,
        task_id: Uuid,
        resp: reqwest::Response,
        part_path: &Path,
        existing: u64,
        expected: u64,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let status = resp.status();
        let resume = status.as_u16() == 206 && existing > 0;
        let mut file = if resume {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(part_path)
                .await
                .map_err(|e| format!("No se pudo abrir {}: {e}", part_path.display()))?
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(part_path)
                .await
                .map_err(|e| format!("No se pudo crear {}: {e}", part_path.display()))?
        };

        let mut downloaded = if resume { existing } else { 0 };
        self.update_task(queue_id, task_id, |t| {
            t.downloaded = downloaded;
            t.status = TaskStatus::Downloading;
        });

        let mut stream = resp.bytes_stream();
        let mut window_start = Instant::now();
        let mut window_bytes = 0u64;
        let mut last_flush = Instant::now();
        let mut ema_speed = 0.0f64;

        while let Some(chunk) = stream.next().await {
            if control.cancel.load(Ordering::SeqCst) {
                file.flush().await.ok();
                return Ok(TaskOutcome::Cancelled);
            }
            if control.pause.load(Ordering::SeqCst) {
                file.flush().await.ok();
                return Ok(TaskOutcome::Paused { downloaded });
            }
            let chunk = chunk.map_err(|e| format!("Corte de descarga: {e}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Error de escritura: {e}"))?;
            downloaded += chunk.len() as u64;
            window_bytes += chunk.len() as u64;
            match self.pace_queue(queue_id, chunk.len() as u64, control).await {
                Pace::Ready => {}
                Pace::Paused => {
                    file.flush().await.ok();
                    return Ok(TaskOutcome::Paused { downloaded });
                }
                Pace::Cancelled => {
                    file.flush().await.ok();
                    return Ok(TaskOutcome::Cancelled);
                }
            }
            let elapsed = window_start.elapsed();
            if elapsed >= Duration::from_millis(400) {
                let instant = window_bytes as f64 / elapsed.as_secs_f64();
                ema_speed = if ema_speed == 0.0 {
                    instant
                } else {
                    ema_speed * 0.6 + instant * 0.4
                };
                window_start = Instant::now();
                window_bytes = 0;
            }
            if last_flush.elapsed() >= PROGRESS_FLUSH {
                let speed = ema_speed;
                self.update_task(queue_id, task_id, |t| {
                    t.downloaded = downloaded;
                    t.speed_bps = speed;
                    t.status = TaskStatus::Downloading;
                });
                last_flush = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("Error al vaciar buffer: {e}"))?;
        drop(file);

        if expected > 0 && downloaded < expected {
            return Err(format!(
                "Descarga incompleta: {downloaded} de {expected} bytes"
            ));
        }
        Ok(TaskOutcome::Completed { downloaded })
    }

    async fn pace_queue(&self, queue_id: Uuid, bytes: u64, control: &TaskControl) -> Pace {
        let limiter = self
            .inner
            .workers
            .lock()
            .get(&queue_id)
            .map(|worker| worker.limiter.clone());
        let Some(limiter) = limiter else {
            return Pace::Ready;
        };
        limiter.pace(bytes, &control.pause, &control.cancel).await
    }

    async fn download_kumo_once(
        &self,
        queue_id: Uuid,
        task: &DownloadTask,
        control: &TaskControl,
        queue: &DownloadQueue,
    ) -> Result<TaskOutcome, String> {
        let client = self.kumo_client_for(queue).await?;
        let dest_path = queue.dest_dir.join(&task.relative_path);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("No se pudo crear {}: {e}", parent.display()))?;
        }
        if !task.password.is_empty() {
            if task.remote_path.starts_with("library:") {
                let _ = client
                    .unlock_library(
                        task.remote_path.trim_start_matches("library:"),
                        &task.password,
                    )
                    .await;
            } else {
                let _ = client.unlock_files(&task.remote_path, &task.password).await;
            }
        }
        let target = client
            .resolve_download(&task.remote_path)
            .await
            .map_err(|e| e.to_string())?;
        let expected = if target.size > 0 {
            target.size
        } else {
            task.size
        };
        self.update_task(queue_id, task.id, |t| {
            if expected > 0 {
                t.size = expected;
            }
            t.status = TaskStatus::Downloading;
        });
        let final_path = resolve_existing_path(&dest_path, expected, queue.existing_policy).await?;
        if queue.existing_policy == ExistingFilePolicy::SkipIfComplete
            && file_complete(&dest_path, expected).await
        {
            return Ok(TaskOutcome::Skipped {
                size: expected.max(file_size(&dest_path).await.unwrap_or(0)),
            });
        }
        let part_path = part_path_for(&final_path);
        let existing = file_size(&part_path).await.unwrap_or(0);
        let outcome = self
            .stream_kumo_to_part(
                queue_id,
                task.id,
                &client,
                &target.url,
                target.send_auth,
                &part_path,
                existing,
                expected,
                control,
            )
            .await?;
        if matches!(outcome, TaskOutcome::Completed { .. }) {
            atomic_rename(&part_path, &final_path).await?;
        }
        Ok(outcome)
    }

    async fn stream_kumo_to_part(
        &self,
        queue_id: Uuid,
        task_id: Uuid,
        client: &KumoClient,
        url: &str,
        send_auth: bool,
        part_path: &Path,
        mut existing: u64,
        expected: u64,
        control: &TaskControl,
    ) -> Result<TaskOutcome, String> {
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            if control.cancel.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Cancelled);
            }
            if control.pause.load(Ordering::SeqCst) {
                return Ok(TaskOutcome::Paused {
                    downloaded: existing,
                });
            }
            let headers = client
                .download_headers(url, send_auth, Some(existing))
                .await;
            let resp = client
                .download_http()
                .get(url)
                .headers(headers)
                .send()
                .await
                .map_err(|e| format!("Error de red: {e}"))?;
            let status = resp.status();
            if matches!(status.as_u16(), 429 | 503) && attempt < 8 {
                tokio::time::sleep(Duration::from_millis(250 * attempt as u64)).await;
                existing = file_size(part_path).await.unwrap_or(existing);
                continue;
            }
            if status.as_u16() == 416 && expected > 0 && existing >= expected {
                return Ok(TaskOutcome::Completed {
                    downloaded: existing,
                });
            }
            if !status.is_success() && status.as_u16() != 206 {
                return Err(format!("HTTP {status} al descargar de KumoYami"));
            }
            return self
                .write_response_to_part(
                    queue_id, task_id, resp, part_path, existing, expected, control,
                )
                .await;
        }
    }

    async fn kumo_client_for(&self, queue: &DownloadQueue) -> Result<KumoClient, String> {
        let profile_id = queue
            .kumo_profile_id
            .or(*self.inner.active_kumo_profile.lock());
        let profiles = self.inner.profiles.lock().clone();
        let profile = profile_id
            .and_then(|id| profiles.iter().find(|p| p.id == id).cloned())
            .or_else(|| {
                profiles
                    .iter()
                    .find(|p| p.source == SourceKind::KumoYami)
                    .cloned()
            })
            .ok_or_else(|| "No hay un perfil de KumoYami configurado".to_string())?;
        if profile.base_url.trim().is_empty() {
            return Err("El perfil de KumoYami no tiene URL del servidor".into());
        }
        let key = profile_key(Some(profile.id));
        if let Some(client) = self.inner.kumo_clients.lock().get(&key).cloned() {
            return Ok(client);
        }
        let mut token = persist::load_kumo_tokens(&self.inner.paths)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        if token.is_empty() {
            if let AuthMode::Token { token: stored } = &profile.auth {
                token = stored.clone();
            }
        }
        let library = if profile.kumo_library_url.is_empty() {
            profile.base_url.clone()
        } else {
            profile.kumo_library_url.clone()
        };
        let client =
            KumoClient::new(&profile.base_url, &library, token).map_err(|e| e.to_string())?;
        self.inner.kumo_clients.lock().insert(key, client.clone());
        Ok(client)
    }

    async fn drive_client_for(&self, queue: &DownloadQueue) -> Result<DriveClient, String> {
        let profile_id = queue
            .drive_profile_id
            .or(*self.inner.active_drive_profile.lock());
        let profiles = self.inner.profiles.lock().clone();
        let profile = profile_id
            .and_then(|id| profiles.iter().find(|p| p.id == id).cloned())
            .or_else(|| {
                profiles
                    .iter()
                    .find(|p| p.source == SourceKind::GoogleDrive)
                    .cloned()
            })
            .ok_or_else(|| "No hay un perfil de Google Drive configurado".to_string())?;
        if profile.drive_client_id.trim().is_empty() {
            return Err("El perfil de Google Drive no tiene Client ID".into());
        }
        let key = profile_key(Some(profile.id));
        if let Some(client) = self.inner.drive_clients.lock().get(&key).cloned() {
            return Ok(client);
        }
        let tokens = persist::load_drive_tokens(&self.inner.paths)
            .get(&key)
            .cloned()
            .unwrap_or_else(TokenSet::default);
        if tokens.access_token.is_empty() && tokens.refresh_token.is_empty() {
            return Err("Inicia sesión en Google Drive para descargar".into());
        }
        let endpoints = self.inner.drive_endpoints.lock().clone();
        let client = DriveClient::new(
            profile.drive_client_id,
            profile.drive_client_secret,
            tokens,
            key.clone(),
            endpoints,
            Some(self.inner.paths.clone()),
        )
        .map_err(|e| e.to_string())?;
        self.inner.drive_clients.lock().insert(key, client.clone());
        Ok(client)
    }

    async fn client_for(&self, queue: &DownloadQueue) -> Result<OpenListClient, String> {
        let key = format!("{}::{:?}", queue.base_url, queue.id);
        if let Some(client) = self.inner.clients.lock().get(&key).cloned() {
            return Ok(client);
        }
        let client =
            OpenListClient::new(&queue.base_url, queue.auth.clone()).map_err(|e| e.to_string())?;
        client.authenticate().await.map_err(|e| e.to_string())?;
        self.inner.clients.lock().insert(key, client.clone());
        Ok(client)
    }

    fn update_task<F: FnOnce(&mut DownloadTask)>(&self, queue_id: Uuid, task_id: Uuid, f: F) {
        if let Some(queue) = self
            .inner
            .queues
            .lock()
            .iter_mut()
            .find(|q| q.id == queue_id)
        {
            if let Some(task) = queue.tasks.iter_mut().find(|t| t.id == task_id) {
                f(task);
            }
        }
    }

    fn current_downloaded(&self, queue_id: Uuid, task_id: Uuid) -> u64 {
        self.inner
            .queues
            .lock()
            .iter()
            .find(|q| q.id == queue_id)
            .and_then(|q| q.tasks.iter().find(|t| t.id == task_id))
            .map(|t| t.downloaded)
            .unwrap_or(0)
    }

    fn persist(&self) {
        if !self.inner.persist_enabled {
            return;
        }
        let _guard = self.inner.persist_lock.lock();
        let state = QueuesState {
            queues: self.inner.queues.lock().clone(),
        };
        let _ = persist::save_queues(&self.inner.paths, &state);
    }
}

enum TaskOutcome {
    Completed { downloaded: u64 },
    Skipped { size: u64 },
    Paused { downloaded: u64 },
    Cancelled,
}

fn part_path_for(final_path: &Path) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    final_path.with_file_name(name)
}

async fn file_size(path: &Path) -> Option<u64> {
    fs::metadata(path).await.ok().map(|m| m.len())
}

async fn file_complete(path: &Path, expected: u64) -> bool {
    match file_size(path).await {
        Some(size) if expected > 0 => size == expected,
        Some(size) if expected == 0 => size > 0,
        _ => false,
    }
}

async fn resolve_existing_path(
    dest: &Path,
    _expected: u64,
    policy: ExistingFilePolicy,
) -> Result<PathBuf, String> {
    if policy != ExistingFilePolicy::Rename {
        return Ok(dest.to_path_buf());
    }
    if fs::metadata(dest).await.is_err() {
        return Ok(dest.to_path_buf());
    }
    let stem = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archivo");
    let ext = dest.extension().and_then(|s| s.to_str());
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    for i in 1..10_000 {
        let name = match ext {
            Some(ext) => format!("{stem} ({i}).{ext}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = parent.join(name);
        if fs::metadata(&candidate).await.is_err() {
            return Ok(candidate);
        }
    }
    Err("No se pudo generar un nombre alternativo".into())
}

async fn atomic_rename(from: &Path, to: &Path) -> Result<(), String> {
    if fs::metadata(to).await.is_ok() {
        let _ = fs::remove_file(to).await;
    }
    fs::rename(from, to).await.map_err(|e| {
        format!(
            "No se pudo renombrar {} → {}: {e}",
            from.display(),
            to.display()
        )
    })
}

/// Espera a que una cola no tenga tareas activas ni pendientes (útil en pruebas).
pub async fn wait_until_idle(manager: &DownloadManager, queue_id: Uuid, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if let Some(queue) = manager.queue(queue_id) {
            let busy = queue.tasks.iter().any(|t| {
                matches!(
                    t.status,
                    TaskStatus::Pending | TaskStatus::Resolving | TaskStatus::Downloading
                )
            });
            if !busy {
                return true;
            }
        } else {
            return true;
        }
        if start.elapsed() > timeout {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct ExtractJob {
    queue_id: Uuid,
    task_id: Uuid,
    archive: PathBuf,
    extract_dir: Option<PathBuf>,
    delete_after: bool,
    sibling_names: Vec<String>,
}

struct ReadyExtract {
    queue_id: Uuid,
    task_id: Uuid,
    dest: PathBuf,
    job_id: String,
}

fn sibling_archive_names(queue: &DownloadQueue, task: &DownloadTask) -> Vec<String> {
    let parent = Path::new(&task.relative_path)
        .parent()
        .map(|path| path.to_path_buf())
        .unwrap_or_default();
    let archive = queue.dest_dir.join(&task.relative_path);
    let Some(role) = classify_path(&archive) else {
        return vec![task.file_name().to_string()];
    };
    let set_key = match role {
        ArchiveRole::Primary { set_key, .. } | ArchiveRole::Secondary { set_key } => set_key,
    };
    let mut names = Vec::new();
    for other in &queue.tasks {
        let other_parent = Path::new(&other.relative_path)
            .parent()
            .map(|path| path.to_path_buf())
            .unwrap_or_default();
        if other_parent != parent {
            continue;
        }
        let other_path = queue.dest_dir.join(&other.relative_path);
        let same = match classify_path(&other_path)
            .or_else(|| classify_path(Path::new(other.file_name())))
        {
            Some(
                ArchiveRole::Primary { set_key: key, .. } | ArchiveRole::Secondary { set_key: key },
            ) => key == set_key,
            None => false,
        };
        if same && !matches!(other.status, TaskStatus::Cancelled) {
            names.push(other.file_name().to_string());
        }
    }
    if names.is_empty() {
        names.push(task.file_name().to_string());
    }
    names.sort();
    names.dedup();
    names
}

pub async fn wait_until<F: Fn(&DownloadQueue) -> bool>(
    manager: &DownloadManager,
    queue_id: Uuid,
    timeout: Duration,
    pred: F,
) -> bool {
    let start = Instant::now();
    loop {
        if let Some(queue) = manager.queue(queue_id) {
            if pred(&queue) {
                return true;
            }
        }
        if start.elapsed() > timeout {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}
