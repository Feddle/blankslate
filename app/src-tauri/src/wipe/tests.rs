//! The wipe commands over a fixture platform and a scripted helper. No `/dev`, no pkexec, no root.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use blankslate_core::history::Outcome;
use blankslate_core::model::Device;
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::protocol::{
    CancelTarget, ClientMsg, HelperMsg, JobOutcome, Method, Phase, Refusal, Report, Verify, VerifyOutcome,
};
use blankslate_core::run::{Clock, HelperLink, HistoryCfg, Recv, RunEvent, Sink};
use blankslate_core::{Error, SystemSnapshot, Verdict, classify, discover};

use super::*;

// --- the fixture platform -------------------------------------------------------------------------------------

struct FixturePlatform {
    snap: Mutex<SystemSnapshot>,
    fail: Mutex<bool>,
}

impl FixturePlatform {
    fn new(snap: SystemSnapshot) -> Arc<Self> {
        Arc::new(Self {
            snap: Mutex::new(snap),
            fail: Mutex::new(false),
        })
    }
    fn edit(&self, f: impl FnOnce(&mut SystemSnapshot)) {
        f(&mut self.snap.lock().unwrap());
    }
    fn current(&self) -> SystemSnapshot {
        self.snap.lock().unwrap().clone()
    }
}

impl Platform for FixturePlatform {
    fn snapshot(&self) -> blankslate_core::Result<SystemSnapshot> {
        if *self.fail.lock().unwrap() {
            return Err(Error::Io("no sysfs".into()));
        }
        Ok(self.current())
    }
    fn watch(&self, _tx: std::sync::mpsc::Sender<PlatformEvent>) -> blankslate_core::Result<WatchHandle> {
        Err(Error::Monitor("none".into()))
    }
    fn unmount(&self, _device: &Device) -> blankslate_core::Result<Vec<String>> {
        Err(Error::Unmount("none".into()))
    }
}

