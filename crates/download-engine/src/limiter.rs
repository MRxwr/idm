//! Token-bucket bandwidth limiter. One instance can be shared by many downloads (global
//! limit); each download may also have its own.
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;

pub struct Limiter {
    inner: Mutex<Bucket>,
}

struct Bucket {
    rate: u64,
    next: Instant,
}

impl Limiter {
    /// `bytes_per_sec == 0` means unlimited.
    pub fn new(bytes_per_sec: u64) -> Self {
        Self {
            inner: Mutex::new(Bucket {
                rate: bytes_per_sec,
                next: Instant::now(),
            }),
        }
    }

    pub fn set_rate(&self, bytes_per_sec: u64) {
        let mut b = self.inner.lock().unwrap();
        b.rate = bytes_per_sec;
        b.next = Instant::now();
    }

    /// Waits until `n` more bytes are allowed.
    pub async fn take(&self, n: u64) {
        let until = {
            let mut b = self.inner.lock().unwrap();
            if b.rate == 0 {
                return;
            }
            let start = b.next.max(Instant::now());
            b.next = start + Duration::from_secs_f64(n as f64 / b.rate as f64);
            b.next
        };
        tokio::time::sleep_until(until).await;
    }
}
