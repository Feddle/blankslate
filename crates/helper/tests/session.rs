//! Helper session tests (PRD §3.1, §4.2, §5.1.7) with a fake platform and in-memory devices. Nothing opens `/dev/*`.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::protocol::{
    self as wire, CancelTarget, ClientMsg, HelperMsg, JobOutcome, JobRequest, Method, Refusal, Verify,
};
use blankslate_core::{Block, Error, Fingerprint, Reason, SystemSnapshot, Verdict, discover};
use blankslate_helper::raw::{DiscardResult, IoFault, RawDevice};
use blankslate_helper::session::{DeviceOpener, End, Input, Session};
use blankslate_helper::testkit::{MemDevice, MemHandle, Script};

const SECTORS: u64 = 4096; // a 2 MiB stick
const BYTES: u64 = SECTORS * 512;

// ---- fixtures ----

fn fixture(name: &str) -> SystemSnapshot {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let text = std::fs::read_to_string(root.join("../../fixtures/snapshots").join(format!("{name}.json"))).unwrap();
    let mut snap: SystemSnapshot = serde_json::from_str(&text).unwrap();
    for b in &mut snap.block_devices {
        match b.name.as_str() {
            "sdb" => b.size_sectors = SECTORS,
            "sdb1" => b.size_sectors = SECTORS - 64,
            _ => {}
        }
    }
    snap
}

/// The usb-stick fixture with its partition unmounted: `Wipeable`, so the gate lets the job through.
fn stick() -> SystemSnapshot {
    let mut snap = fixture("usb-stick-mounted");
    snap.mounts.retain(|m| m.major_minor != "8:17");
    snap
}

/// The same stick, mounted as the fixture has it: `Blocked(Mounted)`.
fn mounted_stick() -> SystemSnapshot {
    fixture("usb-stick-mounted")
}

/// The stick grown past 512 GB: `Blocked(LargeNeedsAck)` only.
fn large_stick() -> SystemSnapshot {
    let mut snap = stick();
    for b in &mut snap.block_devices {
        if b.name == "sdb" {
            b.size_sectors = 600_000_000_000 / 512;
        }
    }
    snap
}

/// Adds a second stick `sdc`, a different device in every identifying field, or (with `twin`) identical to `sdb`
/// except for its kernel name.
fn with_second_stick(mut snap: SystemSnapshot, twin: bool) -> SystemSnapshot {
    let sdb = snap.block_devices.iter().find(|b| b.name == "sdb").unwrap();
    let mut text = serde_json::to_string(sdb)
        .unwrap()
        .replace("\"sdb\"", "\"sdc\"")
        .replace("8:16", "8:32");
    if !twin {
        text = text
            .replace("1-2", "1-3")
            .replace("0:2:1.0", "0:3:1.0")
            .replace("4C530001230508114F2A", "4C530001230508119ZZZ");
    }
    snap.block_devices.push(serde_json::from_str(&text).unwrap());
    snap
}

fn fingerprint(snap: &SystemSnapshot, kernel_name: &str) -> Fingerprint {
    discover(snap)
        .into_iter()
        .find(|d| d.platform.kernel_name == kernel_name)
        .unwrap_or_else(|| panic!("no {kernel_name} in the fixture"))
        .fingerprint
}

fn job(id: u32, fp: &Fingerprint, method: Method) -> JobRequest {
    JobRequest {
        job_id: id,
        fingerprint: fp.clone(),
        method,
        verify: Verify::Sampled,
        ack_large: false,
    }
}

// ---- fakes ----

/// Hands out `snapshots[i]` on the i-th call, then repeats the last: call 0 is `Plan`, the rest are `Start`.
struct FakePlatform {
    snapshots: Vec<SystemSnapshot>,
    calls: AtomicUsize,
}

impl FakePlatform {
    fn new(snapshots: Vec<SystemSnapshot>) -> Self {
        Self {
            snapshots,
            calls: AtomicUsize::new(0),
        }
    }
}

impl Platform for FakePlatform {
    fn snapshot(&self) -> blankslate_core::Result<SystemSnapshot> {
        let i = self.calls.fetch_add(1, Ordering::SeqCst).min(self.snapshots.len() - 1);
        Ok(self.snapshots[i].clone())
    }

    fn watch(&self, _tx: Sender<PlatformEvent>) -> blankslate_core::Result<WatchHandle> {
        Err(Error::Monitor("fake".into()))
    }

    fn unmount(&self, _device: &blankslate_core::Device) -> blankslate_core::Result<Vec<String>> {
        unreachable!("the helper never unmounts")
    }
}

#[derive(Default)]
struct FakeOpener {
    devices: Mutex<HashMap<String, Box<dyn RawDevice>>>,
    opened: Mutex<Vec<String>>,
}