fn fixture(name: &str) -> SystemSnapshot {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(dir.join("../../fixtures/snapshots").join(format!("{name}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The keys (sysfs paths) of the wipeable devices of a snapshot.
fn wipeable_keys(snap: &SystemSnapshot) -> Vec<String> {
    discover(snap)
        .iter()
        .filter(|d| matches!(classify(snap, d), Verdict::Wipeable { .. }))
        .map(|d| d.fingerprint.sysfs_path.clone())
        .collect()
}

// --- the scripted helper --------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Mode {
    /// Every job completes.
    Done,
    /// Jobs report progress and end only when cancelled.
    Hang,
    /// The helper exits right after `Start`.
    Die,
    /// `pkexec` was refused: the first read fails.
    Unauthorised,
    /// The helper never answers the `Plan`.
    Mute,
    /// Jobs report progress and ignore every cancel.
    Stubborn,
}

struct Link {
    mode: Mode,
    log: Arc<Mutex<Vec<String>>>,
    queue: VecDeque<Recv>,
    jobs: Vec<u32>,
    started: bool,
    finished: Vec<u32>,
    dead: bool,
}

fn report(bytes: u64) -> Report {
    Report {
        bytes_done: bytes,
        phase: None,
        bytes_written: bytes,
        bad_ranges: vec![],
        discard_secure: None,
        verify: VerifyOutcome::Passed,
        peak_bytes: 0,
    }
}

impl Link {
    fn finish(&mut self, id: u32, out: JobOutcome) {
        self.finished.push(id);
        self.queue.push_back(Recv::Msg(HelperMsg::finished(id, out)));
    }
}

impl HelperLink for Link {
    fn send(&mut self, msg: &ClientMsg) -> Result<(), Error> {
        let name = match msg {
            ClientMsg::Hello { .. } => "hello".to_string(),
            ClientMsg::Plan { jobs, .. } => format!("plan({})", jobs.len()),
            ClientMsg::Start { .. } => "start".to_string(),
            ClientMsg::Cancel { target, .. } => match target {
                CancelTarget::All => "cancel(all)".to_string(),
                CancelTarget::Job(id) => format!("cancel({id})"),
            },
            ClientMsg::Bye { .. } => "bye".to_string(),
        };
        self.log.lock().unwrap().push(name);
        if self.dead {
            return Err(Error::Io("gone".into()));
        }
        match msg {
            ClientMsg::Hello { .. } => {
                if matches!(self.mode, Mode::Unauthorised) {
                    self.queue.push_back(Recv::Failed(Error::NotAuthorised));
                } else {
                    self.queue.push_back(Recv::Msg(HelperMsg::ready("test")));
                }
            }
            ClientMsg::Plan { jobs, .. } => {
                self.jobs = jobs.iter().map(|j| j.job_id).collect();
                self.finished.clear();
                self.started = false;
                if !matches!(self.mode, Mode::Mute) {
                    for id in self.jobs.clone() {
                        self.queue.push_back(Recv::Msg(HelperMsg::accepted(id)));
                    }
                }
            }
            ClientMsg::Start { .. } => {
                self.started = true;
                for id in self.jobs.clone() {
                    if matches!(self.mode, Mode::Die) {
                        self.queue.clear();
                        self.queue.push_back(Recv::Closed);
                        self.dead = true;
                        return Ok(());
                    }
                    self.queue.push_back(Recv::Msg(HelperMsg::Progress {
                        v: blankslate_core::protocol::Version,
                        job_id: id,
                        phase: Phase::Pass { n: 1, of: 1 },
                        bytes_done: 500,
                        total: 1000,
                        speed_bps: 1_000_000,
                        eta_s: Some(1),
                    }));
                    if matches!(self.mode, Mode::Done) {
                        self.finish(id, JobOutcome::Done { report: report(1000) });
                    }
                }
            }
            ClientMsg::Cancel { .. } if matches!(self.mode, Mode::Stubborn) => {}
            ClientMsg::Cancel { target, .. } => {
                for id in self.jobs.clone() {
                    let hit = matches!(target, CancelTarget::All) || *target == CancelTarget::Job(id);
                    if hit && !self.finished.contains(&id) {
                        let bytes = if self.started { 5 } else { 0 };
                        self.finish(id, JobOutcome::Cancelled { report: report(bytes) });
                    }
                }
            }
            ClientMsg::Bye { .. } => {}
        }
        Ok(())
    }

    fn recv(&mut self, _wait: Duration) -> Recv {
        match self.queue.pop_front() {
            Some(r) => r,
            None if self.dead => Recv::Closed,
            None => {
                std::thread::sleep(Duration::from_millis(1));
                Recv::Timeout
            }
        }
    }
}

/// What each `spawn` call returns, in order; the last entry repeats.
struct Spawner {
    modes: Mutex<VecDeque<Mode>>,
    calls: AtomicUsize,
    log: Arc<Mutex<Vec<String>>>,
}

impl Spawner {
    fn new(modes: &[Mode]) -> Arc<Self> {
        Arc::new(Self {
            modes: Mutex::new(modes.iter().copied().collect()),
            calls: AtomicUsize::new(0),
            log: Arc::default(),
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

// --- the bench ------------------------------------------------------------------------------------------------

struct TestClock {
    mono: AtomicU64,
}

impl Clock for TestClock {
    fn sleep(&self, _d: Duration) {}
    fn mono_ms(&self) -> u64 {
        self.mono.load(Ordering::SeqCst)
    }
    fn unix_secs(&self) -> i64 {
        1_800_000_000
    }
}

type Events = Arc<Mutex<Vec<BatchEvent>>>;

struct Bench {
    wipe: Arc<Wipe>,
    ports: Ports,
    platform: Arc<FixturePlatform>,
    spawner: Arc<Spawner>,
    events: Events,
    dir: PathBuf,
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

impl Bench {
    fn new(fixture_name: &str, modes: &[Mode]) -> Self {
        Self::with_snapshot(fixture(fixture_name), modes, |_| {})
    }

    fn with_snapshot(
        snap: SystemSnapshot,
        modes: &[Mode],
        on_event: impl Fn(&BatchEvent) + Send + Sync + 'static,
    ) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bs-app-wipe-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let platform = FixturePlatform::new(snap);
        let spawner = Spawner::new(modes);
        let events: Events = Arc::default();
        let ev = Arc::clone(&events);
        let sp = Arc::clone(&spawner);
        let ports = Ports {
            platform: platform.clone(),
            spawn: Arc::new(move || {
                sp.calls.fetch_add(1, Ordering::SeqCst);
                let mode = {
                    let mut m = sp.modes.lock().unwrap();
                    if m.len() > 1 {
                        m.pop_front().unwrap()
                    } else {
                        *m.front().unwrap()
                    }
                };
                Ok(Box::new(Link {
                    mode,
                    log: Arc::clone(&sp.log),
                    queue: VecDeque::new(),
                    jobs: vec![],
                    started: false,
                    finished: vec![],
                    dead: false,
                }) as Box<dyn HelperLink>)
            }),
            history: HistoryCfg {
                path: Some(dir.join("blankslate/history.jsonl")),
                hostname: "testhost".into(),
                app_version: "0.0.0-test".into(),
            },
            clock: Arc::new(TestClock {
                mono: AtomicU64::new(0),
            }),
            grace_secs: 0,
            emit: Arc::new(move |e| {
                on_event(&e);
                ev.lock().unwrap().push(e);
            }),
        };
        Self {
            wipe: Arc::new(Wipe::new()),
            ports,
            platform,
            spawner,
            events,
            dir,
        }
    }

    fn keys(&self) -> Vec<String> {
        wipeable_keys(&self.platform.current())
    }

    fn plan(&self, n: usize) -> BatchPlan {
        let keys: Vec<String> = self.keys().into_iter().take(n).collect();
        assert_eq!(keys.len(), n, "the fixture has {n} wipeable devices");
        plan_batch(&self.wipe, &self.ports, &keys, Method::Zero, None).expect("plans")
    }

    fn start(&self, plan: &BatchPlan, answer: &str) -> Result<u32, StartError> {
        start_batch(&self.wipe, &self.ports, plan.plan_id, answer, &[], false)
    }

    fn events(&self) -> Vec<BatchEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Waits for the next `ended` beyond the first `already` ones.
    fn wait_ended(&self, already: usize) -> Option<Broke> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let ended: Vec<Option<Broke>> = self
                .events()
                .iter()
                .filter_map(|e| {
                    if let BatchEvent::Ended { broke, .. } = e {
                        Some(*broke)
                    } else {
                        None
                    }
                })
                .collect();
            if ended.len() > already {
                return ended[already];
            }
            assert!(Instant::now() < until, "no ended event; events: {:?}", self.events());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_for(&self, what: &str, pred: impl Fn(&BatchEvent) -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !self.events().iter().any(&pred) {
            assert!(Instant::now() < until, "never saw {what}; events: {:?}", self.events());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_log(&self, what: &str, pred: impl Fn(&str) -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !self.spawner.log().iter().any(|m| pred(m)) {
            assert!(Instant::now() < until, "never saw {what} in {:?}", self.spawner.log());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn history(&self) -> Vec<serde_json::Value> {
        let text = std::fs::read_to_string(self.dir.join("blankslate/history.jsonl")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        // Stop the worker (it closes the session) before the files go.
        shutdown(&self.wipe, Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const TWO: &str = "serialless-sticks-one-path";

fn finished_outcomes(b: &Bench) -> Vec<(u32, Outcome)> {
    b.events()
        .iter()
        .filter_map(|e| {
            if let BatchEvent::Finished { job_id, outcome, .. } = e {
                Some((*job_id, *outcome))
            } else {
                None
            }
        })
        .collect()
}

// --- plan_batch -----------------------------------------------------------------------------------------------

#[test]
fn plan_batch_returns_the_cores_display_data_and_texts() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    assert_eq!(plan.devices.len(), 2);
    assert_eq!(plan.devices[0].job_id, 1);
    assert!(plan.devices.iter().all(|d| !d.large));
    assert_eq!(plan.method, Method::Zero);
    assert_eq!(plan.verify, Verify::Full, "zero verifies fully unless told otherwise");
    assert_eq!(plan.flash_note, texts::FLASH_NOTE);
    assert_eq!(plan.methods.len(), 5);
    assert_eq!(plan.methods[0].text, texts::method_line(Method::Zero));
}

#[test]
fn plan_batch_refuses_what_the_core_refuses() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = |ids: &[&str], m| {
        plan_batch(
            &b.wipe,
            &b.ports,
            &ids.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
            m,
            None,
        )
    };
    assert!(matches!(
        plan(&[], Method::Zero),
        Err(PlanError::NothingSelected { .. })
    ));
    assert!(matches!(
        plan(&["/sys/devices/nowhere"], Method::Zero),
        Err(PlanError::NotConnected { .. })
    ));
    let key = b.keys()[0].clone();
    assert!(matches!(
        plan(&[&key, &key], Method::Zero),
        Err(PlanError::Other { .. })
    ));
    // The fixture sticks do not advertise discard.
    assert!(matches!(
        plan(&[&key], Method::Discard),
        Err(PlanError::DiscardUnsupported { .. })
    ));
    // The system disk is protected, with the core's words.
    let snap = b.platform.current();
    let protected = discover(&snap)
        .into_iter()
        .find(|d| matches!(classify(&snap, d), Verdict::Protected { .. }))
        .expect("a protected disk");
    let err = plan(&[&protected.fingerprint.sysfs_path], Method::Zero).unwrap_err();
    assert!(matches!(err, PlanError::NotWipeable { .. }), "{err:?}");
    assert_ne!(err.to_string(), "");
}

#[test]
fn a_large_device_is_planned_as_large() {
    let mut snap = fixture(TWO);
    let key = wipeable_keys(&snap)[0].clone();
    for blk in &mut snap.block_devices {
        if blk.sysfs_path == key {
            blk.size_sectors = 1_000_000_000_000 / 512;
        }
    }
    let b = Bench::with_snapshot(snap, &[Mode::Done], |_| {});
    let plan = plan_batch(&b.wipe, &b.ports, &[key], Method::Zero, None).expect("plans");
    assert!(plan.devices[0].large);
}

// --- start_batch refusals -------------------------------------------------------------------------------------

#[test]
fn a_wrong_answer_is_refused_keeps_the_plan_and_the_right_answer_then_starts() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    for wrong in ["", "1", "3", "yes", "4F2A"] {
        assert!(
            matches!(b.start(&plan, wrong), Err(StartError::WrongAnswer { .. })),
            "{wrong:?}"
        );
    }
    assert_eq!(b.spawner.calls(), 0, "nothing was opened for a wrong answer");
    assert!(!b.wipe.is_running());
    let id = b.start(&plan, "2").expect("the right answer starts it");
    assert_eq!(b.wait_ended(0), None);
    assert_eq!(id, 1);
}

#[test]
fn one_device_is_confirmed_by_the_count_or_the_last_four_characters() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(1);
    let suffix = blankslate_core::confirm::suffix(&plan.devices[0].device.display_tag);
    assert!(matches!(b.start(&plan, "2"), Err(StartError::WrongAnswer { .. })));
    b.start(&plan, &suffix).expect("the suffix confirms one device");
    b.wait_ended(0);
}

fn large_snapshot() -> (SystemSnapshot, Vec<String>) {
    let mut snap = fixture(TWO);
    let keys = wipeable_keys(&snap);
    for blk in &mut snap.block_devices {
        if blk.sysfs_path == keys[0] {
            blk.size_sectors = 1_000_000_000_000 / 512;
        }
    }
    (snap, keys)
}

#[test]
fn a_missing_wrong_or_needless_large_ack_is_refused_by_job() {
    let (snap, keys) = large_snapshot();
    let b = Bench::with_snapshot(snap, &[Mode::Done], |_| {});
    let plan = plan_batch(&b.wipe, &b.ports, &keys, Method::Zero, None).expect("plans");
    assert!(plan.devices[0].large && !plan.devices[1].large);
    let go = |acks: &[LargeAck]| start_batch(&b.wipe, &b.ports, plan.plan_id, "2", acks, false);
    let ack = |job_id, answer: &str| LargeAck {
        job_id,
        answer: answer.into(),
    };
    assert!(matches!(go(&[]), Err(StartError::MissingLargeAck { job_id: 1, .. })));
    assert!(matches!(
        go(&[ack(1, "yes")]),
        Err(StartError::WrongLargeAck { job_id: 1, .. })
    ));
    assert!(matches!(
        go(&[ack(1, "large"), ack(2, "large")]),
        Err(StartError::AckNotNeeded { job_id: 2, .. })
    ));
    assert!(matches!(
        go(&[ack(1, "large"), ack(9, "large")]),
        Err(StartError::AckNotNeeded { job_id: 9, .. })
    ));
    assert_eq!(b.spawner.calls(), 0);
    go(&[ack(1, " Large ")]).expect("the core accepts the word in any case");
    b.wait_ended(0);
}

#[test]
fn a_stale_plan_id_is_refused() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let first = b.plan(2);
    let second = b.plan(1);
    assert_ne!(first.plan_id, second.plan_id);
    assert!(matches!(b.start(&first, "2"), Err(StartError::PlanNotCurrent { .. })));
    assert!(matches!(
        start_batch(&b.wipe, &b.ports, 999, "1", &[], false),
        Err(StartError::PlanNotCurrent { .. })
    ));
}

#[test]
fn a_plan_is_single_use_a_second_start_needs_a_new_confirmation() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_ended(0);
    let err = b.start(&plan, "2").unwrap_err();
    assert!(matches!(err, StartError::PlanNotCurrent { .. }), "{err:?}");
    assert_eq!(finished_outcomes(&b).len(), 2, "the sticks were not erased again");
    // A new plan and a new confirmation do start another batch.
    let again = b.plan(2);
    b.start(&again, "2").unwrap();
    b.wait_ended(1);
    assert_eq!(finished_outcomes(&b).len(), 4);
}

#[test]
fn a_changed_device_set_refuses_and_drops_the_plan() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    // One stick is unplugged between the sheet and the click.
    let gone = b.keys()[1].clone();
    b.platform.edit(|s| s.block_devices.retain(|d| d.sysfs_path != gone));
    let err = b.start(&plan, "2").unwrap_err();
    assert!(matches!(err, StartError::DevicesChanged { .. }), "{err:?}");
    assert_eq!(err.to_string(), "The devices changed; confirm again.");
    assert!(!b.wipe.is_running(), "the flag was released");
    assert_eq!(b.spawner.calls(), 0);
    // The plan is gone: the same id is stale now.
    assert!(matches!(b.start(&plan, "2"), Err(StartError::PlanNotCurrent { .. })));
}

#[test]
fn a_device_that_differs_in_any_fingerprint_field_refuses() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    let key = b.keys()[0].clone();
    // Same place, other disk instance (a re-plug gives a new diskseq).
    b.platform.edit(|s| {
        for d in &mut s.block_devices {
            if d.sysfs_path == key {
                d.diskseq += 7;
            }
        }
    });
    assert!(matches!(b.start(&plan, "2"), Err(StartError::DevicesChanged { .. })));
}

#[test]
fn a_device_that_became_protected_after_planning_refuses() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(1);
    let snap = b.platform.current();
    let key = plan.devices[0].device.fingerprint.sysfs_path.clone();
    let major_minor = snap
        .block_devices
        .iter()
        .find(|d| d.sysfs_path == key)
        .unwrap()
        .major_minor
        .clone();
    // The device now holds the running executable: the same fingerprint, a different verdict.
    b.platform.edit(|s| s.running_from.push(major_minor));
    assert!(matches!(
        classify(&b.platform.current(), &plan.devices[0].device),
        Verdict::Protected { .. }
    ));
    assert!(matches!(b.start(&plan, "1"), Err(StartError::DevicesChanged { .. })));
    assert_eq!(b.spawner.calls(), 0);
}

#[test]
fn a_system_that_cannot_be_read_refuses_and_releases_the_flag() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    *b.platform.fail.lock().unwrap() = true;
    assert!(matches!(b.start(&plan, "2"), Err(StartError::Other { .. })));
    assert!(!b.wipe.is_running());
}

#[test]
fn a_second_batch_while_one_runs_is_refused_until_it_ends() {
    let b = Bench::new(TWO, &[Mode::Hang]);
    let plan = b.plan(2);
    let batch = b.start(&plan, "2").unwrap();
    assert!(b.wipe.is_running());
    let other = b.plan(2);
    let err = b.start(&other, "2").unwrap_err();
    assert!(matches!(err, StartError::WipeRunning { .. }), "{err:?}");
    assert_eq!(err.to_string(), "A wipe is running.");
    // The refused plan is still current: once the first batch ends it starts.
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    cancel_all(&b.wipe, batch);
    assert_eq!(b.wait_ended(0), None);
    assert!(!b.wipe.is_running());
    b.start(&other, "2").expect("the flag is clear after ended");
    b.wait_for("started again", |e| matches!(e, BatchEvent::Started));
    cancel_all(&b.wipe, 2);
    b.wait_ended(1);
}

// --- simulate -------------------------------------------------------------------------------------------------

#[test]
fn simulate_ends_with_an_event_and_opens_nothing_and_writes_no_history() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    let id = start_batch(&b.wipe, &b.ports, plan.plan_id, "2", &[], true).unwrap();
    assert_eq!(b.events(), [BatchEvent::Simulated { batch_id: id }]);
    assert_eq!(b.spawner.calls(), 0, "no helper was opened");
    assert!(b.history().is_empty(), "no history line");
    assert!(!b.wipe.is_running());
    // It checked the answer like a real start.
    let again = b.plan(2);
    assert!(matches!(
        start_batch(&b.wipe, &b.ports, again.plan_id, "9", &[], true),
        Err(StartError::WrongAnswer { .. })
    ));
}

// --- the session ----------------------------------------------------------------------------------------------

#[test]
fn one_session_serves_two_batches() {
    let b = Bench::new(TWO, &[Mode::Done]);
    for n in 0..2 {
        let plan = b.plan(2);
        b.start(&plan, "2").unwrap();
        assert_eq!(b.wait_ended(n), None);
    }
    assert_eq!(b.spawner.calls(), 1, "the helper was authorised once");
    assert_eq!(
        b.spawner.log(),
        ["hello", "plan(2)", "start", "plan(2)", "start"],
        "no Bye between batches"
    );
    assert_eq!(b.history().len(), 4);
    assert!(shutdown(&b.wipe, Duration::from_secs(5)));
    assert_eq!(b.spawner.log().last().map(String::as_str), Some("bye"));
}

#[test]
fn not_authorised_is_reported_records_the_jobs_and_keeps_no_session() {
    let b = Bench::new(TWO, &[Mode::Unauthorised, Mode::Done]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert_eq!(b.wait_ended(0), Some(Broke::NotAuthorised));
    assert_eq!(b.history().len(), 2, "every attempted wipe is recorded (PRD §5.4)");
    assert!(b.history().iter().all(|l| l["outcome"] == "failed"));
    assert!(!b.wipe.is_running());
    // The next batch asks again.
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert_eq!(b.wait_ended(1), None);
    assert_eq!(b.spawner.calls(), 2);
}

#[test]
fn a_helper_that_dies_fails_the_jobs_and_the_next_batch_reopens() {
    let b = Bench::new(TWO, &[Mode::Die, Mode::Done]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert_eq!(b.wait_ended(0), Some(Broke::HelperFailed));
    assert_eq!(finished_outcomes(&b), [(1, Outcome::Failed), (2, Outcome::Failed)]);
    assert_eq!(b.history().len(), 2);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert_eq!(b.wait_ended(1), None);
    assert_eq!(b.spawner.calls(), 2, "a new helper was started");
    assert_eq!(finished_outcomes(&b).len(), 4);
}

#[test]
fn a_cancel_before_the_plan_is_answered_is_not_a_broken_helper_and_the_next_batch_opens() {
    let b = Bench::new(TWO, &[Mode::Mute, Mode::Done]);
    let plan = b.plan(2);
    let batch = b.start(&plan, "2").unwrap();
    b.wait_log("the plan sent", |m| m.starts_with("plan"));
    cancel_all(&b.wipe, batch);
    assert_eq!(b.wait_ended(0), None, "the user's cancel is not a helper failure");
    assert_eq!(
        finished_outcomes(&b),
        [(1, Outcome::Cancelled), (2, Outcome::Cancelled)]
    );
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert_eq!(b.wait_ended(1), None);
    assert_eq!(b.spawner.calls(), 2, "a session that ended on a cancel is not reused");
}

#[test]
fn a_panic_in_the_worker_still_ends_the_batch_and_clears_the_flag() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let mut ports = b.ports.clone();
    ports.spawn = Arc::new(|| panic!("boom"));
    let plan = b.plan(2);
    start_batch(&b.wipe, &ports, plan.plan_id, "2", &[], false).unwrap();
    assert_eq!(b.wait_ended(0), Some(Broke::HelperFailed));
    assert!(!b.wipe.is_running());
}

#[test]
fn a_panic_mid_batch_gives_every_unsettled_job_a_failed_outcome() {
    static BOOM: AtomicUsize = AtomicUsize::new(0);
    let b = Bench::with_snapshot(fixture(TWO), &[Mode::Hang], |e| {
        let first_start = matches!(e, BatchEvent::Started) && BOOM.fetch_add(1, Ordering::SeqCst) == 0;
        assert!(!first_start, "boom mid-batch");
    });
    let plan = b.plan(2);
    start_batch(&b.wipe, &b.ports, plan.plan_id, "2", &[], false).unwrap();
    assert_eq!(b.wait_ended(0), Some(Broke::HelperFailed));
    assert!(!b.wipe.is_running());
    let events = b.events.lock().unwrap().clone();
    let mut failed: Vec<u32> = events
        .iter()
        .filter_map(|e| match e {
            BatchEvent::Finished {
                job_id,
                outcome: Outcome::Failed,
                ..
            } => Some(*job_id),
            _ => None,
        })
        .collect();
    failed.sort_unstable();
    assert_eq!(failed, vec![1, 2], "one failed Finished per job, none missing");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, BatchEvent::Notice { message } if message.contains("no history"))),
        "the notice says no history was written"
    );
}

#[test]
fn a_start_that_meets_shutdown_while_waiting_for_the_lock_does_not_run() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    let guard = b.wipe.shared.lock();
    let (wipe, ports, id) = (Arc::clone(&b.wipe), b.ports.clone(), plan.plan_id);
    let t = thread::spawn(move || start_batch(&wipe, &ports, id, "2", &[], false));
    thread::sleep(Duration::from_millis(150));
    // What `shutdown` does once nothing runs: set the flag while holding the lock.
    b.wipe.force_shut_down();
    drop(guard);
    assert!(matches!(t.join().unwrap(), Err(StartError::Other { .. })));
    assert!(!b.wipe.is_running());
    assert_eq!(b.spawner.calls.load(Ordering::SeqCst), 0, "no helper was started");
}

#[test]
fn ended_goes_out_after_the_flag_clears_so_the_window_can_start_again_at_once() {
    static AGAIN: OnceLock<Mutex<Option<Result<u32, StartError>>>> = OnceLock::new();
    static CTX: OnceLock<(Arc<Wipe>, Ports)> = OnceLock::new();
    let b = Bench::with_snapshot(fixture(TWO), &[Mode::Done], |e| {
        if matches!(e, BatchEvent::Ended { .. })
            && let Some((wipe, ports)) = CTX.get()
        {
            {
                let keys = wipeable_keys(&ports.platform.snapshot().unwrap());
                let plan = plan_batch(wipe, ports, &keys[..1], Method::Zero, None).unwrap();
                let r = start_batch(wipe, ports, plan.plan_id, "1", &[], true);
                *AGAIN.get_or_init(Mutex::default).lock().unwrap() = Some(r);
            }
        }
    });
    CTX.set((Arc::clone(&b.wipe), b.ports.clone())).ok();
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_ended(0);
    let r = AGAIN
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .take()
        .expect("the ended callback ran");
    assert!(r.is_ok(), "start_batch from inside `ended` was refused: {r:?}");
}

// --- cancel ---------------------------------------------------------------------------------------------------

#[test]
fn cancel_job_reaches_the_job_and_cancel_all_the_rest_and_a_stale_batch_id_is_ignored() {
    let b = Bench::new(TWO, &[Mode::Hang]);
    let plan = b.plan(2);
    let batch = b.start(&plan, "2").unwrap();
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    // Another batch's id: ignored.
    cancel_job(&b.wipe, batch + 1, 1);
    cancel_all(&b.wipe, batch + 1);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(finished_outcomes(&b).len(), 0);
    cancel_job(&b.wipe, batch, 1);
    b.wait_for("job 1 cancelled", |e| {
        matches!(e, BatchEvent::Finished { job_id: 1, .. })
    });
    assert_eq!(finished_outcomes(&b), [(1, Outcome::Cancelled)]);
    assert!(b.events().contains(&BatchEvent::JobCancelRequested { job_id: 1 }));
    assert!(b.wipe.is_running(), "job 2 still runs");
    cancel_all(&b.wipe, batch);
    assert_eq!(b.wait_ended(0), None);
    assert_eq!(
        finished_outcomes(&b),
        [(1, Outcome::Cancelled), (2, Outcome::Cancelled)]
    );
    assert!(b.events().contains(&BatchEvent::CancelRequested { first: true }));
    // Nothing running: both are no-ops.
    cancel_job(&b.wipe, batch, 1);
    cancel_all(&b.wipe, batch);
}

#[test]
fn shutdown_cancels_a_running_batch_records_every_job_and_closes_the_session() {
    let b = Bench::new(TWO, &[Mode::Hang]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    assert!(shutdown(&b.wipe, Duration::from_secs(10)), "the batch settled in time");
    assert!(b.wipe.is_shut_down());
    assert!(!b.wipe.is_running());
    let history = b.history();
    assert_eq!(history.len(), 2, "every job has its line (PRD §5.4)");
    assert!(history.iter().all(|l| l["outcome"] == "cancelled"));
    let log = b.spawner.log();
    assert_eq!(log.iter().filter(|m| *m == "cancel(all)").count(), 1);
    assert_eq!(
        log.last().map(String::as_str),
        Some("bye"),
        "the session was closed: {log:?}"
    );
    // Idempotent, and nothing starts afterwards.
    assert!(shutdown(&b.wipe, Duration::from_secs(1)));
    let again = b.plan(1);
    assert!(matches!(b.start(&again, "1"), Err(StartError::Other { .. })));
}

#[test]
fn shutdown_with_nothing_running_only_says_bye() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_ended(0);
    assert!(shutdown(&b.wipe, Duration::from_secs(5)));
    assert_eq!(b.spawner.log().last().map(String::as_str), Some("bye"));
    // With no session ever opened it is still fine.
    let idle = Bench::new(TWO, &[Mode::Done]);
    assert!(shutdown(&idle.wipe, Duration::from_secs(1)));
    assert_eq!(idle.spawner.calls(), 0);
}

#[test]
fn shutdown_gives_up_after_the_deadline_when_the_batch_will_not_settle() {
    let b = Bench::new(TWO, &[Mode::Stubborn]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    let started = Instant::now();
    assert!(
        !shutdown(&b.wipe, Duration::from_millis(200)),
        "the helper ignored the cancel"
    );
    assert!(started.elapsed() < Duration::from_secs(5), "the wait is bounded");
    assert!(!b.wipe.is_shut_down(), "the caller decides to exit anyway");
    b.wipe.force_shut_down();
    assert!(b.wipe.is_shut_down());
}

// --- progress coalescing --------------------------------------------------------------------------------------

#[test]
fn progress_is_held_to_ten_per_second_per_job_and_a_phase_change_goes_through() {
    let clock = Arc::new(TestClock {
        mono: AtomicU64::new(1000),
    });
    let out: Events = Arc::default();
    let o = Arc::clone(&out);
    let emit: Emit = Arc::new(move |e| o.lock().unwrap().push(e));
    let mut sink = ForwardSink::new(&emit, &*clock);
    let progress = |job_id, phase, done| RunEvent::Progress {
        job_id,
        phase,
        done,
        total: 1000,
        speed: 1,
        eta: None,
    };
    let pass = Phase::Pass { n: 1, of: 1 };
    let count = |out: &Events| out.lock().unwrap().len();
    sink.event(&progress(1, pass, 1));
    assert_eq!(count(&out), 1, "the first goes");
    for t in [1010, 1050, 1099] {
        clock.mono.store(t, Ordering::SeqCst);
        sink.event(&progress(1, pass, 2));
    }
    assert_eq!(count(&out), 1, "inside 100 ms nothing goes");
    sink.event(&progress(2, pass, 1));
    assert_eq!(count(&out), 2, "another job has its own clock");
    clock.mono.store(1100, Ordering::SeqCst);
    sink.event(&progress(1, pass, 3));
    assert_eq!(count(&out), 3, "100 ms later it goes");
    clock.mono.store(1101, Ordering::SeqCst);
    sink.event(&progress(1, Phase::Verify, 0));
    assert_eq!(count(&out), 4, "a new phase goes at once");
    sink.event(&RunEvent::Tick);
    assert_eq!(count(&out), 4, "ticks are not forwarded");
}

#[test]
fn finished_resets_a_job_and_carries_the_report_fields() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_ended(0);
    let fin = b
        .events()
        .into_iter()
        .find_map(|e| {
            if let BatchEvent::Finished { .. } = e {
                Some(e)
            } else {
                None
            }
        })
        .unwrap();
    let BatchEvent::Finished {
        outcome,
        verify,
        bytes_written,
        bad_ranges,
        ..
    } = fin
    else {
        unreachable!()
    };
    assert_eq!(outcome, Outcome::Completed);
    assert_eq!(verify, Some(VerifyOutcome::Passed));
    assert_eq!(bytes_written, 1000);
    assert_eq!(bad_ranges.len(), 0);
    // Order: started before progress before finished, ended last.
    let kinds: Vec<&str> = b
        .events()
        .iter()
        .map(|e| match e {
            BatchEvent::Started => "started",
            BatchEvent::Progress { .. } => "progress",
            BatchEvent::Finished { .. } => "finished",
            BatchEvent::Ended { .. } => "ended",
            _ => "other",
        })
        .collect();
    let at = |k: &str| kinds.iter().position(|x| *x == k).unwrap();
    assert!(at("started") < at("progress") && at("progress") < at("finished"));
    assert_eq!(kinds.last(), Some(&"ended"));
}

// --- read_history ---------------------------------------------------------------------------------------------

#[test]
fn read_history_is_newest_first_filtered_and_counts_unreadable_lines() {
    let b = Bench::new(TWO, &[Mode::Done]);
    for n in 0..2 {
        let plan = b.plan(2);
        b.start(&plan, "2").unwrap();
        b.wait_ended(n);
    }
    let path = b.ports.history.path.clone().unwrap();
    {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "this is not a record").unwrap();
    }
    let page = read_history(&b.ports.history, "").unwrap();
    assert_eq!(page.records.len(), 4);
    assert_eq!(page.skipped, 1);
    // Newest first: the second batch's last job leads.
    assert_eq!(page.records.iter().map(|r| r.job_id).collect::<Vec<_>>(), [2, 1, 2, 1]);
    let tag = &page.records[0].display_tag;
    let suffix = blankslate_core::confirm::suffix(tag);
    let filtered = read_history(&b.ports.history, &format!("  {suffix} ")).unwrap();
    assert_eq!(filtered.records.len(), 2);
    assert!(filtered.records.iter().all(|r| r.display_tag == *tag));
    assert_eq!(
        read_history(&b.ports.history, "nothing like this")
            .unwrap()
            .records
            .len(),
        0
    );
}

