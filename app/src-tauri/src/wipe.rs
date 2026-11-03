//! The wipe commands (PRD §3.1, §5.3, §7, §9): plan a batch, confirm and start it, follow it, cancel it, read the
//! history. Everything that matters is the core's: the gate admits devices, `confirm` checks the typed answers, the
//! run driver talks to the helper and writes the history. This module holds the state around that (the current
//! plan, whether a batch is running, the one helper session of the app) and turns the driver's events into
//! [`BatchEvent`]s. The UI decides nothing (invariant 3).
//!
//! The commands in `lib.rs` are thin wrappers; the logic is in functions over [`Ports`] and [`Wipe`], which the
//! tests drive with a fixture platform and a scripted helper.
//!
//! One worker thread owns the [`Session`] (it holds a `Box<dyn HelperLink>`, which is not `Send`). It opens the
//! session on its first batch, so a polkit prompt never blocks a command, and keeps it for the next batch while the
//! helper is ready.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use blankslate_core::confirm::{self, Target};
use blankslate_core::history::{self, Outcome, Record};
use blankslate_core::jobs::{self, Admission, Plan};
use blankslate_core::model::Device;
use blankslate_core::platform::Platform;
use blankslate_core::protocol::{BadRange, Method, Phase, Refusal, Verify, VerifyOutcome};
use blankslate_core::run::CancelToken;
use blankslate_core::run::{
    BatchEnd, Cause, Clock, End, HelperLink, HistoryCfg, OpenError, RunCtx, RunEvent, Session, Sink, texts,
};
use blankslate_core::{Error, Verdict, classify, discover};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

/// The grace period before the first write (PRD §5.3), the CLI's value. U2 may change it with the countdown UI.
pub const GRACE_SECS: u64 = 5;
/// The most often a job's progress goes to the window (the helper's own floor is 4 Hz; PRD §3.4).
const PROGRESS_MIN_MS: u64 = 100;
/// How long the app waits for a running batch to settle when it is asked to exit.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(15);

type Spawn = Arc<dyn Fn() -> Result<Box<dyn HelperLink>, Error> + Send + Sync>;
type Emit = Arc<dyn Fn(BatchEvent) + Send + Sync>;

/// Everything a command reaches outside itself, so a test can stand in for each.
#[derive(Clone)]
pub struct Ports {
    pub platform: Arc<dyn Platform + Send + Sync>,
    /// Starts the helper. Called on the worker thread, once per session.
    pub spawn: Spawn,
    pub history: HistoryCfg,
    pub clock: Arc<dyn Clock + Send + Sync>,
    pub grace_secs: u64,
    pub emit: Emit,
}

// ---------------------------------------------------------------------------------------------------------------
// Wire types

/// How a batch ended badly, for the notice on the Done screen. `None` in [`BatchEvent::Ended`] means the helper was
/// fine (jobs may still have failed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Broke {
    /// The helper could not be authorised (polkit said no or was dismissed).
    NotAuthorised,
    /// The helper could not be started, died, or went quiet.
    HelperFailed,
}

