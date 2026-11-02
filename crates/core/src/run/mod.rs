//! The run driver (PRD §5.3, §5.4, §7, §8): ask the helper, count down, start, follow every job, record each one.
//! The CLI and the app both drive it, so a wipe is confirmed, planned, cancelled and written to the history the same
//! way in both. Everything outside sits behind a trait or a value in [`RunCtx`]: the helper behind
//! [`link::HelperLink`], time behind [`Clock`], cancelling in a [`CancelToken`], and what to show in a [`Sink`].
//!
//! The driver decides nothing about safety: the gate's verdicts come in as a [`Plan`] and the helper re-checks them.
//!
//! Ordering is part of the contract, because the CLI turns the events into exact output:
//! - a job ends with `unix_secs`, the history line (a failed write is a [`RunEvent::Notice`] first), then
//!   [`RunEvent::Finished`];
//! - [`RunEvent::Refused`] comes before the refusal's `Finished`;
//! - a spawn failure settles the jobs and then warns; every other abort warns and then settles.

pub mod cancel;
pub mod clock;
pub mod link;
pub mod texts;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use cancel::CancelToken;
pub use clock::{Clock, SystemClock};
pub use link::{HelperLink, Recv, Threaded};

use crate::Error;
use crate::history::{self, Outcome, Record};
use crate::jobs::{Job, Plan};
use crate::protocol::{CancelTarget, ClientMsg, HelperMsg, JobId, JobOutcome, Phase, Refusal, Report, VerifyOutcome};

const TICK: Duration = Duration::from_millis(50);
/// How many ticks (10 s) a helper gets to answer a `Cancel(All)` sent in the grace period.
const CANCEL_ANSWER_TICKS: u32 = 200;

/// Why a job ended, in the driver's own vocabulary. Front ends map it to their own (the CLI to an exit code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The job completed.
    Ok,
    /// The gate or the helper refused it.
    Refused,
    /// The system or the helper's startup failed: no snapshot, a helper error, a helper that would not start.
    Discovery,
    /// The helper could not be authorised.
    NotAuthorised,
    /// Anything else that stopped the job, a user cancel included.
    Failed,
}

/// How one job ended.
#[derive(Debug, Clone)]
pub struct Final {
    pub outcome: Outcome,
    pub reason: Option<String>,
    pub cause: Cause,
}

impl Final {
    #[must_use]
    pub fn new(outcome: Outcome, cause: Cause, reason: Option<String>) -> Self {
        Self { outcome, reason, cause }
    }

    /// The job did not run because it was cancelled.
    #[must_use]
    pub fn cancelled(reason: &str) -> Self {
        Self::new(Outcome::Cancelled, Cause::Failed, Some(reason.into()))
    }

    /// The job failed for `why`, with the given cause.
    #[must_use]
    pub fn failed(cause: Cause, why: &str) -> Self {
        Self::new(Outcome::Failed, cause, Some(why.into()))
    }
}

/// What the helper's answer for a finished job means.
#[must_use]
pub fn final_of(result: &JobOutcome) -> (Final, &Report) {
    let (outcome, reason, report) = match result {
        JobOutcome::Done { report } => {
            let o = if matches!(report.verify, VerifyOutcome::Failed { .. }) {
                Outcome::VerifyFailed
            } else if report.bad_ranges.is_empty() {
                Outcome::Completed
            } else {
                Outcome::CompletedBadRanges
            };
            (o, None, report)
        }
        JobOutcome::Cancelled { report } => (Outcome::Cancelled, None, report),
        JobOutcome::Failed { reason, report } => (Outcome::Failed, Some(reason.clone()), report),
        JobOutcome::Removed { report } => (Outcome::Removed, Some("the device was removed".into()), report),
        JobOutcome::Unresponsive { report } => (
            Outcome::Unresponsive,
            Some("the device stopped responding".into()),
            report,
        ),
    };
    let cause = if outcome == Outcome::Completed {
        Cause::Ok
    } else {
        Cause::Failed
    };
    (Final::new(outcome, cause, reason), report)
}