#[test]
fn read_history_with_no_file_is_empty_and_with_no_path_too() {
    let b = Bench::new(TWO, &[Mode::Done]);
    let page = read_history(&b.ports.history, "").unwrap();
    assert!(page.records.is_empty() && page.skipped == 0);
    let none = HistoryCfg {
        path: None,
        ..b.ports.history.clone()
    };
    assert_eq!(read_history(&none, "x").unwrap().records.len(), 0);
    // A path that cannot be read as a file is an error with a message.
    let dir_as_file = HistoryCfg {
        path: Some(b.dir.clone()),
        ..b.ports.history.clone()
    };
    std::fs::create_dir_all(&b.dir).unwrap();
    assert!(read_history(&dir_as_file, "").is_err());
}

// --- wire shape -----------------------------------------------------------------------------------------------

#[test]
fn errors_and_events_serialise_with_their_tags() {
    let e = serde_json::to_value(StartError::MissingLargeAck {
        job_id: 3,
        message: "m".into(),
    })
    .unwrap();
    assert_eq!(e["kind"], "missing_large_ack");
    assert_eq!(e["job_id"], 3);
    let ev = serde_json::to_value(BatchEvent::Ended {
        batch_id: 1,
        broke: Some(Broke::NotAuthorised),
    })
    .unwrap();
    assert_eq!(ev["event"], "ended");
    assert_eq!(ev["broke"], "not_authorised");
    let ev = serde_json::to_value(BatchEvent::CancelRequested { first: true }).unwrap();
    assert_eq!(ev["event"], "cancel_requested");
}

