//! Limitador de ancho de banda compartido por cola (token bucket).

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SLICE_MIN: Duration = Duration::from_millis(20);
const SLICE_MAX: Duration = Duration::from_millis(50);

/// 1 MB/s de la interfaz equivale a 1000 kbps, igual que `fmtSpeed`.
pub fn kbps_to_bps(kbps: u64) -> u64 {
    kbps.saturating_mul(1000)
}

pub fn mbps_to_kbps(mbps: f64) -> u64 {
    if !mbps.is_finite() || mbps <= 0.0 {
        0
    } else {
        (mbps * 1000.0).round().clamp(0.0, 10_000_000.0) as u64
    }
}

pub fn clamp_kbps(kbps: u64) -> u64 {
    kbps.min(10_000_000)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Ready,
    Paused,
    Cancelled,
}

pub struct QueueRateLimiter {
    limit_bps: AtomicU64,
    bucket: Mutex<Bucket>,
    notify: tokio::sync::Notify,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

impl QueueRateLimiter {
    pub fn new(limit_bps: u64) -> Arc<Self> {
        Arc::new(Self {
            limit_bps: AtomicU64::new(limit_bps),
            bucket: Mutex::new(Bucket {
                tokens: 0.0,
                last: Instant::now(),
            }),
            notify: tokio::sync::Notify::new(),
        })
    }

    pub fn set_limit_bps(&self, limit_bps: u64) {
        self.limit_bps.store(limit_bps, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn limit_bps(&self) -> u64 {
        self.limit_bps.load(Ordering::SeqCst)
    }

    /// Espera hasta disponer de tokens para `bytes`. No bloquea el hilo de tokio.
    pub async fn pace(&self, bytes: u64, pause: &AtomicBool, cancel: &AtomicBool) -> Pace {
        if bytes == 0 {
            return Pace::Ready;
        }
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Pace::Cancelled;
            }
            if pause.load(Ordering::SeqCst) {
                return Pace::Paused;
            }
            let limit = self.limit_bps.load(Ordering::SeqCst);
            if limit == 0 {
                return Pace::Ready;
            }
            let wait = {
                let mut bucket = self.bucket.lock();
                refill(&mut bucket, limit, bytes);
                if bucket.tokens >= bytes as f64 {
                    bucket.tokens -= bytes as f64;
                    None
                } else {
                    let missing = bytes as f64 - bucket.tokens;
                    let secs = (missing / limit as f64).max(0.001);
                    Some(Duration::from_secs_f64(secs).clamp(SLICE_MIN, SLICE_MAX))
                }
            };
            match wait {
                None => return Pace::Ready,
                Some(delay) => {
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = self.notify.notified() => {}
                    }
                }
            }
        }
    }
}

fn refill(bucket: &mut Bucket, limit: u64, bytes: u64) {
    let now = Instant::now();
    let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
    let capacity = (limit as f64).max(bytes as f64).max(1.0);
    bucket.tokens = (bucket.tokens + elapsed * limit as f64).min(capacity);
    bucket.last = now;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags() -> (AtomicBool, AtomicBool) {
        (AtomicBool::new(false), AtomicBool::new(false))
    }

    #[tokio::test]
    async fn token_bucket_respeta_el_ritmo_y_el_cambio_en_vivo() {
        let limiter = QueueRateLimiter::new(kbps_to_bps(40)); // 40_000 B/s
        let (pause, cancel) = flags();

        let unlimited = QueueRateLimiter::new(0);
        let start = Instant::now();
        assert_eq!(unlimited.pace(2_000_000, &pause, &cancel).await, Pace::Ready);
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "sin límite no debe frenar"
        );

        let start = Instant::now();
        assert_eq!(limiter.pace(40_000, &pause, &cancel).await, Pace::Ready);
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(700),
            "40 kB a 40 kB/s debía tardar cerca de 1 s, tardó {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "el limitador se quedó demasiado tiempo: {elapsed:?}"
        );

        limiter.set_limit_bps(0);
        let start = Instant::now();
        assert_eq!(limiter.pace(1_000_000, &pause, &cancel).await, Pace::Ready);
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "pasar a ilimitado debe aplicar en el siguiente bloque"
        );

        limiter.set_limit_bps(kbps_to_bps(80));
        let start = Instant::now();
        assert_eq!(limiter.pace(40_000, &pause, &cancel).await, Pace::Ready);
        assert!(
            start.elapsed() >= Duration::from_millis(300),
            "bajar el límite en vivo debe frenar el siguiente bloque"
        );
    }

    #[tokio::test]
    async fn el_limitador_se_cancela_si_pausan_o_cancelan() {
        let limiter = QueueRateLimiter::new(8_000);
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = limiter.clone();
        let pause_flag = pause.clone();
        let cancel_flag = cancel.clone();
        let handle = tokio::spawn(async move {
            worker
                .pace(80_000, pause_flag.as_ref(), cancel_flag.as_ref())
                .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        pause.store(true, Ordering::SeqCst);
        limiter.set_limit_bps(8_000);
        assert_eq!(handle.await.unwrap(), Pace::Paused);

        let limiter = QueueRateLimiter::new(8_000);
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = limiter.clone();
        let pause_flag = pause.clone();
        let cancel_flag = cancel.clone();
        let handle = tokio::spawn(async move {
            worker
                .pace(80_000, pause_flag.as_ref(), cancel_flag.as_ref())
                .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel.store(true, Ordering::SeqCst);
        limiter.set_limit_bps(8_000);
        assert_eq!(handle.await.unwrap(), Pace::Cancelled);
    }

    #[test]
    fn convierte_mbps_y_recorta_el_tope() {
        assert_eq!(mbps_to_kbps(0.5), 500);
        assert_eq!(mbps_to_kbps(1.5), 1500);
        assert_eq!(mbps_to_kbps(0.0), 0);
        assert_eq!(kbps_to_bps(5000), 5_000_000);
        assert_eq!(clamp_kbps(20_000_000), 10_000_000);
    }
}