impl FakeOpener {
    fn with(devices: Vec<(&str, Box<dyn RawDevice>)>) -> Self {
        Self {
            devices: Mutex::new(devices.into_iter().map(|(n, d)| (n.to_string(), d)).collect()),
            opened: Mutex::default(),
        }
    }

    fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }

    /// Makes `kernel_name` openable again (a device is handed out once).
    fn put(&self, kernel_name: &str, dev: Box<dyn RawDevice>) {
        self.devices.lock().unwrap().insert(kernel_name.to_string(), dev);
    }
}

impl DeviceOpener for FakeOpener {
    fn open(&self, kernel_name: &str) -> io::Result<Box<dyn RawDevice>> {
        self.opened.lock().unwrap().push(kernel_name.to_string());
        self.devices
            .lock()
            .unwrap()
            .remove(kernel_name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

fn mem(bytes: u64) -> (Box<dyn RawDevice>, MemHandle) {
    let dev = MemDevice::new(bytes, 512);
    let handle = dev.handle();
    (Box::new(dev), handle)
}

/// A device whose first write waits for the test, so a job can be held mid-run.
struct Gate {
    entered: AtomicBool,
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: AtomicBool::new(false),
            open: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn wait_entered(&self) {
        let start = Instant::now();
        while !self.entered.load(Ordering::SeqCst) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the job never started writing"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

struct Gated {
    inner: MemDevice,
    gate: Arc<Gate>,
}

impl RawDevice for Gated {
    fn size(&self) -> u64 {
        self.inner.size()
    }
    fn logical_sector(&self) -> u32 {
        self.inner.logical_sector()
    }
    fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize> {
        if !self.gate.entered.swap(true, Ordering::SeqCst) {
            let open = self.gate.open.lock().unwrap();
            let _ = self
                .gate
                .cv
                .wait_timeout_while(open, Duration::from_secs(10), |o| !*o)
                .unwrap();
        }
        self.inner.write_at(off, buf)
    }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read_at(off, buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
    fn drop_cache(&mut self) -> io::Result<()> {
        self.inner.drop_cache()
    }
    fn discard(&mut self, off: u64, len: u64, secure: bool) -> io::Result<DiscardResult> {
        self.inner.discard(off, len, secure)
    }
    fn classify(&self, err: &io::Error) -> IoFault {
        self.inner.classify(err)
    }
    fn is_gone(&self) -> bool {
        self.inner.is_gone()
    }
}

fn gated(bytes: u64) -> (Box<dyn RawDevice>, MemHandle, Arc<Gate>) {
    let inner = MemDevice::new(bytes, 512);
    let handle = inner.handle();
    let gate = Gate::new();
    (
        Box::new(Gated {
            inner,
            gate: gate.clone(),
        }),
        handle,
        gate,
    )
}

/// Parses each line the session writes and passes it on; fails like a closed pipe once `broken` is set.
struct Pipe {
    tx: Sender<HelperMsg>,
    partial: Vec<u8>,
    broken: Arc<AtomicBool>,
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        self.partial.extend_from_slice(buf);
        while let Some(i) = self.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=i).collect();
            let msg = wire::parse_helper(&line[..line.len() - 1]).expect("the helper sends valid messages");
            let _ = self.tx.send(msg);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Client {
    tx: Option<Sender<Input>>,
    rx: Receiver<HelperMsg>,
    broken: Arc<AtomicBool>,
}

impl Client {
    fn send(&self, msg: &ClientMsg) {
        self.send_raw(wire::encode(msg).trim_end().as_bytes());
    }

    fn send_raw(&self, line: &[u8]) {
        self.tx.as_ref().unwrap().send(Input::Line(line.to_vec())).unwrap();
    }

    fn eof(&mut self) {
        self.tx = None;
    }

    fn recv(&self) -> HelperMsg {
        self.rx
            .recv_timeout(Duration::from_secs(10))
            .expect("a message from the helper")
    }

    fn hello(&self) {
        self.send(&ClientMsg::hello("test"));
        assert!(matches!(self.recv(), HelperMsg::Ready { .. }));
    }

    /// Reads until every job in `ids` has finished; returns the outcomes by job id and the refusals seen.
    fn finished(&self, ids: &[u32]) -> HashMap<u32, JobOutcome> {
        let mut out = HashMap::new();
        while out.len() < ids.len() {
            if let HelperMsg::Finished { job_id, result, .. } = self.recv() {
                out.insert(job_id, result);
            }
        }
        out
    }

    fn accepted(&self, ids: &[u32]) {
        for id in ids {
            assert_eq!(self.recv(), HelperMsg::accepted(*id));
        }
    }
}

/// Runs a session against the fakes while `body` plays the caller. Returns how the session ended.
fn session(platform: &FakePlatform, opener: &FakeOpener, body: impl FnOnce(&mut Client)) -> End {
    let (itx, irx) = channel();
    let (otx, orx) = channel();
    let broken = Arc::new(AtomicBool::new(false));
    let mut pipe = Pipe {
        tx: otx,
        partial: Vec::new(),
        broken: broken.clone(),
    };
    thread::scope(|scope| {
        let handle = scope.spawn(move || {
            Session {
                platform,
                opener,
                helper_version: "test".into(),
            }
            .run(&irx, &mut pipe)
        });
        let mut client = Client {
            tx: Some(itx),
            rx: orx,
            broken,
        };
        body(&mut client);
        drop(client);
        handle.join().unwrap()
    })
}

// ---- tests ----

#[test]
fn two_jobs_run_in_parallel_and_the_devices_end_up_zeroed() {
    let snap = with_second_stick(stick(), false);
    let (fb, fc) = (fingerprint(&snap, "sdb"), fingerprint(&snap, "sdc"));
    let (db, hb) = mem(BYTES);
    let (dc, hc) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", db), ("sdc", dc)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![
            job(1, &fb, Method::Quick),
            job(2, &fc, Method::Zero),
        ]));
        c.accepted(&[1, 2]);
        c.send(&ClientMsg::start());
        let done = c.finished(&[1, 2]);
        for id in [1, 2] {
            assert!(matches!(done[&id], JobOutcome::Done { .. }), "{:?}", done[&id]);
        }
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert!(hb.data().iter().all(|&b| b == 0) && hc.data().iter().all(|&b| b == 0));
    assert_eq!(hb.violations() + hc.violations(), 0);
}

#[test]
fn a_replug_between_plan_and_start_is_refused_naming_the_field_and_nothing_is_opened() {
    let before = stick();
    let mut after = stick();
    for b in &mut after.block_devices {
        if b.name == "sdb" {
            b.udev.insert("ID_SERIAL_SHORT".into(), "4C530001230508110000".into());
        }
    }
    let fp = fingerprint(&before, "sdb");
    assert_ne!(fp, fingerprint(&after, "sdb"));
    let (dev, handle) = mem(BYTES);
    let platform = FakePlatform::new(vec![before, after]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert_eq!(
            c.recv(),
            HelperMsg::refused(1, Refusal::FingerprintDiffers { field: "serial".into() })
        );
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert_eq!(opener.opened(), Vec::<String>::new());
    assert_eq!(handle.ops(), vec![]);
}

#[test]
fn a_device_that_vanished_or_was_never_there_is_no_such_device() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let mut gone = snap.clone();
    gone.block_devices.retain(|b| !b.name.starts_with("sdb"));
    let platform = FakePlatform::new(vec![snap, gone]);
    let opener = FakeOpener::default();
    let mut stranger = fp.clone();
    stranger.sysfs_path = "/sys/devices/elsewhere".into();
    stranger.serial = Some("OTHER".into());
    stranger.by_id = None;
    stranger.bus_path = None;
    let end = session(&platform, &opener, |c| {
        c.hello();
        // Job 2 matches nothing at Plan; job 1 matches and then vanishes before Start.
        c.send(&ClientMsg::plan(vec![
            job(1, &fp, Method::Quick),
            job(2, &stranger, Method::Quick),
        ]));
        assert_eq!(c.recv(), HelperMsg::accepted(1));
        assert_eq!(c.recv(), HelperMsg::refused(2, Refusal::NoSuchDevice));
        c.send(&ClientMsg::start());
        assert_eq!(c.recv(), HelperMsg::refused(1, Refusal::NoSuchDevice));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn a_swap_that_appears_at_start_is_refused_by_the_gate_run_again() {
    let before = stick();
    let mut after = stick();
    after.swaps = vec!["/dev/sdb1".into()];
    after.swap_devices = vec!["8:17".into()];
    let fp = fingerprint(&before, "sdb");
    let platform = FakePlatform::new(vec![before, after]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert_eq!(
            c.recv(),
            HelperMsg::refused(
                1,
                Refusal::NotWipeable {
                    verdict: Verdict::Protected { reason: Reason::Swap }
                }
            )
        );
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn a_mounted_stick_is_refused_at_plan_even_with_ack_large() {
    let snap = mounted_stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        let mut j = job(1, &fp, Method::Quick);
        j.ack_large = true;
        c.send(&ClientMsg::plan(vec![j]));
        match c.recv() {
            HelperMsg::Refused {
                refusal: Refusal::NotWipeable { verdict },
                ..
            } => assert!(matches!(
                verdict,
                Verdict::Blocked { ref blocks, .. } if matches!(blocks[..], [Block::Mounted { .. }])
            )),
            other => panic!("expected a NotWipeable refusal, got {other:?}"),
        }
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn a_large_device_needs_ack_large_and_without_it_nothing_is_opened() {
    let snap = large_stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        match c.recv() {
            HelperMsg::Refused {
                refusal: Refusal::NotWipeable { verdict },
                ..
            } => assert!(matches!(
                verdict,
                Verdict::Blocked { ref blocks, .. } if matches!(blocks[..], [Block::LargeNeedsAck { .. }])
            )),
            other => panic!("expected a NotWipeable refusal, got {other:?}"),
        }
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn a_large_device_with_ack_large_is_accepted_at_plan() {
    let snap = large_stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        let mut j = job(1, &fp, Method::Quick);
        j.ack_large = true;
        c.send(&ClientMsg::plan(vec![j]));
        c.accepted(&[1]);
        c.send(&ClientMsg::bye());
    });
}

#[test]
fn a_device_holding_the_helpers_own_filesystem_is_refused_at_plan_and_at_start() {
    // The same stick, but the helper's executable now lives on its partition (as in the running-from-stick fixture).
    let ok = stick();
    let mut running_from = stick();
    running_from.running_from = vec!["8:17".into()];
    let fp = fingerprint(&ok, "sdb");
    let refusal = |id| {
        HelperMsg::refused(
            id,
            Refusal::NotWipeable {
                verdict: Verdict::Protected {
                    reason: Reason::RunningFrom,
                },
            },
        )
    };

    // At Plan.
    let platform = FakePlatform::new(vec![running_from.clone()]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        assert_eq!(c.recv(), refusal(1));
        c.send(&ClientMsg::bye());
    });

    // At Start: fine at Plan, then the helper finds itself on the stick.
    let platform = FakePlatform::new(vec![ok, running_from]);
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert_eq!(c.recv(), refusal(1));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn what_was_opened_must_have_the_fingerprints_size_or_it_is_dropped_unwritten() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    // The node now holds a bigger device than the snapshot described (a replug that reused the kernel name).
    let (wrong, handle) = mem(BYTES * 2);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", wrong)]);
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert_eq!(
            c.recv(),
            HelperMsg::refused(
                1,
                Refusal::FingerprintDiffers {
                    field: "capacity_bytes".into()
                }
            )
        );
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), ["sdb"]);
    assert!(
        handle.ops().is_empty(),
        "nothing was written or read: {:?}",
        handle.ops()
    );
}

#[test]
fn an_open_that_fails_is_a_refusal_not_a_crash() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default(); // no device registered: the open fails
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(
            c.recv(),
            HelperMsg::Refused {
                refusal: Refusal::OpenFailed { .. },
                ..
            }
        ));
        c.send(&ClientMsg::bye());
    });
}

#[test]
fn duplicate_job_ids_and_two_jobs_naming_one_device_are_refused() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![
            job(1, &fp, Method::Quick),
            job(1, &fp, Method::Quick),
            job(2, &fp, Method::Quick),
        ]));
        assert_eq!(c.recv(), HelperMsg::accepted(1));
        assert_eq!(c.recv(), HelperMsg::refused(1, Refusal::Duplicate));
        assert_eq!(c.recv(), HelperMsg::refused(2, Refusal::Duplicate));
        c.send(&ClientMsg::bye());
    });
}