// --- U2: the close guard, outcome texts and the typed refusal (bs-ytyo, bs-a5er) ------------------------------

#[test]
fn a_close_is_held_only_while_a_batch_runs_and_until_the_user_confirms() {
    let b = Bench::new(TWO, &[Mode::Hang]);
    assert!(!b.wipe.should_hold_close(), "no batch: the window closes at once");
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    assert!(b.wipe.should_hold_close(), "a running batch holds the close");
    b.wipe.allow_close();
    assert!(!b.wipe.should_hold_close(), "confirmed: the close goes through");
    // The exit that follows cancels the batch and records it.
    assert!(shutdown(&b.wipe, Duration::from_secs(10)));
    assert_eq!(b.history().len(), 2);
}

#[test]
fn a_close_is_held_in_the_countdown_too() {
    // The flag is set when the batch is accepted, before the grace period starts.
    let b = Bench::new(TWO, &[Mode::Hang]);
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    assert!(b.wipe.should_hold_close());
    shutdown(&b.wipe, Duration::from_secs(10));
}

#[test]
fn every_outcome_comes_with_the_cores_text() {
    let texts = outcome_texts();
    assert_eq!(texts.len(), 9);
    for t in &texts {
        assert_eq!(t.text, t.outcome.text());
    }
    assert!(texts.iter().any(|t| t.text == "completed with bad ranges"));
    let b = Bench::new(TWO, &[Mode::Done]);
    assert_eq!(b.plan(2).outcomes, texts);
}

