//! Boot-time stamps for the app's timing log (`BLANKSLATE_TIMING=1`, bs-fuf3; PRD §3.4) and the hotplug observer's
//! types. `/proc` reads and parsers only; nothing here opens a device.

use std::fmt;
use std::sync::Arc;

use crate::error::{Error, Result};

/// `USER_HZ`: the unit of `/proc/<pid>/stat` times. It is 100 in the Linux userspace ABI on every architecture
/// that has a desktop, so no `sysconf` (and no libc) is needed.
const USER_HZ: f64 = 100.0;

/// Seconds since boot, from `/proc/uptime` (the boot-time clock; 10 ms resolution).
///
/// # Errors
/// When the file cannot be read or parsed.
pub fn uptime_secs() -> Result<f64> {
    let text = std::fs::read_to_string("/proc/uptime").map_err(|e| Error::Io(format!("/proc/uptime: {e}")))?;
    parse_uptime(&text).ok_or_else(|| Error::Io("/proc/uptime: unexpected format".into()))
}

/// When this process started, in seconds since boot, from field 22 of `/proc/self/stat`.
///
/// # Errors
/// When the file cannot be read or parsed.
pub fn process_start_secs() -> Result<f64> {
    let text = std::fs::read_to_string("/proc/self/stat").map_err(|e| Error::Io(format!("/proc/self/stat: {e}")))?;
    parse_stat_starttime(&text).ok_or_else(|| Error::Io("/proc/self/stat: unexpected format".into()))
}

/// The first field of `/proc/uptime` (`12345.67 98765.43`).
#[must_use]
pub fn parse_uptime(text: &str) -> Option<f64> {
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

/// Field 22 (`starttime`, in clock ticks since boot) of a `/proc/<pid>/stat` line, as seconds. The command name is
/// field 2 and may hold spaces and parentheses, so the fields are counted after the last `)`.
#[must_use]
pub fn parse_stat_starttime(text: &str) -> Option<f64> {
    let after = &text[text.rfind(')')? + 1..];
    // `after` starts at field 3 (state), so field 22 is the 20th.
    let ticks: u64 = after.split_whitespace().nth(19)?.parse().ok()?;
    #[allow(clippy::cast_precision_loss)]
    Some(ticks as f64 / USER_HZ)
}

/// One block uevent the hotplug monitor received (the udev group: after udevd's rules ran), before debouncing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uevent {
    /// The kernel name (`sdb`, `sdb1`, `loop0`, `dm-0`): every block event, not only disks.
    pub name: String,
    /// `add`, `remove`, `change`, ... (udev's own spelling).
    pub action: String,
}

/// Called on the monitor thread for each [`Uevent`], so it must be quick and must not block for long.
#[derive(Clone)]
pub struct UeventObserver(pub Arc<dyn Fn(&Uevent) + Send + Sync>);

impl fmt::Debug for UeventObserver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UeventObserver(..)")
    }
}

/// What the watch loop does with the events it drained: tells the observer about each, in order, and returns how
/// many there were (the debouncer's input). Pure over `(name, action)` pairs, so it is tested without udev.
pub fn feed_uevents(events: impl IntoIterator<Item = (String, String)>, observer: Option<&UeventObserver>) -> usize {
    let mut n = 0;
    for (name, action) in events {
        n += 1;
        if let Some(o) = observer {
            (o.0)(&Uevent { name, action });
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn uptime_takes_the_first_field() {
        assert_eq!(parse_uptime("12345.67 98765.43\n"), Some(12345.67));
        assert_eq!(parse_uptime("0.00 0.00"), Some(0.0));
        for bad in ["", "abc 1", "-1.0 2", "NaN 1", "inf 1"] {
            assert_eq!(parse_uptime(bad), None, "{bad:?}");
        }
    }

    /// Field 22 after a command name that holds spaces and parentheses.
    #[test]
    fn stat_starttime_is_field_22_even_with_a_hostile_comm() {
        let tail = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 123456 21 22";
        // After `)`: state is field 3, so starttime (field 22) is the 20th token, 123456 here.
        let stat = format!("4242 (blank slate) x) {tail}");
        assert_eq!(parse_stat_starttime(&stat), Some(1234.56));
        assert_eq!(parse_stat_starttime(&format!("1 (a) {tail}")), Some(1234.56));
    }

    #[test]
    fn a_short_or_garbled_stat_gives_none() {
        for bad in [
            "",
            "1 (a) S 1 2",
            "no parens at all",
            "1 (a) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 x",
        ] {
            assert_eq!(parse_stat_starttime(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_real_proc_files_parse() {
        assert!(uptime_secs().unwrap() > 0.0);
        assert!(process_start_secs().unwrap() <= uptime_secs().unwrap());
    }

    #[test]
    fn feed_calls_the_observer_per_event_in_order_and_counts_them() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let observer = UeventObserver(Arc::new(move |e: &Uevent| sink.lock().unwrap().push(e.clone())));
        let events = [("sdb", "add"), ("sdb1", "add"), ("sdb", "change")].map(|(n, a)| (n.to_string(), a.to_string()));
        assert_eq!(feed_uevents(events, Some(&observer)), 3);
        let seen = seen.lock().unwrap();
        let got: Vec<(&str, &str)> = seen.iter().map(|e| (e.name.as_str(), e.action.as_str())).collect();
        assert_eq!(got, [("sdb", "add"), ("sdb1", "add"), ("sdb", "change")]);
    }

    #[test]
    fn feed_without_an_observer_only_counts() {
        assert_eq!(feed_uevents([("sdb".to_string(), "add".to_string())], None), 1);
        assert_eq!(feed_uevents(std::iter::empty(), None), 0);
    }
}