/// A serial-less stick of one model, size and bus path, as `diskseq` is the only thing that can tell it from another.
fn serial_less_stick(diskseq: u64) -> SystemSnapshot {
    let mut snap = stick();
    for b in &mut snap.block_devices {
        if b.name == "sdb" {
            b.udev.remove("ID_SERIAL_SHORT");
            b.diskseq = diskseq;
        }
    }
    snap
}

#[test]
fn a_same_size_replacement_of_a_serial_less_device_is_refused_at_plan_and_at_start() {
    let confirmed = serial_less_stick(301);
    let fp = fingerprint(&confirmed, "sdb");
    // The replacement differs from the confirmed device in `diskseq` and nothing else.
    let replaced = serial_less_stick(305);
    let mut other = fingerprint(&replaced, "sdb");
    assert_ne!(fp, other);
    other.diskseq = fp.diskseq;
    assert_eq!(fp, other, "diskseq must be the only difference");

    // At Plan: the confirmation predates the replacement.
    let (dev, handle) = mem(BYTES);
    let platform = FakePlatform::new(vec![replaced.clone()]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        assert_eq!(
            c.recv(),
            HelperMsg::refused(
                1,
                Refusal::FingerprintDiffers {
                    field: "diskseq".into()
                }
            )
        );
        c.send(&ClientMsg::bye());
    });
    assert_eq!(opener.opened(), Vec::<String>::new());
    assert_eq!(handle.ops(), vec![]);

    // At Start: the replacement lands between Plan and the open.
    let (dev, handle) = mem(BYTES);
    let platform = FakePlatform::new(vec![confirmed, replaced]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert_eq!(
            c.recv(),
            HelperMsg::refused(
                1,
                Refusal::FingerprintDiffers {
                    field: "diskseq".into()
                }
            )
        );
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert_eq!(opener.opened(), Vec::<String>::new());
    assert_eq!(handle.ops(), vec![]);
}