/// What a refusal from the helper means.
#[must_use]
pub fn final_of_refusal(r: &Refusal) -> Final {
    let (outcome, cause, reason) = match r {
        Refusal::SnapshotFailed { message } => (Outcome::RefusedByHelper, Cause::Discovery, message.clone()),
        Refusal::OpenFailed { message } => (Outcome::Failed, Cause::Failed, message.clone()),
        Refusal::NoSuchDevice => (Outcome::RefusedByHelper, Cause::Refused, "no such device".into()),
        Refusal::FingerprintDiffers { field } => (
            Outcome::RefusedByHelper,
            Cause::Refused,
            format!("the device changed ({field} differs)"),
        ),
        Refusal::NotWipeable { verdict } => (Outcome::RefusedByHelper, Cause::Refused, texts::verdict_text(verdict)),
        Refusal::Duplicate => (Outcome::RefusedByHelper, Cause::Refused, "listed twice".into()),
        Refusal::DiscardUnsupported => (
            Outcome::RefusedByHelper,
            Cause::Refused,
            "the device does not support discard".into(),
        ),
        Refusal::Ambiguous => (
            Outcome::RefusedByHelper,
            Cause::Refused,
            "more than one device looks like it".into(),
        ),
    };
    Final::new(outcome, cause, Some(reason))
}

/// Where and how a job is written to the history (PRD §7).
#[derive(Debug, Clone)]
pub struct HistoryCfg {
    /// `None`: no history is kept.
    pub path: Option<PathBuf>,
    pub hostname: String,
    /// The version of the program that ran the wipe.
    pub app_version: String,
}

impl HistoryCfg {
    /// The history of the current user on this machine: the XDG path, the host name, and the caller's version.
    #[must_use]
    pub fn from_env(app_version: &str) -> Self {
        Self {
            path: history::history_path(
                std::env::var("XDG_DATA_HOME").ok().as_deref(),
                std::env::var("HOME").ok().as_deref(),
            ),
            hostname: crate::platform::hostname(),
            app_version: app_version.to_string(),
        }
    }
}

/// Appends one job's record. `Err` is the notice to show: the wipe has already happened, so a failed write only warns.
///
/// # Errors
/// The message to show when the history file cannot be written.
pub fn write_history(
    cfg: &HistoryCfg,
    job: &Job,
    started: i64,
    ended: i64,
    fin: &Final,
    report: Option<&Report>,
) -> Result<(), String> {
    let Some(path) = cfg.path.as_deref() else {
        return Ok(());
    };
    let record = Record {
        schema: history::SCHEMA,
        job_id: job.job_id,
        started: history::rfc3339(started),
        ended: history::rfc3339(ended),
        display_tag: job.display_tag.clone(),
        fingerprint: job.fingerprint.clone(),
        method: job.method,
        verify: job.verify,
        verify_result: report.map(|r| r.verify.clone()),
        outcome: fin.outcome,
        reason: fin.reason.clone(),
        bytes_written: report.map_or(0, |r| r.bytes_written),
        bad_ranges: report.map(|r| r.bad_ranges.clone()).unwrap_or_default(),
        discard_secure: report.and_then(|r| r.discard_secure),
        app_version: cfg.app_version.clone(),
        hostname: cfg.hostname.clone(),
    };
    history::append(path, &record).map_err(|e| format!("could not write {}: {e}", display(path)))
}

fn display(p: &Path) -> String {
    p.display().to_string()
}

/// What the driver tells its front end, in the order things happen.
#[derive(Debug, Clone)]
pub enum RunEvent {
    /// A warning outside any one job: a helper error, a failed history write.
    Notice(String),
    /// The helper refused a job. Comes before that job's `Finished`.
    Refused {
        job_id: JobId,
        tag: String,
        refusal: Refusal,
        reason: String,
    },
    /// One more second of the grace period is starting.
    Countdown { seconds_left: u64 },
    /// The grace period was cancelled before any write.
    GraceCancelled,
    /// The grace period ran out; nothing has been sent yet.
    GraceOver,
    /// `Start` was sent.
    Started,
    /// Nothing arrived from the helper for a tick.
    Tick,
    Progress {
        job_id: JobId,
        phase: Phase,
        done: u64,
        total: u64,
        speed: u64,
        eta: Option<u64>,
    },
    /// Everything was asked to cancel. `first` is the first request; later ones mean the user is waiting.
    CancelRequested { count: usize, first: bool },
    /// One job was asked to cancel. It ends when the helper answers.
    JobCancelRequested { job_id: JobId },
    /// A job ended and its history line is written.
    Finished {
        job_id: JobId,
        tag: String,
        fin: Final,
        report: Option<Report>,
    },
}