/// What a running batch tells the window, in the order things happen. Sent as the `batch_event` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
#[serde(tag = "event", rename_all = "snake_case")]
#[tauri_specta(event_name = "batch_event")]
pub enum BatchEvent {
    /// One more second of the grace period is starting.
    Countdown { seconds_left: u32 },
    /// The grace period ran out; the helper is about to be told to start.
    GraceOver,
    /// Everything was cancelled in the grace period; nothing was written.
    GraceCancelled,
    /// `Start` was sent: the wipe has begun.
    Started,
    /// At most 10 per second per job.
    Progress {
        job_id: u32,
        phase: Phase,
        #[specta(type = f64)]
        done: u64,
        #[specta(type = f64)]
        total: u64,
        #[specta(type = f64)]
        speed_bps: u64,
        #[specta(type = Option<f64>)]
        eta_s: Option<u64>,
    },
    /// A job ended and its history line is written.
    Finished {
        job_id: u32,
        outcome: Outcome,
        reason: Option<String>,
        verify: Option<VerifyOutcome>,
        bad_ranges: Vec<BadRange>,
        #[specta(type = f64)]
        bytes_written: u64,
        discard_secure: Option<bool>,
    },
    /// The helper refused a job (comes before that job's `Finished`). `kind` is the typed cause the window branches
    /// on, `hint` the core's words for what to do next (set for a changed device).
    Refused {
        job_id: u32,
        reason: String,
        kind: RefusalKind,
        hint: Option<String>,
    },
    /// Everything was asked to cancel. `first` is the first request; later ones mean the user is waiting.
    CancelRequested { first: bool },
    /// One job was asked to cancel; it ends when the helper answers.
    JobCancelRequested { job_id: u32 },
    /// A warning outside any one job: a helper error, a failed history write.
    Notice { message: String },
    /// The batch is over: every job has an outcome and the next batch may start.
    Ended { batch_id: u32, broke: Option<Broke> },
    /// A simulated batch ended at the confirmation: nothing was opened, written or recorded.
    Simulated { batch_id: u32 },
    /// The window was asked to close while a batch is in its countdown or running. The close did not happen; the
    /// window asks the user, and `confirm_close` closes it.
    CloseRequested,
}

/// Why the helper refused a job, as far as the window needs to tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// The device is not the one that was confirmed (its fingerprint differs).
    FingerprintDiffers,
    /// Any other refusal; the reason says which.
    Other,
}

/// What to do after a `fingerprint_differs` refusal.
pub const FINGERPRINT_DIFFERS_HINT: &str = "This device changed since you confirmed it. Select it again to confirm.";

/// An outcome and the core's words for it (`Outcome::text`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct OutcomeText {
    pub outcome: Outcome,
    pub text: String,
}

/// Every outcome with the core's text. The `match` has no wildcard, so a new outcome stops this compiling.
#[must_use]
pub fn outcome_texts() -> Vec<OutcomeText> {
    const ALL: [Outcome; 9] = [
        Outcome::Completed,
        Outcome::CompletedBadRanges,
        Outcome::VerifyFailed,
        Outcome::Failed,
        Outcome::Cancelled,
        Outcome::Removed,
        Outcome::Unresponsive,
        Outcome::RefusedByHelper,
        Outcome::RefusedBeforeHelper,
    ];
    ALL.iter()
        .map(|&outcome| {
            match outcome {
                Outcome::Completed
                | Outcome::CompletedBadRanges
                | Outcome::VerifyFailed
                | Outcome::Failed
                | Outcome::Cancelled
                | Outcome::Removed
                | Outcome::Unresponsive
                | Outcome::RefusedByHelper
                | Outcome::RefusedBeforeHelper => {}
            }
            OutcomeText {
                outcome,
                text: outcome.text().to_string(),
            }
        })
        .collect()
}

/// One device of a planned batch: the display data the sheet shows, as the core classified it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct PlannedDevice {
    pub job_id: u32,
    pub device: Device,
    /// Needs the over-512 GB acknowledgement (the gate said so).
    pub large: bool,
    pub discard_supported: bool,
}

/// A method and the core's one-line text for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct MethodText {
    pub method: Method,
    pub name: String,
    pub text: String,
}

/// What `plan_batch` returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct BatchPlan {
    /// Pass it to `start_batch`. A new plan makes older ids stale, and a started plan is used up.
    pub plan_id: u32,
    pub method: Method,
    pub verify: Verify,
    pub devices: Vec<PlannedDevice>,
    pub methods: Vec<MethodText>,
    pub flash_note: String,
    /// The core's words for each outcome, for the Done cards.
    pub outcomes: Vec<OutcomeText>,
}