#[test]
fn two_devices_with_one_fingerprint_are_ambiguous_and_never_guessed() {
    let snap = with_second_stick(stick(), true);
    let fp = fingerprint(&snap, "sdb");
    assert_eq!(fp, fingerprint(&snap, "sdc"));
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        assert_eq!(c.recv(), HelperMsg::refused(1, Refusal::Ambiguous));
        c.send(&ClientMsg::bye());
    });
}

#[test]
fn messages_out_of_order_end_the_session_with_an_error() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::default();
    let cases: Vec<(&str, Vec<ClientMsg>)> = vec![
        ("plan before hello", vec![ClientMsg::plan(vec![])]),
        ("bye before hello", vec![ClientMsg::bye()]),
        ("start before plan", vec![ClientMsg::hello("t"), ClientMsg::start()]),
        (
            "cancel of a job never planned, before any plan",
            vec![ClientMsg::hello("t"), ClientMsg::cancel(CancelTarget::Job(1))],
        ),
        (
            "cancel of one job while only planned",
            vec![
                ClientMsg::hello("t"),
                ClientMsg::plan(vec![job(1, &fp, Method::Quick)]),
                ClientMsg::cancel(CancelTarget::Job(1)),
            ],
        ),
        ("hello twice", vec![ClientMsg::hello("t"), ClientMsg::hello("t")]),
        (
            "plan twice without a start",
            vec![
                ClientMsg::hello("t"),
                ClientMsg::plan(vec![job(1, &fp, Method::Quick)]),
                ClientMsg::plan(vec![job(2, &fp, Method::Quick)]),
            ],
        ),
        (
            "start after a plan that accepted nothing",
            vec![
                ClientMsg::hello("t"),
                ClientMsg::plan(vec![]),
                ClientMsg::start(),
                ClientMsg::start(),
            ],
        ),
    ];
    for (name, msgs) in cases {
        let end = session(&platform, &opener, |c| {
            for m in &msgs {
                c.send(m);
            }
            let mut last = None;
            while let Ok(m) = c.rx.recv_timeout(Duration::from_secs(10)) {
                last = Some(m);
            }
            assert!(matches!(last, Some(HelperMsg::Error { .. })), "{name}: {last:?}");
        });
        assert_eq!(end, End::ProtocolError, "{name}");
    }
    assert_eq!(opener.opened(), Vec::<String>::new());
}

