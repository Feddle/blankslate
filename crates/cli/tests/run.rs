mod support;

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use blankslate::run::{CliError, Opts, run};
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::{Error, SystemSnapshot};
use support::load;

/// Serves scripted snapshots. Once a snapshot has been served and more remain, it sends a `Changed` event; when the
/// script runs out it drops the watcher's sender, which the command sees as the monitor stopping.
struct Fake {
    script: Mutex<VecDeque<Result<SystemSnapshot, Error>>>,
    watch: Result<(), Error>,
    tx: Mutex<Option<Sender<PlatformEvent>>>,
    log: Mutex<Vec<&'static str>>,
}

impl Fake {
    fn new(script: Vec<Result<SystemSnapshot, Error>>) -> Self {
        Self {
            script: Mutex::new(script.into()),
            watch: Ok(()),
            tx: Mutex::new(None),
            log: Mutex::new(vec![]),
        }
    }
}

impl Platform for Fake {
    fn snapshot(&self) -> Result<SystemSnapshot, Error> {
        self.log.lock().unwrap().push("snapshot");
        let mut script = self.script.lock().unwrap();
        let next = script
            .pop_front()
            .unwrap_or_else(|| Err(Error::Io("script exhausted".into())));
        let mut tx = self.tx.lock().unwrap();
        if script.is_empty() {
            tx.take();
        } else if let Some(tx) = tx.as_ref() {
            tx.send(PlatformEvent::Changed).unwrap();
        }
        next
    }

    fn watch(&self, tx: Sender<PlatformEvent>) -> Result<WatchHandle, Error> {
        self.log.lock().unwrap().push("watch");
        self.watch.clone()?;
        *self.tx.lock().unwrap() = Some(tx);
        Ok(WatchHandle::new(
            Arc::new(AtomicBool::new(false)),
            std::thread::spawn(|| {}),
        ))
    }

    fn unmount(&self, _: &blankslate_core::Device) -> Result<Vec<String>, Error> {
        unreachable!("list never unmounts")
    }
}

