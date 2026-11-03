//! The opt-in timing log (`BLANKSLATE_TIMING=1`, bs-fuf3; PRD §3.4): one line per event on stderr, stamped in seconds
//! since boot, so "app start to device list" and "hotplug to card" can be read from text beside `udevadm monitor`.
//! Off by default: with the variable unset nothing is measured and nothing is written.
//!
//! Line: `blankslate-timing <secs> <event> [key=value ...]`, `<secs>` with two decimals (the clock has 10 ms).

use std::io::Write;
use std::sync::Mutex;

use blankslate_core::platform::{Uevent, uptime_secs};
use serde::{Deserialize, Serialize};
use specta::Type;

/// What the window may report: it never supplies text for a line, only one of these and a sanitised name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TimingKind {
    /// The first device list is on screen (first painted frame after the render). `count` = cards drawn.
    ListDrawn,
    /// A card was added to the rendered grid and its first frame painted (its 260 ms intro still runs).
    CardDrawn,
    /// A card left the rendered grid (the first frame after the change; its 180 ms outro still runs).
    CardRemoved,
}

impl TimingKind {
    fn event(self) -> &'static str {
        match self {
            Self::ListDrawn => "list_drawn",
            Self::CardDrawn => "card_drawn",
            Self::CardRemoved => "card_removed",
        }
    }
}

/// The sink and the clock share one lock, and the stamp is taken inside it, so lines from the monitor thread and the
/// command come out in stamp order.
struct Sink {
    out: Box<dyn Write + Send>,
    now: Box<dyn Fn() -> Option<f64> + Send>,
}

pub struct Timing(Option<Mutex<Sink>>);

/// A kernel name or action as one safe token: `[A-Za-z0-9._:-]`, at most 64 bytes, else `?`.
#[must_use]
pub fn sanitize(text: &str) -> String {
    let ok = !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if ok { text.to_string() } else { "?".to_string() }
}

#[must_use]
pub fn format_line(secs: f64, event: &str, detail: &str) -> String {
    if detail.is_empty() {
        format!("blankslate-timing {secs:.2} {event}")
    } else {
        format!("blankslate-timing {secs:.2} {event} {detail}")
    }
}

impl Timing {
    #[must_use]
    pub fn off() -> Self {
        Self(None)
    }

    /// On for exactly `1`; anything else (unset, empty, `0`, `true`) is off.
    #[must_use]
    pub fn from_env(value: Option<&str>) -> Self {
        if value == Some("1") {
            Self::new(Box::new(std::io::stderr()), Box::new(|| uptime_secs().ok()))
        } else {
            Self::off()
        }
    }

    /// On, writing to `out` and stamped by `now` (`None`: the clock could not be read, the line is skipped).
    #[must_use]
    pub fn new(out: Box<dyn Write + Send>, now: Box<dyn Fn() -> Option<f64> + Send>) -> Self {
        Self(Some(Mutex::new(Sink { out, now })))
    }