#[test]
fn bad_lines_end_the_session_with_an_error() {
    let platform = FakePlatform::new(vec![stick()]);
    let opener = FakeOpener::default();
    let long = vec![b'x'; wire::MAX_LINE + 1];
    let lines: [(&str, &[u8]); 5] = [
        ("unknown version", br#"{"type":"hello","v":2,"client":"t"}"#),
        (
            "unknown field",
            br#"{"type":"hello","v":1,"client":"t","path":"/dev/sda"}"#,
        ),
        ("not json", b"hello"),
        ("unknown type", br#"{"type":"format","v":1}"#),
        ("too long", &long),
    ];
    for (name, line) in lines {
        let end = session(&platform, &opener, |c| {
            c.send_raw(line);
            assert!(matches!(c.recv(), HelperMsg::Error { .. }), "{name}");
        });
        assert_eq!(end, End::ProtocolError, "{name}");
    }
}

#[test]
fn cancel_stops_one_job_and_leaves_the_other_running_to_the_end() {
    let snap = with_second_stick(stick(), false);
    let (fb, fc) = (fingerprint(&snap, "sdb"), fingerprint(&snap, "sdc"));
    let (db, hb, gate) = gated(BYTES);
    let (dc, hc) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", db), ("sdc", dc)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![
            job(1, &fb, Method::Multipass),
            job(2, &fc, Method::Zero),
        ]));
        c.accepted(&[1, 2]);
        c.send(&ClientMsg::start());
        gate.wait_entered();
        c.send(&ClientMsg::cancel(CancelTarget::Job(1)));
        // Cancel of a job the caller never planned is an error; of a planned one it is not (checked below).
        thread::sleep(Duration::from_millis(100));
        gate.release();
        let done = c.finished(&[1, 2]);
        assert!(matches!(done[&1], JobOutcome::Cancelled { .. }), "{:?}", done[&1]);
        assert!(matches!(done[&2], JobOutcome::Done { .. }), "{:?}", done[&2]);
        // A late cancel of a finished job is not an error.
        c.send(&ClientMsg::cancel(CancelTarget::Job(1)));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert!(hc.data().iter().all(|&b| b == 0));
    assert!(
        hb.data().iter().any(|&b| b != 0),
        "the cancelled job did not run to the end"
    );
}