/// Where the driver's events go.
pub trait Sink {
    fn event(&mut self, e: &RunEvent);
}

/// Everything one batch reaches outside itself.
pub struct RunCtx<'a> {
    pub clock: &'a dyn Clock,
    pub cancel: &'a CancelToken,
    pub sink: &'a mut dyn Sink,
    pub history: HistoryCfg,
    pub grace_secs: u64,
}

/// One job's end, with what the summary needs.
#[derive(Debug, Clone)]
pub struct JobEnd {
    pub job: Job,
    pub fin: Final,
    pub report: Option<Report>,
    pub started: i64,
    pub ended: i64,
}

/// How a batch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Every job has an outcome and the front end shows a summary: finished, cancelled, refused, or the helper broke.
    Summary,
    /// The run stopped before the wipe could go on, with no summary.
    Aborted(Cause),
}

#[derive(Debug, Clone)]
pub struct BatchEnd {
    /// In plan order.
    pub jobs: Vec<JobEnd>,
    pub end: End,
}

/// Why no session could be opened. [`fail_batch`] records the jobs of the batch that never started.
#[derive(Debug, Clone)]
pub enum OpenError {
    /// Cancelled before the helper was ready; the string is the reason recorded for each job.
    Cancelled(&'static str),
    /// The helper could not be started. The jobs are settled first and the message shown after.
    Spawn(String),
    /// The helper started but did not become ready. The message is shown first and the jobs settled after.
    Helper { cause: Cause, message: String },
}

impl OpenError {
    #[must_use]
    pub fn is_not_authorised(&self) -> bool {
        matches!(
            self,
            Self::Helper {
                cause: Cause::NotAuthorised,
                ..
            }
        )
    }
}

enum State {
    /// Ready for a batch.
    Ready,
    /// The helper died or went quiet (mid-wipe, or when a grace-period cancel was sent). `close` still says Bye, as
    /// the CLI always has.
    Broken,
    /// Over: a `Bye` went out, or the run aborted. Nothing more is sent.
    Ended,
}

/// An open conversation with the helper (after Hello and Ready).
pub struct Session {
    link: Box<dyn HelperLink>,
    state: State,
    /// A whole-batch cancel in the grace period keeps the session (`Cancel(All)`, drain, `Ready`) instead of `Bye`.
    reusable: bool,
}

impl Session {
    /// Starts the helper and waits for `Ready`.
    ///
    /// # Errors
    /// [`OpenError`]: cancelled, not started, or not ready (`NotAuthorised` among them).
    pub fn open(
        spawn: &dyn Fn() -> Result<Box<dyn HelperLink>, Error>,
        client: &str,
        cancel: &CancelToken,
    ) -> Result<Session, OpenError> {
        if cancel.is_set() {
            return Err(OpenError::Cancelled("cancelled before the helper started"));
        }
        let mut link = spawn().map_err(|e| OpenError::Spawn(e.to_string()))?;
        let _ = link.send(&ClientMsg::hello(client));
        let helper = |cause, message: &str| OpenError::Helper {
            cause,
            message: message.to_string(),
        };
        loop {
            if cancel.is_set() {
                let _ = link.send(&ClientMsg::bye());
                return Err(OpenError::Cancelled("cancelled before the helper was ready"));
            }
            match link.recv(TICK) {
                Recv::Timeout => {}
                Recv::Msg(HelperMsg::Ready { .. }) => {
                    return Ok(Session {
                        link,
                        state: State::Ready,
                        reusable: false,
                    });
                }
                Recv::Msg(HelperMsg::Error { message, .. }) => {
                    return Err(helper(Cause::Discovery, &format!("the helper reported: {message}")));
                }
                Recv::Msg(_) => return Err(helper(Cause::Discovery, "the helper did not say ready")),
                Recv::Failed(Error::NotAuthorised) => {
                    return Err(helper(
                        Cause::NotAuthorised,
                        "not authorised: the helper could not be started with administrator rights",
                    ));
                }
                Recv::Failed(e) => return Err(helper(Cause::Discovery, &e.to_string())),
                Recv::Closed => return Err(helper(Cause::Discovery, "the helper exited before saying ready")),
            }
        }
    }

