//! Time and sleeping for the run loop, behind a trait so tests count calls instead of waiting.

use std::time::Duration;

use crate::history;

pub trait Clock {
    fn sleep(&self, d: Duration);
    /// Milliseconds on a monotonic clock.
    fn mono_ms(&self) -> u64;
    fn unix_secs(&self) -> i64;
}

pub struct SystemClock(std::time::Instant);

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
    fn mono_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    fn unix_secs(&self) -> i64 {
        history::now_secs()
    }
}
