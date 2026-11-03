//! The only module allowed to contain OS-specific code (`docs/invariants.md`, invariant 2).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use crate::error::Result;
use crate::model::Device;
use crate::snapshot::SystemSnapshot;

mod clock;
#[cfg(target_os = "linux")]
mod linux;
mod spawn;
#[cfg(target_os = "linux")]
mod udisks;
pub use clock::{
    Uevent, UeventObserver, feed_uevents, parse_stat_starttime, parse_uptime, process_start_secs, uptime_secs,
};
#[cfg(target_os = "linux")]
pub use linux::LinuxPlatform;
pub use spawn::{
    HELPER_INSTALL_PATH, HelperConn, HelperRx, HelperTx, Launch, is_not_authorised, launch_plan, spawn_helper,
};

/// The machine's host name for the history header, `"unknown"` when it cannot be read.
#[must_use]
pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

/// The platform this build runs on.
#[cfg(target_os = "linux")]
#[must_use]
pub fn current() -> impl Platform {
    LinuxPlatform::default()
}

/// Like [`current`], with the helper binary's real path for the `running_from` rule (the helper passes its own).
/// Also counts the caller's executable, which only the helper has.
#[cfg(target_os = "linux")]
#[must_use]
pub fn current_with_helper(helper: impl Into<std::path::PathBuf>) -> impl Platform {
    LinuxPlatform::default().with_helper_path(helper).with_caller()
}

/// Like [`current`], and each block uevent the monitor drains is also shown to `observer` (before debouncing). For
/// the app's timing log; everything else uses [`current`].
#[cfg(target_os = "linux")]
#[must_use]
pub fn current_with_uevent_observer(observer: UeventObserver) -> impl Platform {
    LinuxPlatform::default().with_uevent_observer(observer)
}

/// What a platform tells its watchers. Add, remove and change collapse to one event: the consumer takes a fresh
/// [`Platform::snapshot`], so hotplug logic stays out of the platform layer. When the monitor thread ends it drops
/// its `Sender`, which the receiver sees as a disconnected channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformEvent {
    Changed,
}

pub trait Platform {
    /// Reads the OS into plain data. Fails rather than return a snapshot too incomplete to classify safely.
    fn snapshot(&self) -> Result<SystemSnapshot>;

    /// Starts a hotplug monitor that sends [`PlatformEvent::Changed`] (debounced) until the handle is dropped.
    fn watch(&self, tx: Sender<PlatformEvent>) -> Result<WatchHandle>;

    /// Unmounts every mounted partition of the device, as the user, and returns the mount points released. It does
    /// nothing else (no eject, no power-off) and knows no verdicts: callers go through `unmount::unmount_device`.
    fn unmount(&self, device: &Device) -> Result<Vec<String>>;
}

/// Stops the monitor thread and joins it on drop (within about one poll interval).
pub struct WatchHandle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WatchHandle {
    /// For platforms, and for fakes in tests of the callers of [`Platform::watch`].
    #[must_use]
    pub fn new(stop: Arc<AtomicBool>, thread: JoinHandle<()>) -> Self {
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Coalesces bursts of events into one: a card insert produces several udev events within milliseconds. Pure, driven
/// by explicit millisecond timestamps so it is tested without sleeping.
#[derive(Debug, Clone)]
pub struct Debouncer {
    quiet_ms: u64,
    last_event: Option<u64>,
}

impl Debouncer {
    #[must_use]
    pub fn new(quiet_ms: u64) -> Self {
        Self {
            quiet_ms,
            last_event: None,
        }
    }

    pub fn event(&mut self, now_ms: u64) {
        self.last_event = Some(now_ms);
    }

    /// True exactly once per burst, once `quiet_ms` have passed since its last event.
    pub fn poll(&mut self, now_ms: u64) -> bool {
        match self.last_event {
            Some(t) if now_ms.saturating_sub(t) >= self.quiet_ms => {
                self.last_event = None;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_of_four_events_gives_one_change() {
        let mut d = Debouncer::new(150);
        let mut fired = 0;
        for t in [0, 10, 30, 60] {
            d.event(t);
            fired += u32::from(d.poll(t));
        }
        for t in (100..1000).step_by(50) {
            fired += u32::from(d.poll(t));
        }
        assert_eq!(fired, 1);
    }

    #[test]
    fn waits_for_quiet_and_stays_silent_without_events() {
        let mut d = Debouncer::new(150);
        assert!(!d.poll(10_000));
        d.event(1000);
        assert!(!d.poll(1100));
        assert!(!d.poll(1149));
        assert!(d.poll(1150));
        assert!(!d.poll(1200));
    }

    #[test]
    fn separate_bursts_fire_separately() {
        let mut d = Debouncer::new(100);
        d.event(0);
        assert!(d.poll(100));
        d.event(500);
        assert!(d.poll(600));
    }
}