#[test]
fn cancel_of_a_job_never_planned_is_a_protocol_error() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (dev, _) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        c.finished(&[1]);
        c.send(&ClientMsg::cancel(CancelTarget::Job(99)));
        assert!(matches!(c.recv(), HelperMsg::Error { .. }));
    });
    assert_eq!(end, End::ProtocolError);
}

#[test]
fn a_caller_that_vanishes_mid_job_gets_every_job_cancelled_and_the_session_returns() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (dev, handle, gate) = gated(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let (rx, end) = {
        let mut seen = None;
        let end = session(&platform, &opener, |c| {
            c.hello();
            c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Multipass)]));
            c.accepted(&[1]);
            c.send(&ClientMsg::start());
            gate.wait_entered();
            c.eof();
            // The session sets the cancel flag on end of input; only then does the held write return.
            thread::sleep(Duration::from_millis(150));
            gate.release();
            let done = c.finished(&[1]);
            seen = Some(done);
        });
        (seen.unwrap(), end)
    };
    assert_eq!(end, End::CallerGone);
    assert!(matches!(rx[&1], JobOutcome::Cancelled { .. }), "{:?}", rx[&1]);
    assert!(handle.data().iter().any(|&b| b != 0), "a cancelled wipe stops early");
}

#[test]
fn an_output_that_fails_ends_the_session_after_the_jobs_stop() {
    // Failing at the first reply.
    let platform = FakePlatform::new(vec![stick()]);
    let opener = FakeOpener::default();
    let end = session(&platform, &opener, |c| {
        c.broken.store(true, Ordering::SeqCst);
        c.send(&ClientMsg::hello("t"));
        thread::sleep(Duration::from_millis(100));
    });
    assert_eq!(end, End::OutputClosed);

    // Failing while a job runs: the job is cancelled and waited for, then the session ends.
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (dev, handle, gate) = gated(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Multipass)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        gate.wait_entered();
        c.broken.store(true, Ordering::SeqCst);
        gate.release(); // the job ends, its Finished cannot be delivered
        thread::sleep(Duration::from_millis(300));
    });
    assert_eq!(end, End::OutputClosed);
    assert!(handle.data().iter().any(|&b| b != 0));
}

// ---- bs-3yph: the opened device's own diskseq ----

fn stick_with_diskseq(diskseq: u64) -> SystemSnapshot {
    let mut snap = stick();
    for b in &mut snap.block_devices {
        if b.name == "sdb" {
            b.diskseq = diskseq;
        }
    }
    snap
}

/// Plans and starts one job of `method` on `sdb` of `snap`, the opener handing out `dev`. Returns the first Refused
/// or Finished the caller saw, the opener's log and the device handle.
fn run_one(snap: SystemSnapshot, dev: MemDevice, method: Method) -> (HelperMsg, Vec<String>, MemHandle) {
    let fp = fingerprint(&snap, "sdb");
    let handle = dev.handle();
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", Box::new(dev))]);
    let mut seen = None;
    session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, method)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        loop {
            let m = c.recv();
            if matches!(m, HelperMsg::Refused { .. } | HelperMsg::Finished { .. }) {
                seen = Some(m);
                break;
            }
        }
        c.send(&ClientMsg::bye());
    });
    (seen.unwrap(), opener.opened(), handle)
}

fn device_with(script: Script) -> MemDevice {
    MemDevice::scripted(BYTES, 512, script)
}

fn run_with_reported_diskseq(snap_seq: u64, reported: Option<u64>) -> (HelperMsg, Vec<String>, MemHandle) {
    let script = Script {
        diskseq: reported,
        ..Default::default()
    };
    run_one(stick_with_diskseq(snap_seq), device_with(script), Method::Zero)
}

#[test]
fn an_opened_device_with_the_fingerprints_diskseq_is_written() {
    let (msg, _, handle) = run_with_reported_diskseq(77, Some(77));
    assert!(matches!(msg, HelperMsg::Finished { .. }), "{msg:?}");
    assert!(!handle.ops().is_empty(), "the job wrote to the device");
}