    /// Keeps the session for the next batch after a whole-batch cancel in the grace period: the driver sends
    /// `Cancel(All)`, reads the `Finished` messages and stays ready. Without this (the CLI) that cancel says `Bye`.
    #[must_use]
    pub fn reusable(mut self) -> Self {
        self.reusable = true;
        self
    }

    /// Runs one batch from the `Plan` to the last job's end. No `Hello` and no `Bye`: [`Session::close`] says Bye.
    ///
    /// A whole-batch cancel in the grace period ends a plain session with `Bye`. A [`Session::reusable`] one sends
    /// `Cancel(All)`, settles the jobs from the helper's `Finished` messages and stays ready for the next batch.
    ///
    /// The job-cancel queue of `ctx.cancel` is emptied when the batch starts and when it ends.
    pub fn run_batch(&mut self, batch: &Plan, ctx: &mut RunCtx<'_>) -> BatchEnd {
        ctx.cancel.clear_jobs();
        let end = if matches!(self.state, State::Ready) {
            let mut b = Batch::new(batch, ctx);
            match self.drive(&mut b) {
                Ok(end) | Err(end) => end,
            }
        } else {
            let err = OpenError::Helper {
                cause: Cause::Failed,
                message: "the helper session has ended".into(),
            };
            fail_batch(batch, &err, ctx)
        };
        ctx.cancel.clear_jobs();
        end
    }

    /// The helper is there and idle: the next batch can run on this session.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready)
    }

    /// The helper died or went quiet. A session that ended on the user's cancel before the plan was answered is over
    /// but not broken.
    #[must_use]
    pub fn is_broken(&self) -> bool {
        matches!(self.state, State::Broken)
    }

    /// Says Bye, unless the session is already over.
    pub fn close(mut self) {
        if !matches!(self.state, State::Ended) {
            let _ = self.link.send(&ClientMsg::bye());
        }
    }

    fn bye(&mut self) {
        let _ = self.link.send(&ClientMsg::bye());
        self.state = State::Ended;
    }

    /// Ends the run early: warn, then record every open job as failed.
    fn abort(&mut self, b: &mut Batch<'_, '_>, cause: Cause, why: &str) -> BatchEnd {
        b.notice(why);
        b.settle_pending(&Final::failed(cause, why));
        self.state = State::Ended;
        b.end(End::Aborted(cause))
    }

    /// Plan to the end. `Err` is an early end, `Ok` the normal one; both are a [`BatchEnd`].
    fn drive(&mut self, b: &mut Batch<'_, '_>) -> Result<BatchEnd, BatchEnd> {
        let requests = b.slots.iter().map(|s| s.job.request()).collect();
        if self.link.send(&ClientMsg::plan(requests)).is_err() {
            return Err(self.abort(b, Cause::Discovery, "the helper went away before the plan"));
        }
        self.await_plan(b)?;
        if !b.pending() {
            return Ok(b.end(End::Summary));
        }
        if b.grace() {
            if self.reusable {
                self.cancel_planned(b);
            } else {
                self.bye();
                b.settle_pending(&Final::cancelled("cancelled in the grace period"));
            }
            return Ok(b.end(End::Summary));
        }
        let begun = b.ctx.clock.unix_secs();
        for s in &mut b.slots {
            s.started = begun;
        }
        if self.link.send(&ClientMsg::start()).is_err() {
            return Err(self.abort(b, Cause::Failed, "the helper went away before the start"));
        }
        b.emit(&RunEvent::Started);
        self.send_job_cancels(b);
        let broke = self.wipe_loop(b);
        if let Some(cause) = broke {
            b.settle_broken(cause);
            self.state = State::Broken;
        }
        Ok(b.end(End::Summary))
    }