    #[must_use]
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }

    fn write(&self, event: &str, detail: &str, at: Option<f64>) {
        let Some(sink) = &self.0 else { return };
        let Ok(mut sink) = sink.lock() else { return };
        let Some(secs) = at.or_else(|| (sink.now)()) else {
            return;
        };
        let line = format_line(secs, event, detail);
        let _ = writeln!(sink.out, "{line}");
        let _ = sink.out.flush();
    }

    /// The command's body: writes one line and returns whether timing is on (the window stops asking on `false`).
    pub fn mark(&self, kind: TimingKind, name: Option<&str>, count: Option<u32>) -> bool {
        if !self.is_on() {
            return false;
        }
        let detail = match kind {
            TimingKind::ListDrawn => format!("count={}", count.unwrap_or(0)),
            TimingKind::CardDrawn | TimingKind::CardRemoved => format!("name={}", sanitize(name.unwrap_or(""))),
        };
        self.write(kind.event(), &detail, None);
        true
    }

    /// One block uevent the monitor received (every block device: loop, dm and partitions too).
    pub fn uevent(&self, e: &Uevent) {
        self.write(
            "uevent",
            &format!("name={} action={}", sanitize(&e.name), sanitize(&e.action)),
            None,
        );
    }

    /// The process's start, stamped with that time rather than now.
    pub fn process_start(&self, secs: f64) {
        self.write("process_start", "", Some(secs));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Buf {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    /// A clock that advances 0.01 s per read, from `start`.
    fn ticking(buf: &Buf, start: u32) -> Timing {
        let n = Arc::new(AtomicU32::new(start));
        Timing::new(
            Box::new(buf.clone()),
            Box::new(move || Some(f64::from(n.fetch_add(1, Ordering::SeqCst)) / 100.0)),
        )
    }

    #[test]
    fn off_returns_false_and_writes_nothing() {
        let t = Timing::off();
        assert!(!t.is_on());
        assert!(!t.mark(TimingKind::ListDrawn, None, Some(3)));
        t.uevent(&Uevent {
            name: "sdb".into(),
            action: "add".into(),
        });
        t.process_start(1.0);
    }

    #[test]
    fn only_the_value_1_turns_it_on() {
        assert!(Timing::from_env(Some("1")).is_on());
        for v in [None, Some(""), Some("0"), Some("true"), Some("yes"), Some(" 1")] {
            assert!(!Timing::from_env(v).is_on(), "{v:?}");
        }
    }

    #[test]
    fn each_event_has_its_line_format() {
        let buf = Buf::default();
        let t = ticking(&buf, 123_456);
        t.process_start(1234.5);
        assert!(t.mark(TimingKind::ListDrawn, None, Some(2)));
        t.uevent(&Uevent {
            name: "sdb".into(),
            action: "add".into(),
        });
        assert!(t.mark(TimingKind::CardDrawn, Some("sdb"), None));
        assert!(t.mark(TimingKind::CardRemoved, Some("sdb"), None));
        assert_eq!(
            buf.text(),
            "blankslate-timing 1234.50 process_start\n\
             blankslate-timing 1234.56 list_drawn count=2\n\
             blankslate-timing 1234.57 uevent name=sdb action=add\n\
             blankslate-timing 1234.58 card_drawn name=sdb\n\
             blankslate-timing 1234.59 card_removed name=sdb\n"
        );
    }

    #[test]
    fn a_hostile_name_is_still_one_line() {
        let buf = Buf::default();
        let t = ticking(&buf, 1);
        for name in [
            "sdb\nblankslate-timing 0.00 fake",
            "\x1b[31mred",
            &"a".repeat(100),
            "",
            "sd b",
        ] {
            t.mark(TimingKind::CardDrawn, Some(name), None);
            t.uevent(&Uevent {
                name: name.into(),
                action: name.into(),
            });
        }
        t.mark(TimingKind::CardDrawn, None, None);
        let text = buf.text();
        assert_eq!(text.lines().count(), 11, "{text}");
        assert!(text.lines().all(|l| l.starts_with("blankslate-timing ")), "{text}");
        assert!(!text.contains('\x1b'));
        assert!(text.lines().all(|l| !l.contains("fake")));
        assert!(text.contains("card_drawn name=?\n"));
    }

    #[test]
    fn a_plain_kernel_name_is_kept_and_a_64_byte_one_too() {
        assert_eq!(sanitize("sdb"), "sdb");
        assert_eq!(sanitize("nvme0n1p2"), "nvme0n1p2");
        assert_eq!(sanitize("mmcblk0"), "mmcblk0");
        assert_eq!(sanitize(&"a".repeat(64)), "a".repeat(64));
        assert_eq!(sanitize(&"a".repeat(65)), "?");
    }

    /// Two threads writing: the stamp is taken inside the lock, so the lines never go backwards.
    #[test]
    fn two_writers_come_out_in_stamp_order() {
        let buf = Buf::default();
        let t = Arc::new(ticking(&buf, 0));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let t = Arc::clone(&t);
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        t.mark(TimingKind::CardDrawn, Some("sdb"), None);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let secs: Vec<f64> = buf
            .text()
            .lines()
            .map(|l| l.split(' ').nth(1).unwrap().parse().unwrap())
            .collect();
        assert_eq!(secs.len(), 400);
        assert!(secs.windows(2).all(|w| w[0] < w[1]), "out of order");
    }

    #[test]
    fn an_unreadable_clock_skips_the_line() {
        let buf = Buf::default();
        let t = Timing::new(Box::new(buf.clone()), Box::new(|| None));
        assert!(t.mark(TimingKind::ListDrawn, None, Some(1)));
        assert_eq!(buf.text(), "");
    }
}