#[test]
fn an_opened_device_with_another_diskseq_is_refused_and_nothing_is_written() {
    let (msg, opened, handle) = run_with_reported_diskseq(77, Some(78));
    assert_eq!(
        msg,
        HelperMsg::refused(
            1,
            Refusal::FingerprintDiffers {
                field: "diskseq".into()
            }
        )
    );
    assert_eq!(opened, ["sdb"]);
    assert!(handle.ops().is_empty(), "{:?}", handle.ops());
}

#[test]
fn a_device_that_cannot_report_a_diskseq_or_a_fingerprint_without_one_keeps_todays_behaviour() {
    // The device says nothing: the job runs.
    let (msg, _, handle) = run_with_reported_diskseq(77, None);
    assert!(matches!(msg, HelperMsg::Finished { .. }), "{msg:?}");
    assert!(!handle.ops().is_empty(), "the job wrote to the device");
    // The fingerprint has none (kernel before 5.15 at snapshot time): whatever the device reports is not compared.
    let (msg, _, handle) = run_with_reported_diskseq(0, Some(5));
    assert!(matches!(msg, HelperMsg::Finished { .. }), "{msg:?}");
    assert!(!handle.ops().is_empty(), "the job wrote to the device");
}

#[test]
fn a_diskseq_query_that_fails_is_an_open_failure_and_nothing_is_written() {
    let script = Script {
        diskseq: Some(77),
        diskseq_fails: true,
        ..Default::default()
    };
    let (msg, opened, handle) = run_one(stick_with_diskseq(77), device_with(script), Method::Zero);
    assert_eq!(
        msg,
        HelperMsg::refused(
            1,
            Refusal::OpenFailed {
                message: "diskseq query failed".into()
            }
        )
    );
    assert_eq!(opened, ["sdb"]);
    assert!(handle.ops().is_empty(), "{:?}", handle.ops());
}

// ---- bs-gntl: the helper's own Discard gate ----

fn stick_without_discard() -> SystemSnapshot {
    let mut snap = stick();
    for b in &mut snap.block_devices {
        if b.name == "sdb" {
            b.discard_max_bytes = 0;
        }
    }
    snap
}

#[test]
fn discard_on_a_device_without_discard_support_is_refused_before_anything_is_opened() {
    let (msg, opened, handle) = run_one(stick_without_discard(), device_with(Script::default()), Method::Discard);
    assert_eq!(msg, HelperMsg::refused(1, Refusal::DiscardUnsupported));
    assert!(opened.is_empty(), "{opened:?}");
    assert!(handle.ops().is_empty(), "nothing was opened, so nothing was written");
}

#[test]
fn discard_on_a_supporting_device_and_other_methods_on_a_non_supporting_one_go_ahead() {
    let (msg, opened, _) = run_one(stick(), device_with(Script::default()), Method::Discard);
    assert!(matches!(msg, HelperMsg::Finished { .. }), "{msg:?}");
    assert_eq!(opened, ["sdb"]);
    let (msg, opened, handle) = run_one(stick_without_discard(), device_with(Script::default()), Method::Zero);
    assert!(matches!(msg, HelperMsg::Finished { .. }), "{msg:?}");
    assert_eq!(opened, ["sdb"]);
    assert!(!handle.ops().is_empty(), "the job wrote to the device");
}

// ---- several batches in one session (H2, bs-5uxc) ----

#[test]
fn two_batches_in_one_session_the_second_on_a_device_the_first_wiped() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (d1, h1) = mem(BYTES);
    let (d2, h2) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", d1)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(c.finished(&[1])[&1], JobOutcome::Done { .. }));
        // The same job id, the same device, planned again on a fresh snapshot.
        opener.put("sdb", d2);
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(c.finished(&[1])[&1], JobOutcome::Done { .. }));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert_eq!(opener.opened(), ["sdb", "sdb"]);
    assert!(h1.data().iter().all(|&b| b == 0) && h2.data().iter().all(|&b| b == 0));
    // Plan, then Start's re-check, for each batch: a snapshot per step, none carried over.
    assert_eq!(platform.calls.load(Ordering::SeqCst), 4);
}