fn go(p: &Fake, opts: Opts) -> (Result<(), CliError>, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let r = run(p, opts, &mut out, &mut err);
    (r, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

const WATCH: Opts = Opts {
    all: false,
    json: false,
    watch: true,
};
const WATCH_JSON: Opts = Opts {
    all: false,
    json: true,
    watch: true,
};

#[test]
fn plain_list_prints_once() {
    let p = Fake::new(vec![Ok(load("usb-stick-mounted"))]);
    let (r, out, _) = go(&p, Opts::default());
    r.unwrap();
    assert!(out.contains("SanDisk Ultra 32 GB · ...4F2A"));
    assert_eq!(*p.log.lock().unwrap(), ["snapshot"]);
}

#[test]
fn a_failing_snapshot_exits_5() {
    let p = Fake::new(vec![Err(Error::Incomplete("no mounts".into()))]);
    let (r, out, _) = go(&p, Opts::default());
    let e = r.unwrap_err();
    assert_eq!(e.exit_code(), 5);
    assert_eq!(e.message().unwrap(), "incomplete system state: no mounts");
    assert_eq!(out, "");
}

#[test]
fn watch_starts_the_monitor_before_the_first_snapshot() {
    let p = Fake::new(vec![Ok(load("usb-stick-mounted"))]);
    let (r, out, _) = go(&p, WATCH);
    assert!(matches!(r, Err(CliError::Discovery(_))), "ends when the monitor stops");
    assert_eq!(p.log.lock().unwrap()[..2], ["watch", "snapshot"]);
    assert!(out.contains("SanDisk Ultra"));
}

#[test]
fn watch_reprints_on_every_change_separated_by_a_blank_line() {
    let p = Fake::new(vec![Ok(load("vm-virtio-root")), Ok(load("usb-stick-mounted"))]);
    let (r, out, _) = go(&p, WATCH);
    assert_eq!(r.unwrap_err().exit_code(), 5);
    let (first, second) = out.split_once("\n\n").expect("two prints");
    assert!(first.starts_with("No removable devices found."), "{out}");
    assert!(second.contains("SanDisk Ultra"), "{out}");
}

#[test]
fn watch_json_is_one_compact_object_per_line() {
    let p = Fake::new(vec![Ok(load("vm-virtio-root")), Ok(load("usb-stick-mounted"))]);
    let (_, out, _) = go(&p, WATCH_JSON);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    for l in lines {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        assert_eq!(v["schema"], 2);
    }
}

#[test]
fn a_snapshot_failing_after_the_first_print_is_reported_and_the_loop_goes_on() {
    let p = Fake::new(vec![
        Ok(load("vm-virtio-root")),
        Err(Error::Io("udev busy".into())),
        Ok(load("usb-stick-mounted")),
    ]);
    let (r, out, err) = go(&p, WATCH);
    assert_eq!(r.unwrap_err().exit_code(), 5);
    assert_eq!(err, "blankslate: I/O error: udev busy\n");
    assert!(out.contains("SanDisk Ultra"), "{out}");
}

#[test]
fn watch_setup_failure_exits_5_without_a_snapshot() {
    let mut p = Fake::new(vec![Ok(load("vm-virtio-root"))]);
    p.watch = Err(Error::Monitor("no netlink".into()));
    let (r, out, _) = go(&p, WATCH);
    let e = r.unwrap_err();
    assert_eq!(e.exit_code(), 5);
    assert_eq!(e.message().unwrap(), "device monitor: no netlink");
    assert_eq!(out, "");
    assert_eq!(*p.log.lock().unwrap(), ["watch"]);
}

#[test]
fn the_first_snapshot_failing_in_watch_mode_exits_5() {
    let p = Fake::new(vec![Err(Error::Io("boom".into()))]);
    let (r, _, _) = go(&p, WATCH);
    assert_eq!(r.unwrap_err().exit_code(), 5);
}

struct Closed;
impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_pipe_ends_quietly_with_exit_0() {
    let p = Fake::new(vec![Ok(load("usb-stick-mounted"))]);
    let e = run(&p, Opts::default(), &mut Closed, &mut Vec::new()).unwrap_err();
    assert_eq!(e.exit_code(), 0);
    assert_eq!(e.message(), None);
}

#[test]
fn another_write_error_exits_1() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("disk full"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let p = Fake::new(vec![Ok(load("usb-stick-mounted"))]);
    let e = run(&p, Opts::default(), &mut Full, &mut Vec::new()).unwrap_err();
    assert_eq!(e.exit_code(), 1);
}

#[test]
fn every_exit_code_has_its_number() {
    use blankslate::exit::Exit;
    let codes: Vec<u8> = Exit::ALL.iter().map(|e| e.code()).collect();
    assert_eq!(codes, [0, 1, 2, 3, 4, 5]);
}

#[test]
fn error_kinds_map_to_their_codes() {
    use blankslate::exit::Exit;
    assert_eq!(CliError::Discovery("x".into()).exit(), Exit::Discovery);
    assert_eq!(CliError::Usage("x".into()).exit(), Exit::Usage);
    assert_eq!(CliError::Io(io::Error::other("x")).exit(), Exit::Failed);
    assert_eq!(CliError::Io(io::ErrorKind::BrokenPipe.into()).exit(), Exit::Ok);
}

#[test]
fn clap_usage_errors_exit_2_and_help_prints_the_table_for_every_command() {
    use blankslate::exit::{Exit, HELP};
    use std::process::Command;
    let bin = env!("CARGO_BIN_EXE_blankslate");
    let status = Command::new(bin).arg("--nonsense").output().unwrap().status;
    assert_eq!(status.code(), Some(i32::from(Exit::Usage.code())));
    for args in [&["--help"][..], &["list", "--help"], &["show", "--help"]] {
        let out = Command::new(bin).args(args).output().unwrap();
        assert!(String::from_utf8(out.stdout).unwrap().contains(HELP), "{args:?}");
    }
}