    /// `Cancel(All)` while the helper is only planned: it answers `Finished(cancelled)` per accepted job and goes
    /// back to idle, so the session stays `Ready`. If the helper goes away first, the jobs are still cancelled
    /// (nothing was written) and the session is `Broken`.
    fn cancel_planned(&mut self, b: &mut Batch<'_, '_>) {
        let cancelled = Final::cancelled("cancelled in the grace period");
        if self.link.send(&ClientMsg::cancel(CancelTarget::All)).is_err() {
            b.notice("the helper went away before the cancel");
            b.settle_pending(&cancelled);
            self.state = State::Broken;
            return;
        }
        let mut quiet = 0;
        while b.pending() {
            match self.link.recv(TICK) {
                Recv::Msg(HelperMsg::Finished { job_id, .. }) => {
                    if let Some(i) = b.index(job_id) {
                        b.settle(i, &cancelled, None);
                    }
                }
                Recv::Msg(HelperMsg::Refused { job_id, refusal, .. }) => b.refuse(job_id, &refusal),
                Recv::Msg(HelperMsg::Error { message, .. }) => {
                    b.notice(&format!("the helper reported: {message}"));
                    b.settle_pending(&cancelled);
                    self.state = State::Broken;
                }
                Recv::Msg(_) => {}
                Recv::Timeout => {
                    quiet += 1;
                    if quiet >= CANCEL_ANSWER_TICKS {
                        b.notice("the helper did not answer the cancel");
                        b.settle_pending(&cancelled);
                        self.state = State::Broken;
                    }
                }
                Recv::Closed => {
                    b.notice("the helper exited before the cancel was answered");
                    b.settle_pending(&cancelled);
                    self.state = State::Broken;
                }
                Recv::Failed(e) => {
                    b.notice(&e.to_string());
                    b.settle_pending(&cancelled);
                    self.state = State::Broken;
                }
            }
        }
    }

    /// Waits for an `Accepted` or `Refused` per job.
    fn await_plan(&mut self, b: &mut Batch<'_, '_>) -> Result<(), BatchEnd> {
        let mut answered = 0;
        while answered < b.slots.len() {
            if b.ctx.cancel.is_set() {
                self.bye();
                b.settle_pending(&Final::cancelled("cancelled before the wipe started"));
                return Err(b.end(End::Summary));
            }
            match self.link.recv(TICK) {
                Recv::Msg(HelperMsg::Accepted { .. }) => answered += 1,
                Recv::Msg(HelperMsg::Refused { job_id, refusal, .. }) => {
                    answered += 1;
                    b.refuse(job_id, &refusal);
                }
                Recv::Msg(HelperMsg::Error { message, .. }) => {
                    let why = format!("the helper reported: {message}");
                    return Err(self.abort(b, Cause::Discovery, &why));
                }
                Recv::Timeout | Recv::Msg(_) => {}
                Recv::Closed => {
                    return Err(self.abort(b, Cause::Discovery, "the helper exited before the wipe"));
                }
                Recv::Failed(e) => return Err(self.abort(b, Cause::Discovery, &e.to_string())),
            }
        }
        Ok(())
    }

    /// `Cancel(Job)` for every job asked to cancel that the helper has not been told about. Only after `Start`: the
    /// helper rejects a cancel while it is only planned.
    fn send_job_cancels(&mut self, b: &mut Batch<'_, '_>) {
        for s in &mut b.slots {
            if s.cancel_req && !s.cancel_sent && s.fin.is_none() {
                s.cancel_sent = true;
                let _ = self.link.send(&ClientMsg::cancel(CancelTarget::Job(s.job.job_id)));
            }
        }
    }