#[test]
fn a_plan_while_running_is_refused_as_out_of_order_and_the_running_job_is_cancelled() {
    let snap = with_second_stick(stick(), false);
    let (fb, fc) = (fingerprint(&snap, "sdb"), fingerprint(&snap, "sdc"));
    let (db, _hb, gate) = gated(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", db)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fb, Method::Multipass)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        gate.wait_entered();
        c.send(&ClientMsg::plan(vec![job(2, &fc, Method::Quick)]));
        gate.release();
        let mut saw_error = false;
        let mut cancelled = false;
        while let Ok(m) = c.rx.recv_timeout(Duration::from_secs(10)) {
            match m {
                HelperMsg::Error { .. } => saw_error = true,
                HelperMsg::Finished { job_id: 1, result, .. } => {
                    cancelled = matches!(result, JobOutcome::Cancelled { .. });
                }
                _ => {}
            }
        }
        assert!(saw_error, "a Plan while Running is an error");
        assert!(cancelled, "the running job is cancelled when the session ends");
    });
    assert_eq!(end, End::ProtocolError);
    assert_eq!(opener.opened(), ["sdb"], "job 2 was never opened");
}

#[test]
fn a_batch_in_which_every_job_is_refused_leaves_the_session_ready_for_the_next_plan() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let mut gone = fp.clone();
    gone.capacity_bytes += 512;
    let (dev, h) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &gone, Method::Quick)]));
        assert!(matches!(c.recv(), HelperMsg::Refused { job_id: 1, .. }));
        // No Start: nothing was accepted, so the driver sends none.
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(c.finished(&[1])[&1], JobOutcome::Done { .. }));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert!(h.data().iter().all(|&b| b == 0));
}

#[test]
fn a_cancel_after_the_batch_settled_does_nothing_and_the_next_batch_is_unaffected() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (d1, _) = mem(BYTES);
    let (d2, h2) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", d1)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        c.finished(&[1]);
        // Both land in Idle, in order before the next Plan: no reply, no error, no effect on what follows.
        c.send(&ClientMsg::cancel(CancelTarget::All));
        c.send(&ClientMsg::cancel(CancelTarget::Job(1)));
        opener.put("sdb", d2);
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(c.finished(&[1])[&1], JobOutcome::Done { .. }));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert!(h2.data().iter().all(|&b| b == 0), "the second batch ran to the end");
}

#[test]
fn a_cancel_all_before_any_plan_does_nothing() {
    let platform = FakePlatform::new(vec![stick()]);
    let opener = FakeOpener::default();
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::cancel(CancelTarget::All));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
}

#[test]
fn bye_between_batches_ends_the_session_cleanly() {
    let snap = stick();
    let fp = fingerprint(&snap, "sdb");
    let (dev, _) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", dev)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![job(1, &fp, Method::Quick)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        c.finished(&[1]);
        c.send(&ClientMsg::bye());
        // The session returned: nothing more is written.
        assert!(c.rx.recv_timeout(Duration::from_millis(300)).is_err());
    });
    assert_eq!(end, End::Bye);
}

#[test]
fn cancel_all_while_planned_finishes_the_accepted_jobs_as_cancelled_opens_nothing_and_readies_the_session() {
    let snap = with_second_stick(stick(), false);
    let (fb, fc) = (fingerprint(&snap, "sdb"), fingerprint(&snap, "sdc"));
    let (db, hb) = mem(BYTES);
    let (dc, _) = mem(BYTES);
    let platform = FakePlatform::new(vec![snap]);
    let opener = FakeOpener::with(vec![("sdb", db), ("sdc", dc)]);
    let end = session(&platform, &opener, |c| {
        c.hello();
        c.send(&ClientMsg::plan(vec![
            job(1, &fb, Method::Zero),
            job(2, &fc, Method::Zero),
        ]));
        c.accepted(&[1, 2]);
        c.send(&ClientMsg::cancel(CancelTarget::All));
        // One Finished(cancelled) per accepted job, in plan order, before anything else.
        for id in [1, 2] {
            match c.recv() {
                HelperMsg::Finished { job_id, result, .. } => {
                    assert_eq!(job_id, id);
                    assert!(matches!(result, JobOutcome::Cancelled { .. }), "{result:?}");
                }
                other => panic!("expected Finished for {id}, got {other:?}"),
            }
        }
        assert_eq!(opener.opened(), Vec::<String>::new());
        // The cancelled batch's ids stay known until the next Plan: a late Cancel(Job) of one is a no-op, not an error.
        c.send(&ClientMsg::cancel(CancelTarget::Job(1)));
        // Ready for another batch without a new session; ids are known afresh, so 1 and 2 may repeat.
        c.send(&ClientMsg::plan(vec![job(1, &fb, Method::Zero)]));
        c.accepted(&[1]);
        c.send(&ClientMsg::start());
        assert!(matches!(c.finished(&[1])[&1], JobOutcome::Done { .. }));
        c.send(&ClientMsg::bye());
    });
    assert_eq!(end, End::Bye);
    assert_eq!(opener.opened(), ["sdb"]);
    assert!(hb.data().iter().all(|&b| b == 0));
}