#[test]
fn a_fingerprint_refusal_is_typed_and_carries_the_select_again_hint() {
    let clock = TestClock {
        mono: AtomicU64::new(0),
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink_events: Emit = {
        let seen = Arc::clone(&seen);
        Arc::new(move |e| seen.lock().unwrap().push(e))
    };
    let mut sink = ForwardSink::new(&sink_events, &clock);
    let refuse = |refusal: Refusal, reason: &str| RunEvent::Refused {
        job_id: 1,
        tag: "x".into(),
        refusal,
        reason: reason.into(),
    };
    sink.event(&refuse(
        Refusal::FingerprintDiffers { field: "serial".into() },
        "the device changed (serial differs)",
    ));
    sink.event(&refuse(Refusal::NoSuchDevice, "no such device"));
    let seen = seen.lock().unwrap();
    assert!(matches!(
        &seen[0],
        BatchEvent::Refused { kind: RefusalKind::FingerprintDiffers, hint: Some(h), .. } if h == FINGERPRINT_DIFFERS_HINT
    ));
    assert!(matches!(
        &seen[1],
        BatchEvent::Refused {
            kind: RefusalKind::Other,
            hint: None,
            ..
        }
    ));
}

#[test]
fn confirm_close_lets_a_held_close_go_once_and_the_exit_then_cancels_and_records() {
    let b = Bench::new(TWO, &[Mode::Hang]);
    // No batch: nothing is held, and a stray confirmation does not unlock a later close.
    assert!(!b.wipe.on_close_requested());
    assert!(!b.wipe.confirm_close());
    let plan = b.plan(2);
    b.start(&plan, "2").unwrap();
    b.wait_for("started", |e| matches!(e, BatchEvent::Started));
    assert!(b.wipe.on_close_requested(), "the close is held while the batch runs");
    assert!(b.wipe.confirm_close(), "confirming lets the window close");
    assert!(!b.wipe.on_close_requested(), "the close that follows goes through");
    // The exit that follows is `shutdown`: every job is cancelled and recorded.
    assert!(shutdown(&b.wipe, Duration::from_secs(10)));
    let history = b.history();
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|l| l["outcome"] == "cancelled"));
}