/// Why `plan_batch` refused. Every variant carries the text to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanError {
    NothingSelected { message: String },
    NotConnected { by_id: String, message: String },
    NotWipeable { by_id: String, message: String },
    DiscardUnsupported { message: String },
    Other { message: String },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::NothingSelected { message }
        | Self::NotConnected { message, .. }
        | Self::NotWipeable { message, .. }
        | Self::DiscardUnsupported { message }
        | Self::Other { message }) = self;
        f.write_str(message)
    }
}

/// The typed text of a large device's acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct LargeAck {
    pub job_id: u32,
    pub answer: String,
}

/// Why `start_batch` refused. The window branches on `kind` and shows `message`, which is the core's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StartError {
    /// The typed count or suffix does not match. The plan stays current, so the answer can be retyped.
    WrongAnswer {
        message: String,
    },
    MissingLargeAck {
        job_id: u32,
        message: String,
    },
    WrongLargeAck {
        job_id: u32,
        message: String,
    },
    /// An acknowledgement for a device that does not need one (or is not in the plan).
    AckNotNeeded {
        job_id: u32,
        message: String,
    },
    /// The plan was replaced by a newer one, or was already used.
    PlanNotCurrent {
        message: String,
    },
    WipeRunning {
        message: String,
    },
    /// A planned device is gone, differs or is no longer admitted. The plan is dropped.
    DevicesChanged {
        message: String,
    },
    Other {
        message: String,
    },
}

impl StartError {
    fn wrong_answer() -> Self {
        Self::WrongAnswer {
            message: "That is not the number of devices or the last four characters of the tag.".into(),
        }
    }
    fn not_current() -> Self {
        Self::PlanNotCurrent {
            message: "That plan is no longer current; confirm again.".into(),
        }
    }
    fn running() -> Self {
        Self::WipeRunning {
            message: "A wipe is running.".into(),
        }
    }
    fn changed() -> Self {
        Self::DevicesChanged {
            message: "The devices changed; confirm again.".into(),
        }
    }
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::WrongAnswer { message }
        | Self::MissingLargeAck { message, .. }
        | Self::WrongLargeAck { message, .. }
        | Self::AckNotNeeded { message, .. }
        | Self::PlanNotCurrent { message }
        | Self::WipeRunning { message }
        | Self::DevicesChanged { message }
        | Self::Other { message }) = self;
        f.write_str(message)
    }
}

/// What `read_history` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct HistoryPage {
    /// Newest first.
    pub records: Vec<Record>,
    /// Lines that could not be read (another schema, or damaged).
    pub skipped: u32,
}

// ---------------------------------------------------------------------------------------------------------------
// State

struct Stored {
    plan_id: u32,
    plan: Plan,
}

struct Running {
    batch_id: u32,
    token: CancelToken,
}

#[derive(Default)]
struct Inner {
    next_plan: u32,
    next_batch: u32,
    plan: Option<Stored>,
    running: Option<Running>,
}

#[derive(Default)]
struct Shared {
    inner: Mutex<Inner>,
    /// Signalled when `running` is cleared.
    settled: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Batch {
    id: u32,
    plan: Plan,
    token: CancelToken,
    ports: Ports,
}

enum Work {
    Batch(Batch),
    Close,
}

struct Worker {
    tx: Sender<Work>,
    handle: JoinHandle<()>,
}

/// The app's wipe state, managed by Tauri.
#[derive(Default)]
pub struct Wipe {
    shared: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
    shut_down: AtomicBool,
    closing: AtomicBool,
}

impl Wipe {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A batch is in its countdown or running (the flag is set when it starts and cleared when it settles).
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.shared.lock().running.is_some()
    }

    /// [`shutdown`] has run: nothing is open and nothing will start.
    #[must_use]
    pub fn is_shut_down(&self) -> bool {
        self.shut_down.load(Ordering::SeqCst)
    }