    /// Runs until every job has ended; returns the cause if the helper broke first.
    fn wipe_loop(&mut self, b: &mut Batch<'_, '_>) -> Option<Cause> {
        let mut seen_cancels = 0;
        while b.pending() {
            let c = b.ctx.cancel.count();
            if c > seen_cancels {
                let first = seen_cancels == 0;
                b.emit(&RunEvent::CancelRequested { count: c, first });
                if first {
                    let _ = self.link.send(&ClientMsg::cancel(CancelTarget::All));
                }
                seen_cancels = c;
            }
            if seen_cancels == 0 {
                b.drain_job_cancels();
                self.send_job_cancels(b);
            } else {
                // Everything is already cancelling.
                let _ = b.ctx.cancel.take_jobs();
            }
            match self.link.recv(TICK) {
                Recv::Timeout => b.emit(&RunEvent::Tick),
                Recv::Msg(HelperMsg::Progress {
                    job_id,
                    phase,
                    bytes_done,
                    total,
                    speed_bps,
                    eta_s,
                    ..
                }) => b.progress(job_id, phase, bytes_done, total, speed_bps, eta_s),
                Recv::Msg(HelperMsg::Finished { job_id, result, .. }) => {
                    if let Some(i) = b.index(job_id) {
                        let (fin, report) = final_of(&result);
                        b.settle(i, &fin, Some(report));
                    }
                }
                Recv::Msg(HelperMsg::Refused { job_id, refusal, .. }) => b.refuse(job_id, &refusal),
                Recv::Msg(HelperMsg::Error { message, .. }) => {
                    b.notice(&format!("the helper reported: {message}"));
                    return Some(Cause::Discovery);
                }
                Recv::Msg(_) => {}
                Recv::Closed => {
                    b.notice("the helper exited before every job finished");
                    return Some(Cause::Failed);
                }
                Recv::Failed(e) => {
                    b.notice(&e.to_string());
                    return Some(Cause::Failed);
                }
            }
        }
        None
    }
}

/// Records every job of a batch that never started because no session opened: the jobs get their outcomes and history
/// lines, and the front end gets the events, exactly as if the run had failed at that point.
pub fn fail_batch(batch: &Plan, err: &OpenError, ctx: &mut RunCtx<'_>) -> BatchEnd {
    let mut b = Batch::new(batch, ctx);
    match err {
        OpenError::Cancelled(reason) => {
            b.settle_pending(&Final::cancelled(reason));
            b.end(End::Summary)
        }
        OpenError::Spawn(message) => {
            b.settle_pending(&Final::failed(Cause::Discovery, message));
            b.notice(message);
            b.end(End::Aborted(Cause::Discovery))
        }
        OpenError::Helper { cause, message } => {
            b.notice(message);
            b.settle_pending(&Final::failed(*cause, message));
            b.end(End::Aborted(*cause))
        }
    }
}

struct Slot {
    job: Job,
    started: i64,
    ended: i64,
    fin: Option<Final>,
    report: Option<Report>,
    /// Asked to cancel on its own, and whether that was before `Start`.
    cancel_req: bool,
    cancel_in_grace: bool,
    cancel_sent: bool,
}

/// The state of one batch while it runs.
struct Batch<'a, 'c> {
    slots: Vec<Slot>,
    ctx: &'a mut RunCtx<'c>,
    /// The grace period is running: a job cancel now is sent after `Start`.
    grace_open: bool,
}

impl<'a, 'c> Batch<'a, 'c> {
    fn new(plan: &Plan, ctx: &'a mut RunCtx<'c>) -> Self {
        let now = ctx.clock.unix_secs();
        let slots = plan
            .jobs
            .iter()
            .cloned()
            .map(|job| Slot {
                job,
                started: now,
                ended: 0,
                fin: None,
                report: None,
                cancel_req: false,
                cancel_in_grace: false,
                cancel_sent: false,
            })
            .collect();
        Self {
            slots,
            ctx,
            grace_open: false,
        }
    }

    fn emit(&mut self, e: &RunEvent) {
        self.ctx.sink.event(e);
    }

    fn notice(&mut self, s: &str) {
        self.emit(&RunEvent::Notice(s.to_string()));
    }

    fn index(&self, id: JobId) -> Option<usize> {
        self.slots.iter().position(|s| s.job.job_id == id)
    }

    fn pending(&self) -> bool {
        self.slots.iter().any(|s| s.fin.is_none())
    }

    fn end(&self, end: End) -> BatchEnd {
        let jobs = self
            .slots
            .iter()
            .map(|s| JobEnd {
                job: s.job.clone(),
                fin: s
                    .fin
                    .clone()
                    .unwrap_or_else(|| Final::failed(Cause::Failed, "the job did not finish")),
                report: s.report.clone(),
                started: s.started,
                ended: s.ended,
            })
            .collect();
        BatchEnd { jobs, end }
    }

