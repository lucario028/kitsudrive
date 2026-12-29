//! Núcleo de Descargas OpenList: cliente HTTP, motor de colas, montajes y persistencia.

pub mod cast;
pub mod catalog;
pub mod disk;
pub mod engine;
pub mod extract;
pub mod extract_queue;
pub mod fonts;
pub mod format;
pub mod gdrive;
pub mod gdrive_oauth;
pub mod hls;
pub mod gdrive_url;
pub mod kumoyami;
pub mod models;
pub mod media;
pub mod mounts;
pub mod nas_fs;
pub mod nas_jobs;
pub mod pair;
pub mod presence;
pub mod pretranscode;
pub mod openlist;
pub mod persist;
pub mod queue_schedule;
pub mod rate_limit;
pub mod recursive;
pub mod server;
pub mod sessions;
pub mod space;
pub mod system_status;
pub mod users;
pub mod vault;

pub use engine::DownloadManager;
pub use models::*;
pub use openlist::OpenListClient;