    /// The user confirmed closing during a batch: the next close request goes through.
    pub fn allow_close(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    /// Whether a close request must be held for the user: a batch is running and the close was not confirmed.
    #[must_use]
    pub fn should_hold_close(&self) -> bool {
        self.is_running() && !self.closing.load(Ordering::SeqCst)
    }

    /// The window asked to close: `true` when it must be held for the user (see [`Wipe::should_hold_close`]).
    #[must_use]
    pub fn on_close_requested(&self) -> bool {
        self.should_hold_close()
    }

    /// The user confirmed closing during a batch. `true` when the window should now close: only a held close can
    /// be confirmed, so with no batch (or a close already confirmed) this does nothing and returns `false`.
    #[must_use]
    pub fn confirm_close(&self) -> bool {
        if !self.should_hold_close() {
            return false;
        }
        self.allow_close();
        true
    }

    /// Lets the process exit even though [`shutdown`] gave up waiting.
    pub fn force_shut_down(&self) {
        self.shut_down.store(true, Ordering::SeqCst);
    }

    fn submit(&self, batch: Batch) {
        let mut guard = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        let worker = guard.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let shared = Arc::clone(&self.shared);
            let handle = thread::Builder::new()
                .name("blankslate-wipe".into())
                .spawn(move || serve(&shared, &rx))
                .expect("spawn the wipe worker");
            Worker { tx, handle }
        });
        if let Err(mpsc::SendError(Work::Batch(b))) = worker.tx.send(Work::Batch(batch)) {
            // The worker is gone (it can only be after a panic outside a batch): the batch will never run. Release
            // the flag so the app is not stuck, and tell the window.
            let mut inner = self.shared.lock();
            inner.running = None;
            self.shared.settled.notify_all();
            drop(inner);
            (b.ports.emit)(BatchEvent::Ended {
                batch_id: b.id,
                broke: Some(Broke::HelperFailed),
            });
        }
    }
}

impl Drop for Wipe {
    fn drop(&mut self) {
        // A dropped sender ends the worker's loop, which closes the session.
        let _ = self.worker.get_mut().map(Option::take);
    }
}

