//! The real-device suite (PRD §11, §13.4): `blankslate wipe` against loop devices made by the operator's
//! `blankslate-loop` wrapper, through the real `blankslate-helper` started directly (`Launch::Direct`, test-devices).
//! It runs only with `BLANKSLATE_LOOP_TESTS=1`, which `scripts/verify` sets after checking the wrapper is installed.
//!
//! This file is the one test file allowed to name `/dev/loopN`: it writes signatures and a baseline to loops the
//! wrapper handed to this user, and reads them back. Every path comes from `blankslate-loop attach`. The test closes
//! (after `sync_all`) every descriptor it opened before the helper opens the device `O_EXCL`.
//! Same-size wrapper loops have the same display tag (no serial), so cases that wipe several differ their sizes.
//! Run with `--test-threads=1 --nocapture` to see the MB/s lines.
#![cfg(feature = "test-devices")]

mod support;

use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use blankslate::cancel::CancelToken;
use blankslate::exit::Exit;
use blankslate::link::{HelperLink, Threaded};
use blankslate::list::build;
use blankslate::wipe::{Args, Env, Format, SystemClock, run};
use blankslate_core::Verdict;
use blankslate_core::discover::TEST_LOOP_DIR;
use blankslate_core::platform::Platform;
use blankslate_core::platform::{self, HelperConn, Launch};
use blankslate_core::protocol::{Method, Verify};
use serde_json::Value;

const WRAPPER: &str = "/usr/local/sbin/blankslate-loop";
const MARKER: &[u8] = b"BLANKSLATE_TEST_DEVICES_BUILD";
const MIB: u64 = 1024 * 1024;

// ---------------------------------------------------------------------------------------------------------------
// The suite: gating, the cross-process lock, leftovers.

static CASES: Mutex<()> = Mutex::new(());
static LOCK: OnceLock<File> = OnceLock::new();

fn enabled() -> bool {
    std::env::var("BLANKSLATE_LOOP_TESTS").is_ok_and(|v| v == "1")
}

/// The wrapper's loops are machine-global, and several worktrees run verify. A lock file serialises whole suites; the
/// leftovers cleared under it can only be ours from a killed run. Cases of one suite share a mutex, which a panic in
/// one case does not poison for the rest.
fn suite() -> Option<MutexGuard<'static, ()>> {
    if !enabled() {
        eprintln!("skipped: BLANKSLATE_LOOP_TESTS is not 1 (scripts/verify sets it)");
        return None;
    }
    let guard = CASES.lock().unwrap_or_else(PoisonError::into_inner);
    LOCK.get_or_init(|| {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("blankslate-loop-suite.lock"))
            .expect("lock file");
        file.lock().expect("lock the suite");
        for line in wrapper(&["list"]).lines() {
            if let Some(dev) = line.split_whitespace().next() {
                let _ = try_wrapper(&["detach", dev]);
            }
        }
        wait_unlisted(None);
        file
    });
    Some(guard)
}