    /// Records the end of a job: `unix_secs`, the history line, then the event. A job ends once.
    fn settle(&mut self, i: usize, fin: &Final, report: Option<&Report>) {
        if self.slots[i].fin.is_some() {
            return;
        }
        let ended = self.ctx.clock.unix_secs();
        let s = &mut self.slots[i];
        s.fin = Some(fin.clone());
        s.ended = ended;
        s.report = report.cloned();
        let (job, started) = (s.job.clone(), s.started);
        if let Err(notice) = write_history(&self.ctx.history, &job, started, ended, fin, report) {
            self.notice(&notice);
        }
        self.emit(&RunEvent::Finished {
            job_id: job.job_id,
            tag: job.display_tag,
            fin: fin.clone(),
            report: report.cloned(),
        });
    }

    fn settle_pending(&mut self, fin: &Final) {
        for i in 0..self.slots.len() {
            if self.slots[i].fin.is_none() {
                self.settle(i, fin, None);
            }
        }
    }

    /// The helper stopped. A job cancelled in the grace period was never going to write; the rest failed.
    fn settle_broken(&mut self, cause: Cause) {
        let failed = Final::failed(cause, "the helper stopped before the job finished");
        let cancelled = Final::cancelled("cancelled in the grace period");
        for i in 0..self.slots.len() {
            if self.slots[i].fin.is_none() {
                let fin = if self.slots[i].cancel_in_grace {
                    &cancelled
                } else {
                    &failed
                };
                self.settle(i, fin, None);
            }
        }
    }

    fn refuse(&mut self, job_id: JobId, refusal: &Refusal) {
        let Some(i) = self.index(job_id) else { return };
        let fin = final_of_refusal(refusal);
        self.emit(&RunEvent::Refused {
            job_id,
            tag: self.slots[i].job.display_tag.clone(),
            refusal: refusal.clone(),
            reason: fin.reason.clone().unwrap_or_default(),
        });
        self.settle(i, &fin, None);
    }

    fn progress(&mut self, job_id: JobId, phase: Phase, done: u64, total: u64, speed: u64, eta: Option<u64>) {
        let Some(i) = self.index(job_id) else { return };
        if self.slots[i].fin.is_some() {
            return;
        }
        self.emit(&RunEvent::Progress {
            job_id,
            phase,
            done,
            total,
            speed,
            eta,
        });
    }

    /// Takes the queued per-job cancels: a job still running is marked, the rest (unknown or over) are dropped.
    fn drain_job_cancels(&mut self) {
        for id in self.ctx.cancel.take_jobs() {
            let Some(i) = self.index(id) else { continue };
            if self.slots[i].fin.is_some() || self.slots[i].cancel_req {
                continue;
            }
            self.slots[i].cancel_req = true;
            self.slots[i].cancel_in_grace = self.grace_open;
            self.emit(&RunEvent::JobCancelRequested { job_id: id });
        }
    }

    /// Every job still pending has been asked to cancel: nothing is left to start.
    fn all_pending_cancelled(&self) -> bool {
        self.pending() && self.slots.iter().filter(|s| s.fin.is_none()).all(|s| s.cancel_req)
    }

    /// Counts down; `true` if everything was cancelled before any write.
    fn grace(&mut self) -> bool {
        self.grace_open = true;
        let cancelled = self.count_down();
        self.grace_open = false;
        cancelled
    }

    fn count_down(&mut self) -> bool {
        for left in (1..=self.ctx.grace_secs).rev() {
            self.emit(&RunEvent::Countdown { seconds_left: left });
            for _ in 0..(1000 / TICK.as_millis()) {
                if self.grace_cancelled() {
                    return true;
                }
                self.ctx.clock.sleep(TICK);
            }
        }
        if self.grace_cancelled() {
            return true;
        }
        self.emit(&RunEvent::GraceOver);
        false
    }

    fn grace_cancelled(&mut self) -> bool {
        self.drain_job_cancels();
        if self.ctx.cancel.is_set() || self.all_pending_cancelled() {
            self.emit(&RunEvent::GraceCancelled);
            return true;
        }
        false
    }
}