/// Asks the running batch (if any) to cancel everything, waits up to `deadline` for it to settle, then closes the
/// helper session. Returns `true` when nothing was left running. Called when the app exits, so a closed window still
/// gives every job its outcome and its history line (PRD §5.4).
pub fn shutdown(wipe: &Wipe, deadline: Duration) -> bool {
    let until = Instant::now() + deadline;
    let mut inner = wipe.shared.lock();
    if let Some(r) = inner.running.as_ref() {
        r.token.trip();
    }
    while inner.running.is_some() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        inner = wipe
            .shared
            .settled
            .wait_timeout(inner, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    // Nothing runs now; no new batch can start after this.
    wipe.shut_down.store(true, Ordering::SeqCst);
    drop(inner);
    let worker = wipe.worker.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(w) = worker {
        let _ = w.tx.send(Work::Close);
        let _ = w.handle.join();
    }
    true
}

// ---------------------------------------------------------------------------------------------------------------
// plan_batch

fn snapshot_error(e: &Error) -> String {
    format!("Could not read the system: {e}")
}

/// Takes a fresh snapshot, admits each device through the core's gate and plans the jobs.
///
/// # Errors
/// [`PlanError`]: nothing selected, a device that is gone or not wipeable, discard on a device without it.
pub fn plan_batch(
    wipe: &Wipe,
    ports: &Ports,
    by_ids: &[String],
    method: Method,
    verify: Option<Verify>,
) -> Result<BatchPlan, PlanError> {
    if by_ids.is_empty() {
        return Err(PlanError::NothingSelected {
            message: "Select at least one device.".into(),
        });
    }
    let snapshot = ports.platform.snapshot().map_err(|e| PlanError::Other {
        message: snapshot_error(&e),
    })?;
    let devices = discover(&snapshot);
    let mut picked: Vec<(&Device, Verdict)> = Vec::new();
    for by_id in by_ids {
        // A device with no serial has no by-id path; its sysfs path (unique within a snapshot) names it instead.
        let named =
            |d: &&Device| d.fingerprint.by_id.as_deref() == Some(by_id.as_str()) || d.fingerprint.sysfs_path == *by_id;
        let Some(device) = devices.iter().find(named) else {
            return Err(PlanError::NotConnected {
                by_id: by_id.clone(),
                message: format!("{by_id} is no longer connected."),
            });
        };
        if picked.iter().any(|(d, _)| d.fingerprint == device.fingerprint) {
            return Err(PlanError::Other {
                message: format!("{} is selected twice.", device.display_tag),
            });
        }
        let verdict = classify(&snapshot, device);
        if jobs::admission(&verdict) == Admission::Refused {
            return Err(PlanError::NotWipeable {
                by_id: by_id.clone(),
                message: format!("{}: {}", device.display_tag, texts::verdict_text(&verdict)),
            });
        }
        picked.push((device, verdict));
    }
    let verify = verify.unwrap_or_else(|| jobs::default_verify(method));
    let refs: Vec<(&Device, &Verdict)> = picked.iter().map(|(d, v)| (*d, v)).collect();
    let plan = jobs::plan(&refs, method, verify).map_err(|e| match e {
        jobs::PlanError::DiscardUnsupported { .. } => PlanError::DiscardUnsupported { message: e.to_string() },
        jobs::PlanError::NotAdmitted { .. } => PlanError::Other { message: e.to_string() },
    })?;
    let planned = plan
        .jobs
        .iter()
        .zip(&picked)
        .map(|(job, (device, _))| PlannedDevice {
            job_id: job.job_id,
            device: (*device).clone(),
            large: job.large,
            discard_supported: device.discard_supported,
        })
        .collect();
    let mut inner = wipe.shared.lock();
    inner.next_plan += 1;
    let plan_id = inner.next_plan;
    inner.plan = Some(Stored { plan_id, plan });
    Ok(BatchPlan {
        plan_id,
        method,
        verify,
        devices: planned,
        methods: texts::METHODS
            .iter()
            .map(|(m, name)| MethodText {
                method: *m,
                name: (*name).to_string(),
                text: texts::method_line(*m).to_string(),
            })
            .collect(),
        flash_note: texts::FLASH_NOTE.to_string(),
        outcomes: outcome_texts(),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// start_batch

/// The checks that need only the plan and what was typed, in the order the window meets them.
fn check_confirmation(plan: &Plan, answer: &str, acks: &[LargeAck]) -> Result<(), StartError> {
    let targets: Vec<Target> = plan
        .jobs
        .iter()
        .map(|j| Target {
            tag: j.display_tag.clone(),
            large: j.large,
        })
        .collect();
    if !confirm::check_answer(&targets, answer) {
        return Err(StartError::wrong_answer());
    }
    for job in plan.jobs.iter().filter(|j| j.large) {
        match acks.iter().find(|a| a.job_id == job.job_id) {
            None => {
                return Err(StartError::MissingLargeAck {
                    job_id: job.job_id,
                    message: format!("{} is over 512 GB; type \"large\" to confirm it.", job.display_tag),
                });
            }
            Some(a) if !confirm::check_large_answer(&a.answer) => {
                return Err(StartError::WrongLargeAck {
                    job_id: job.job_id,
                    message: format!("{} needs the word \"large\".", job.display_tag),
                });
            }
            Some(_) => {}
        }
    }
    if let Some(a) = acks
        .iter()
        .find(|a| !plan.jobs.iter().any(|j| j.job_id == a.job_id && j.large))
    {
        return Err(StartError::AckNotNeeded {
            job_id: a.job_id,
            message: "That device does not need the large-device acknowledgement.".into(),
        });
    }
    Ok(())
}

/// A fresh look at the system: every planned device must still be there, identical, and admitted the same way.
fn devices_unchanged(ports: &Ports, plan: &Plan) -> Result<bool, Error> {
    let snapshot = ports.platform.snapshot()?;
    let devices = discover(&snapshot);
    Ok(plan.jobs.iter().all(|job| {
        devices.iter().any(|d| {
            d.fingerprint == job.fingerprint
                && (job.method != Method::Discard || d.discard_supported)
                && match jobs::admission(&classify(&snapshot, d)) {
                    Admission::Ready => !job.large,
                    Admission::NeedsLargeAck => job.large,
                    Admission::Refused => false,
                }
        })
    }))
}

/// Confirms and starts the current plan. Returns the batch id (the id `cancel_job` and `cancel_all` take).
///
/// A plan is single-use: the checks of the answer and the acknowledgements keep it when they fail (so a typo can be
/// retyped), and from the moment they pass it is taken, whatever comes after.
///
/// # Errors
/// [`StartError`], one variant per refusal.
pub fn start_batch(
    wipe: &Wipe,
    ports: &Ports,
    plan_id: u32,
    answer: &str,
    acks: &[LargeAck],
    simulate: bool,
) -> Result<u32, StartError> {
    let (batch_id, plan, token) = {
        let mut inner = wipe.shared.lock();
        // Checked under the lock that sets `running`, and `shutdown` sets the flag under the same lock: a start that
        // gets here either sees the flag or has `running` set before `shutdown` looks at it.
        if wipe.is_shut_down() {
            return Err(StartError::Other {
                message: "The app is closing.".into(),
            });
        }
        match inner.plan.as_ref() {
            Some(s) if s.plan_id == plan_id => {}
            _ => return Err(StartError::not_current()),
        }
        if inner.running.is_some() {
            return Err(StartError::running());
        }
        let stored = inner.plan.as_ref().expect("checked above");
        check_confirmation(&stored.plan, answer, acks)?;
        let stored = inner.plan.take().expect("checked above");
        inner.next_batch += 1;
        let batch_id = inner.next_batch;
        let token = CancelToken::new();
        inner.running = Some(Running {
            batch_id,
            token: token.clone(),
        });
        (batch_id, stored.plan, token)
    };
    let release = |wipe: &Wipe| {
        wipe.shared.lock().running = None;
        wipe.shared.settled.notify_all();
    };
    match devices_unchanged(ports, &plan) {
        Ok(true) => {}
        Ok(false) => {
            release(wipe);
            return Err(StartError::changed());
        }
        Err(e) => {
            release(wipe);
            return Err(StartError::Other {
                message: snapshot_error(&e),
            });
        }
    }
    if simulate {
        release(wipe);
        (ports.emit)(BatchEvent::Simulated { batch_id });
        return Ok(batch_id);
    }
    wipe.submit(Batch {
        id: batch_id,
        plan,
        token,
        ports: ports.clone(),
    });
    Ok(batch_id)
}

// ---------------------------------------------------------------------------------------------------------------
// cancel, history

/// Asks one job of the running batch to cancel. A `batch_id` that is not the running batch is ignored, so a late
/// click never reaches the next batch (job ids restart at 1 in every batch). Nothing running is a no-op.
pub fn cancel_job(wipe: &Wipe, batch_id: u32, job_id: u32) {
    if let Some(r) = wipe.shared.lock().running.as_ref().filter(|r| r.batch_id == batch_id) {
        r.token.cancel_job(job_id);
    }
}

/// Asks the running batch to cancel every job (same `batch_id` rule as [`cancel_job`]).
pub fn cancel_all(wipe: &Wipe, batch_id: u32) {
    if let Some(r) = wipe.shared.lock().running.as_ref().filter(|r| r.batch_id == batch_id) {
        r.token.trip();
    }
}

/// The history, newest first, filtered by the core's matcher when `query` is not empty.
///
/// # Errors
/// The message to show when the file exists but cannot be read.
pub fn read_history(cfg: &HistoryCfg, query: &str) -> Result<HistoryPage, String> {
    let Some(path) = cfg.path.as_deref() else {
        return Ok(HistoryPage {
            records: vec![],
            skipped: 0,
        });
    };
    let loaded = history::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let query = query.trim();
    let mut records: Vec<Record> = loaded
        .records
        .into_iter()
        .filter(|r| query.is_empty() || history::matches(r, query))
        .collect();
    records.reverse();
    Ok(HistoryPage {
        records,
        skipped: u32::try_from(loaded.skipped).unwrap_or(u32::MAX),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The worker

/// Forwards the driver's events as [`BatchEvent`]s, with a job's progress held to [`PROGRESS_MIN_MS`].
struct ForwardSink<'a> {
    emit: &'a Emit,
    clock: &'a dyn Clock,
    /// Per job: when its last progress went out and in which phase.
    last: HashMap<u32, (u64, Phase)>,
}

impl<'a> ForwardSink<'a> {
    fn new(emit: &'a Emit, clock: &'a dyn Clock) -> Self {
        Self {
            emit,
            clock,
            last: HashMap::new(),
        }
    }
}

impl Sink for ForwardSink<'_> {
    fn event(&mut self, e: &RunEvent) {
        let out = match e {
            RunEvent::Notice(message) => BatchEvent::Notice {
                message: message.clone(),
            },
            RunEvent::Refused {
                job_id,
                reason,
                refusal,
                ..
            } => {
                let differs = matches!(refusal, Refusal::FingerprintDiffers { .. });
                BatchEvent::Refused {
                    job_id: *job_id,
                    reason: reason.clone(),
                    kind: if differs {
                        RefusalKind::FingerprintDiffers
                    } else {
                        RefusalKind::Other
                    },
                    hint: differs.then(|| FINGERPRINT_DIFFERS_HINT.to_string()),
                }
            }
            RunEvent::Countdown { seconds_left } => BatchEvent::Countdown {
                seconds_left: u32::try_from(*seconds_left).unwrap_or(u32::MAX),
            },
            RunEvent::GraceCancelled => BatchEvent::GraceCancelled,
            RunEvent::GraceOver => BatchEvent::GraceOver,
            RunEvent::Started => BatchEvent::Started,
            RunEvent::Tick => return,
            RunEvent::Progress {
                job_id,
                phase,
                done,
                total,
                speed,
                eta,
            } => {
                let now = self.clock.mono_ms();
                if let Some((at, shown)) = self.last.get(job_id)
                    && shown == phase
                    && now.saturating_sub(*at) < PROGRESS_MIN_MS
                {
                    return;
                }
                self.last.insert(*job_id, (now, *phase));
                BatchEvent::Progress {
                    job_id: *job_id,
                    phase: *phase,
                    done: *done,
                    total: *total,
                    speed_bps: *speed,
                    eta_s: *eta,
                }
            }
            RunEvent::CancelRequested { first, .. } => BatchEvent::CancelRequested { first: *first },
            RunEvent::JobCancelRequested { job_id } => BatchEvent::JobCancelRequested { job_id: *job_id },
            RunEvent::Finished {
                job_id, fin, report, ..
            } => {
                self.last.remove(job_id);
                BatchEvent::Finished {
                    job_id: *job_id,
                    outcome: fin.outcome,
                    reason: fin.reason.clone(),
                    verify: report.as_ref().map(|r| r.verify.clone()),
                    bad_ranges: report.as_ref().map(|r| r.bad_ranges.clone()).unwrap_or_default(),
                    bytes_written: report.as_ref().map_or(0, |r| r.bytes_written),
                    discard_secure: report.as_ref().and_then(|r| r.discard_secure),
                }
            }
        };
        (self.emit)(out);
    }
}

/// `Some` when the helper, not a job, is what went wrong. A cancel before the plan is answered ends the session
/// without breaking it, so it is `None`.
fn broke_of(end: &BatchEnd, session_broken: bool) -> Option<Broke> {
    let not_authorised = end.jobs.iter().any(|j| j.fin.cause == Cause::NotAuthorised)
        || matches!(end.end, End::Aborted(Cause::NotAuthorised));
    if not_authorised {
        Some(Broke::NotAuthorised)
    } else if matches!(end.end, End::Aborted(_)) || session_broken {
        Some(Broke::HelperFailed)
    } else {
        None
    }
}

fn open_error_broke(e: &OpenError) -> Option<Broke> {
    match e {
        OpenError::Cancelled(_) => None,
        e if e.is_not_authorised() => Some(Broke::NotAuthorised),
        _ => Some(Broke::HelperFailed),
    }
}

/// Runs one batch on the session (opening it if there is none) and keeps the session only while the helper is ready.
fn run_one(session: &mut Option<Session>, b: &Batch) -> Option<Broke> {
    let ports = &b.ports;
    let mut sink = ForwardSink::new(&ports.emit, &*ports.clock);
    let mut ctx = RunCtx {
        clock: &*ports.clock,
        cancel: &b.token,
        sink: &mut sink,
        history: ports.history.clone(),
        grace_secs: ports.grace_secs,
    };
    if session.is_none() {
        let spawn = || (ports.spawn)();
        match Session::open(&spawn, concat!("blankslate-app ", env!("CARGO_PKG_VERSION")), &b.token) {
            Ok(s) => *session = Some(s.reusable()),
            Err(e) => {
                blankslate_core::run::fail_batch(&b.plan, &e, &mut ctx);
                return open_error_broke(&e);
            }
        }
    }
    let s = session.as_mut().expect("opened above");
    let end = s.run_batch(&b.plan, &mut ctx);
    let broke = broke_of(&end, s.is_broken());
    if !s.is_ready() {
        // Broken or over: say Bye if it still can be said, and open a new one for the next batch.
        if let Some(s) = session.take() {
            s.close();
        }
    }
    broke
}

fn serve(shared: &Shared, rx: &Receiver<Work>) {
    let mut session: Option<Session> = None;
    while let Ok(work) = rx.recv() {
        let Work::Batch(b) = work else { break };
        // Which jobs have had their `Finished` go out, so a panic can settle the rest.
        let settled: Arc<Mutex<Vec<u32>>> = Arc::default();
        let mut tracked = b.ports.clone();
        let (inner_emit, seen) = (Arc::clone(&b.ports.emit), Arc::clone(&settled));
        tracked.emit = Arc::new(move |e| {
            if let BatchEvent::Finished { job_id, .. } = &e {
                seen.lock().unwrap_or_else(PoisonError::into_inner).push(*job_id);
            }
            inner_emit(e);
        });
        let run = Batch {
            id: b.id,
            plan: b.plan.clone(),
            token: b.token.clone(),
            ports: tracked,
        };
        let result = catch_unwind(AssertUnwindSafe(|| run_one(&mut session, &run)));
        let broke = result.unwrap_or_else(|_| {
            // A panic in the driver: the helper's state is unknown. Drop the session (which ends the helper), and give
            // every job that has no outcome yet a failed one, so the window does not show it running for ever.
            session = None;
            let done = settled.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let open: Vec<u32> = b.plan.jobs.iter().map(|j| j.job_id).filter(|id| !done.contains(id)).collect();
            if !open.is_empty() {
                (b.ports.emit)(BatchEvent::Notice {
                    message: "The wipe stopped unexpectedly; the jobs still open were marked failed and no history was written for them.".into(),
                });
            }
            for job_id in open {
                (b.ports.emit)(BatchEvent::Finished {
                    job_id,
                    outcome: Outcome::Failed,
                    reason: Some("The wipe stopped unexpectedly.".into()),
                    verify: None,
                    bad_ranges: vec![],
                    bytes_written: 0,
                    discard_secure: None,
                });
            }
            Some(Broke::HelperFailed)
        });
        // Order matters: the flag is cleared before `ended` goes out, so the window may start the next batch at once.
        {
            let mut inner = shared.lock();
            inner.running = None;
            shared.settled.notify_all();
        }
        (b.ports.emit)(BatchEvent::Ended { batch_id: b.id, broke });
    }
    if let Some(s) = session.take() {
        s.close();
    }
}

#[cfg(test)]
mod tests;