fn try_wrapper(args: &[&str]) -> Result<String, String> {
    let out = Command::new("sudo")
        .args(["-n", WRAPPER])
        .args(args)
        .output()
        .map_err(|e| format!("sudo: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn wrapper(args: &[&str]) -> String {
    try_wrapper(args).unwrap_or_else(|e| {
        panic!("sudo -n {WRAPPER} {args:?} failed: {e}\nInstall scripts/host/ (README, Setup; scripts/host/README.md)")
    })
}

/// Polls `list` until `dev` (or, with `None`, anything) is gone. After `losetup -d` on a busy device the loop
/// autoclears only when the helper closes it, and `list` can show it until then. `true` if it went.
fn wait_unlisted(dev: Option<&str>) -> bool {
    for _ in 0..100 {
        let listed = wrapper(&["list"]);
        let gone = match dev {
            Some(d) => !listed.lines().any(|l| l.split_whitespace().next() == Some(d)),
            None => listed.trim().is_empty(),
        };
        if gone {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// A wrapper-made loop device, detached when dropped (also on panic).
struct LoopDev {
    path: String,
    live: bool,
}

impl LoopDev {
    fn attach(mb: u64) -> Self {
        let path = wrapper(&["attach", &mb.to_string()]).trim().to_string();
        assert!(path.starts_with("/dev/loop"), "unexpected attach output {path:?}");
        Self { path, live: true }
    }

    fn name(&self) -> &str {
        self.path.trim_start_matches("/dev/")
    }

    /// Detaches through the wrapper, like a stick pulled out. The device is autocleared once its last user closes it.
    fn detach(&mut self) {
        if self.live {
            self.live = false;
            let _ = try_wrapper(&["detach", &self.path]);
        }
    }

    fn size(&self) -> u64 {
        File::open(&self.path)
            .and_then(|mut f| f.seek(SeekFrom::End(0)))
            .unwrap_or_else(|e| panic!("size of {}: {e}", self.path))
    }

    /// Writes `data` at `offset` as the user, synced and closed before the helper opens the device `O_EXCL`.
    fn write_at(&self, offset: u64, data: &[u8]) {
        let mut f = File::options()
            .write(true)
            .open(&self.path)
            .expect("open the loop to write");
        f.seek(SeekFrom::Start(offset)).unwrap();
        f.write_all(data).unwrap();
        f.sync_all().unwrap();
    }

    fn fill(&self, byte: u8) {
        let chunk = vec![byte; usize::try_from(MIB).unwrap()];
        let mut f = File::options()
            .write(true)
            .open(&self.path)
            .expect("open the loop to write");
        for _ in 0..self.size() / MIB {
            f.write_all(&chunk).unwrap();
        }
        f.sync_all().unwrap();
    }

    /// Reads `[offset, offset+len)` in 1 MiB pieces, closing the descriptor before it returns.
    fn read_chunks(&self, offset: u64, len: u64, mut f: impl FnMut(&[u8])) {
        let mut file = File::open(&self.path).expect("open the loop to read");
        file.seek(SeekFrom::Start(offset)).unwrap();
        let mut buf = vec![0u8; usize::try_from(MIB).unwrap()];
        let mut left = len;
        while left > 0 {
            let n = usize::try_from(left.min(MIB)).unwrap();
            file.read_exact(&mut buf[..n]).unwrap();
            f(&buf[..n]);
            left -= n as u64;
        }
    }

    fn read_vec(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut v = Vec::new();
        self.read_chunks(offset, len as u64, |c| v.extend_from_slice(c));
        v
    }

    fn assert_zero(&self, what: &str) {
        let mut bad = None;
        let mut at = 0u64;
        self.read_chunks(0, self.size(), |c| {
            if bad.is_none() {
                bad = c.iter().position(|b| *b != 0).map(|i| at + i as u64);
            }
            at += c.len() as u64;
        });
        assert!(bad.is_none(), "{what}: {} is not zero at byte {:?}", self.path, bad);
    }
}

impl Drop for LoopDev {
    fn drop(&mut self) {
        let was_live = self.live;
        self.detach();
        let gone = !was_live || wait_unlisted(Some(&self.path));
        assert!(
            gone || std::thread::panicking(),
            "{} is still attached after detach",
            self.path
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Binaries and the marker.

fn bin(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().parent().unwrap().join(name);
    assert!(
        path.exists(),
        "{} is missing: cargo build -p blankslate-helper --features test-devices (scripts/verify does)",
        path.display()
    );
    path
}

fn holds_marker(path: &Path) -> bool {
    let data = std::fs::read(path).unwrap();
    data.windows(MARKER.len()).any(|w| w == MARKER)
}

/// The helper must be a test-devices build: otherwise it sees every loop as `Virtual` and refuses all of them.
fn helper() -> PathBuf {
    let helper = bin("blankslate-helper");
    assert!(
        holds_marker(&helper),
        "{} was built without test-devices: cargo build -p blankslate-helper --features test-devices",
        helper.display()
    );
    helper
}

#[test]
fn the_cli_and_the_helper_builds_carry_the_test_devices_marker() {
    let Some(_s) = suite() else { return };
    assert!(
        holds_marker(&std::env::current_exe().unwrap()),
        "the CLI test build has no marker"
    );
    helper();
}

// ---------------------------------------------------------------------------------------------------------------
// Driving `blankslate wipe` in-process against real discovery.

struct Ran {
    exit: Exit,
    history: Vec<Value>,
    err: String,
    wall: Duration,
}

/// Collects the `--json` events line by line and hands each to `on_event`.
struct Events<'a> {
    partial: Vec<u8>,
    seen: Vec<Value>,
    on_event: Box<dyn FnMut(&Value) + 'a>,
}

impl Write for Events<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for b in buf {
            if *b == b'\n' {
                if let Ok(v) = serde_json::from_slice::<Value>(&self.partial) {
                    (self.on_event)(&v);
                    if v["event"] != "progress" {
                        self.seen.push(v);
                    }
                }
                self.partial.clear();
            } else {
                self.partial.push(*b);
            }
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The tag of a wrapper loop in the live discovery, which must be `Wipeable` in the test build.
fn wipeable_tag(dev: &LoopDev) -> String {
    let snap = platform::current().snapshot().expect("snapshot");
    let list = build(&snap);
    let e = list
        .removable
        .iter()
        .chain(list.protected.iter())
        .find(|e| e.device.platform.kernel_name == dev.name())
        .unwrap_or_else(|| panic!("{} is not in the discovery", dev.name()));
    assert!(
        matches!(e.verdict, Verdict::Wipeable { .. }),
        "{} is not wipeable in the test build: {:?}",
        dev.name(),
        e.verdict
    );
    e.device.display_tag.clone()
}

fn history_path(case: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("bs-loop-{}-{case}/history.jsonl", std::process::id()));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    path
}

fn lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn drive(
    case: &str,
    names: &[String],
    method: Method,
    verify: Verify,
    before_spawn: &dyn Fn(),
    on_event: impl FnMut(&Value),
    tags: &[String],
) -> Ran {
    let helper = helper();
    let history = history_path(case);
    let args = Args {
        devices: names.to_vec(),
        method,
        verify: Some(verify),
        format: Format::None,
        label: None,
        dry_run: false,
        yes: true,
        confirm: tags.iter().map(|t| blankslate::confirm::suffix(t)).collect(),
        ack_large: vec![],
        json: true,
    };
    let spawn = || {
        before_spawn();
        HelperConn::spawn(&Launch::Direct { path: helper.clone() })
            .map(|c| Box::new(Threaded::new(c)) as Box<dyn HelperLink>)
    };
    let platform = platform::current();
    let mut out = Events {
        partial: vec![],
        seen: vec![],
        on_event: Box::new(on_event),
    };
    let mut err = Vec::new();
    let started = Instant::now();
    let exit = run(
        &mut Env {
            platform: &platform,
            spawn: &spawn,
            cancel: &CancelToken::new(),
            clock: &SystemClock::new(),
            input: &mut std::io::empty(),
            out: &mut out,
            err: &mut err,
            interactive: false,
            out_tty: false,
            history: Some(history.clone()),
            hostname: "loop-suite".into(),
            grace_secs: 0,
        },
        &args,
    );
    Ran {
        exit,
        history: lines(&history),
        err: format!(
            "{}\n{}",
            String::from_utf8_lossy(&err),
            out.seen.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
        ),
        wall: started.elapsed(),
    }
}

/// Wipes `devs` in one run and checks the history: one line per job, all `outcome`.
fn wipe_all(case: &str, devs: &[&LoopDev], method: Method, verify: Verify) -> Ran {
    let tags: Vec<String> = devs.iter().map(|d| wipeable_tag(d)).collect();
    let names: Vec<String> = devs.iter().map(|d| d.name().to_string()).collect();
    let ran = drive(case, &names, method, verify, &|| {}, |_| {}, &tags);
    assert_eq!(ran.exit, Exit::Ok, "{case}: {}", ran.err);
    assert_eq!(ran.history.len(), devs.len(), "{case}: one history line per job");
    for h in &ran.history {
        assert_eq!(h["outcome"], "completed", "{case}: {h}");
    }
    ran
}

#[allow(clippy::cast_precision_loss)]
fn mbps(bytes: u64, wall: Duration) -> f64 {
    bytes as f64 / 1e6 / wall.as_secs_f64()
}

// ---------------------------------------------------------------------------------------------------------------
// Cases.

/// Case 1 and the throughput report: four 64 MiB loops in parallel, each method, read back by the test.
#[test]
fn four_loops_wipe_in_parallel_with_zero_random_and_multipass_and_full_verify() {
    let Some(_s) = suite() else { return };
    let loops: Vec<LoopDev> = (0..4).map(|i| LoopDev::attach(64 + i)).collect();
    let refs: Vec<&LoopDev> = loops.iter().collect();

    for (method, label) in [
        (Method::Zero, "zero"),
        (Method::Random, "random"),
        (Method::Multipass, "multipass"),
    ] {
        for l in &loops {
            l.fill(0xAA);
        }
        let ran = wipe_all(label, &refs, method, Verify::Full);
        for h in &ran.history {
            assert_eq!(h["verify_result"]["result"], "passed", "{label}: {h}");
            assert!(h["bytes_written"].as_u64().unwrap() >= 64 * MIB, "{label}: {h}");
        }
        // Per job: bytes written over the wall time of the whole run, which includes the verify pass and the
        // parallel neighbours. The dd figure below is write plus read-back of the same size, one loop.
        let per_job: Vec<String> = ran
            .history
            .iter()
            .map(|h| format!("{:.0}", mbps(h["bytes_written"].as_u64().unwrap(), ran.wall)))
            .collect();
        eprintln!(
            "throughput {label}: {} MB/s per job (wall {:.2}s, 4 jobs)",
            per_job.join("/"),
            ran.wall.as_secs_f64()
        );

        for l in &loops {
            if method == Method::Random {
                let mut hist = [0u64; 256];
                let mut zero_block = false;
                l.read_chunks(0, l.size(), |c| {
                    for b in c {
                        hist[usize::from(*b)] += 1;
                    }
                    zero_block |= c.chunks(4096).any(|b| b.iter().all(|x| *x == 0));
                });
                assert!(!zero_block, "random left a zero 4 KiB block on {}", l.path);
                assert!(hist.iter().all(|n| *n > 0), "random on {} misses byte values", l.path);
            } else {
                l.assert_zero(label);
            }
        }
    }

    // The comparison: dd bs=4M oflag=direct onto a loop (write), then a buffered read back (this machine's dd rejects
    // iflag=direct on a loop), 64 MiB.
    let t = Instant::now();
    let w = Command::new("dd")
        .args([
            "if=/dev/zero",
            &format!("of={}", loops[0].path),
            "bs=4M",
            "count=16",
            "oflag=direct",
            "status=none",
        ])
        .status()
        .unwrap();
    let r = Command::new("dd")
        .args([&format!("if={}", loops[0].path), "of=/dev/null", "bs=4M", "status=none"])
        .status()
        .unwrap();
    assert!(w.success() && r.success(), "dd failed");
    eprintln!(
        "throughput dd bs=4M oflag=direct write + read back: {:.0} MB/s",
        mbps(64 * MIB, t.elapsed())
    );
}

/// Case 2: `quick` clears the first and last 64 MiB and leaves the middle, on a device big enough to have one.
#[test]
fn quick_clears_a_gpt_and_a_fat_signature_and_leaves_the_middle() {
    let Some(_s) = suite() else { return };
    let dev = LoopDev::attach(192);
    dev.fill(0x00);
    dev.write_at(510, &[0x55, 0xAA]);
    dev.write_at(512, b"EFI PART");
    dev.write_at(82, b"FAT32   ");
    let end = dev.size();
    dev.write_at(end - 512, b"EFI PART");
    dev.write_at(96 * MIB, &[0xC3; 4096]);

    wipe_all("quick", &[&dev], Method::Quick, Verify::Sampled);

    assert!(
        dev.read_vec(0, 1024 * 1024).iter().all(|b| *b == 0),
        "the first MiB still has a signature"
    );
    assert!(
        dev.read_vec(end - MIB, 1024 * 1024).iter().all(|b| *b == 0),
        "the last MiB still has a signature"
    );
    assert_eq!(dev.read_vec(96 * MIB, 4096), vec![0xC3; 4096], "the middle was touched");
}

/// Case 3: discard, then the quick pass, then a sampled verify. The loop must advertise discard here (ext4 backing).
#[test]
fn discard_and_a_sampled_verify_on_a_loop_that_advertises_discard() {
    let Some(_s) = suite() else { return };
    let dev = LoopDev::attach(64);
    let max = std::fs::read_to_string(format!("/sys/block/{}/queue/discard_max_bytes", dev.name())).unwrap_or_default();
    assert!(
        max.trim().parse::<u64>().is_ok_and(|n| n > 0),
        "{} does not advertise discard (discard_max_bytes {:?}); the backing filesystem must support hole punching",
        dev.name(),
        max.trim()
    );
    dev.fill(0xAA);
    let ran = wipe_all("discard", &[&dev], Method::Discard, Verify::Sampled);
    let h = &ran.history[0];
    assert_eq!(h["method"], "discard");
    assert_eq!(h["verify_result"]["result"], "passed", "{h}");
    eprintln!("discard on a loop: discard_secure {}", h["discard_secure"]);
    assert!(
        h["discard_secure"].is_boolean(),
        "the discard method records whether it was secure: {h}"
    );
    dev.assert_zero("discard");
}

/// Case 4: the device the user confirmed is replaced before the helper's `Plan`. A wrapper loop's fingerprint is its
/// size, sector sizes, sysfs path and `diskseq` (no serial, no backing file). The replacement has the same size, and,
/// the lowest free loop being reused, the same `/dev/loopN` and sysfs path: only `diskseq` tells it from the victim.
#[test]
fn a_replaced_device_is_refused_by_the_helper_and_left_untouched() {
    let Some(_s) = suite() else { return };
    let victim = RefCell::new(LoopDev::attach(64));
    let name = victim.borrow().name().to_string();
    let tag = wipeable_tag(&victim.borrow());
    let spawned = RefCell::new(false);
    // The hook is the spawn closure in wipe::Env: it runs after the confirmation and before the helper's Plan.
    let swap = || {
        let mut v = victim.borrow_mut();
        v.detach();
        assert!(wait_unlisted(Some(&v.path)), "{} did not detach", v.path);
        let fresh = LoopDev::attach(64);
        assert_eq!(
            fresh.path, v.path,
            "the replacement got another loop device; the stale case cannot be built"
        );
        fresh.fill(0xAA);
        *v = fresh;
        *spawned.borrow_mut() = true;
    };
    let ran = drive("stale", &[name], Method::Zero, Verify::Full, &swap, |_| {}, &[tag]);
    assert!(*spawned.borrow(), "the helper was never started");
    assert_eq!(ran.exit, Exit::Refused, "{}", ran.err);
    assert_eq!(ran.history.len(), 1, "a refusal by the helper is one history line");
    assert_eq!(ran.history[0]["outcome"], "refused_by_helper");
    let reason = ran.history[0]["reason"].as_str().unwrap();
    assert!(reason.contains("diskseq"), "the refusal names the field: {reason}");
    assert_eq!(ran.history[0]["bytes_written"], 0);
    let v = victim.borrow();
    assert_eq!(v.read_vec(0, 4096), vec![0xAA; 4096], "the replacement was wiped");
}

/// Case 5: a loop pulled mid-wipe. The victim is large enough to still be running when the detach lands, and the test
/// records that it was. `losetup -d` on an open device only sets autoclear, so the victim may complete; the engine's
/// `Removed` path is covered by the helper's `MemDevice` tests (crates/helper/tests/engine.rs).
#[test]
fn a_detach_mid_wipe_ends_that_job_as_removed_or_completed_and_the_others_complete() {
    let Some(_s) = suite() else { return };
    let victim = LoopDev::attach(512);
    let others = [LoopDev::attach(64), LoopDev::attach(65)];
    let all = [&victim, &others[0], &others[1]];
    let tags: Vec<String> = all.iter().map(|d| wipeable_tag(d)).collect();
    let names: Vec<String> = all.iter().map(|d| d.name().to_string()).collect();
    let vtag = tags[0].clone();
    let (seen, progress) = mpsc::channel::<()>();
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fin = finished.clone();
    let vpath = victim.path.clone();
    let puller = std::thread::spawn(move || {
        let got = progress.recv_timeout(Duration::from_secs(60)).is_ok();
        let running = !fin.load(std::sync::atomic::Ordering::SeqCst);
        if got {
            let _ = try_wrapper(&["detach", &vpath]);
        }
        (got, running)
    });
    let mut sent = false;
    let ran = drive(
        "detach",
        &names,
        Method::Multipass,
        Verify::Sampled,
        &|| {},
        |ev| {
            if ev["display_tag"] != vtag.as_str() {
                return;
            }
            match ev["event"].as_str() {
                Some("progress") if !sent => {
                    sent = true;
                    let _ = seen.send(());
                }
                Some("finished") => finished.store(true, std::sync::atomic::Ordering::SeqCst),
                _ => {}
            }
        },
        &tags,
    );
    let (got_progress, running_at_detach) = puller.join().unwrap();
    assert!(got_progress, "the victim never reported progress: {}", ran.err);
    assert!(
        running_at_detach,
        "the victim had finished before the detach; the window was too small"
    );
    assert_eq!(ran.history.len(), 3, "one history line per job: {}", ran.err);
    let outcome_of = |tag: &str| ran.history.iter().find(|h| h["display_tag"] == tag).unwrap()["outcome"].clone();
    let v = outcome_of(&vtag);
    eprintln!("detach mid-wipe: the victim ended as {v}");
    assert!(v == "removed" || v == "completed", "victim: {v}");
    for t in &tags[1..] {
        assert_eq!(outcome_of(t), "completed", "a detach stopped another job: {}", ran.err);
    }
}

/// Case 6: a loop that is not the wrapper's (a snap's) is refused even in the test build, before any helper starts.
#[test]
fn a_snap_loop_is_refused_in_the_test_build() {
    let Some(_s) = suite() else { return };
    let live = (0..64)
        .map(|n| format!("loop{n}"))
        .find(|n| {
            std::fs::read_to_string(format!("/sys/block/{n}/loop/backing_file")).is_ok_and(|f| {
                let f = f.trim();
                !f.is_empty() && !f.starts_with(TEST_LOOP_DIR)
            })
        })
        .expect("no non-wrapper loop device is attached on this machine (a snap loop); the case needs a live one");
    let spawned = RefCell::new(false);
    let ran = drive(
        "snap",
        std::slice::from_ref(&live),
        Method::Zero,
        Verify::Full,
        &|| *spawned.borrow_mut() = true,
        |_| {},
        &[],
    );
    assert_eq!(ran.exit, Exit::Refused, "{live}: {}", ran.err);
    assert!(!*spawned.borrow(), "the helper was started for {live}");
    assert_eq!(ran.history.len(), 1, "a refusal before the helper is one history line");
    assert_eq!(ran.history[0]["outcome"], "refused_before_helper");
}

/// Last by name: with the suite lock held and every case's guards dropped, the wrapper lists nothing.
#[test]
fn zz_no_loop_is_left_attached() {
    let Some(_s) = suite() else { return };
    assert!(wait_unlisted(None), "loops left attached:\n{}", wrapper(&["list"]));
}
