//! One helper session (PRD §3.1, §4.2, §5.1.7): reads protocol messages, decides for itself, runs the wipe engine.
//!
//! The helper never trusts its caller. A job names its device by fingerprint only; the helper finds it in its own
//! snapshot at `Plan` and again, per job, immediately before it opens the device at `Start`, and runs the core's
//! gate both times. Nothing here takes a path from a message, and nothing is written to disk.
//!
//! States: `AwaitHello -> Idle -> Planned -> Running -> Idle -> ...`. One batch at a time: `Plan` is accepted in
//! `Idle` only, and takes a fresh snapshot. A `Plan` that accepts no job stays `Idle` (there is nothing to `Start`),
//! and a batch whose every job has finished returns to `Idle`, so one session (one authorisation) serves several
//! batches. `Cancel(All)` in `Planned` finishes the accepted jobs as cancelled and returns to `Idle`. `Bye` ends the
//! session from any state after `Hello`, cancelling jobs still running. A caller that disappears (end of input without `Bye`) or an output
//! that fails (a closed pipe) cancels every job, waits for their results and ends the session: a root process never
//! keeps wiping with nobody to report to.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use blankslate_core::platform::Platform;
use blankslate_core::protocol::{
    self as wire, CancelTarget, ClientMsg, FrameError, HelperMsg, JobId, JobRequest, Method, ParseError, Refusal,
};
use blankslate_core::{Fingerprint, classify, discover};

use crate::engine::{self, Event, JobResult, JobSpec};
use crate::gate::{admit, bind};
use crate::raw::{self, RawDevice};

/// How often the loop looks at job progress while waiting for the caller.
const TICK: Duration = Duration::from_millis(20);

/// Opens the device a kernel name from the helper's own snapshot refers to. Tests substitute fakes.
pub trait DeviceOpener {
    /// # Errors
    /// Whatever the open reports: busy, gone, not permitted.
    fn open(&self, kernel_name: &str) -> io::Result<Box<dyn RawDevice>>;
}

/// The real thing: `/dev/<kernel_name>` through [`raw::open_by_name`].
pub struct SystemOpener;

impl DeviceOpener for SystemOpener {
    fn open(&self, kernel_name: &str) -> io::Result<Box<dyn RawDevice>> {
        raw::open_by_name(kernel_name)
    }
}

/// What the reader thread hands the session.
#[derive(Debug)]
pub enum Input {
    Line(Vec<u8>),
    /// The caller closed its end.
    Eof,
    /// A framing or read error; the stream cannot be trusted any more.
    Bad(String),
}

/// Reads lines from `reader` on a thread of its own, so the session can watch job progress while it waits.
pub fn spawn_reader(mut reader: impl BufRead + Send + 'static) -> Receiver<Input> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        loop {
            let item = match wire::read_line(&mut reader) {
                Ok(Some(line)) => Input::Line(line),
                Ok(None) => Input::Eof,
                Err(FrameError::Io(e)) => Input::Bad(format!("read failed: {e}")),
                Err(e) => Input::Bad(e.to_string()),
            };
            let last = !matches!(item, Input::Line(_));
            if tx.send(item).is_err() || last {
                return;
            }
        }
    });
    rx
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The caller said `Bye`.
    Bye,
    /// Input ended without `Bye`.
    CallerGone,
    /// Writing to the caller failed.
    OutputClosed,
    /// An out-of-order or malformed message, sent to the caller as `Error`.
    ProtocolError,
    /// The helper could not read the system.
    SystemError,
}

struct Planned {
    job_id: JobId,
    fingerprint: Fingerprint,
    kernel_name: String,
    spec: JobRequest,
}

struct Active {
    cancel: Arc<AtomicBool>,
    progress: Receiver<Event>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    AwaitHello,
    Idle,
    Planned,
    Running,
}

pub struct Session<'a, P: Platform, O: DeviceOpener> {
    pub platform: &'a P,
    pub opener: &'a O,
    pub helper_version: String,
}

impl<P: Platform, O: DeviceOpener> Session<'_, P, O> {
    /// Runs until the session ends. Every job has finished (or been cancelled and finished) by the time this returns.
    pub fn run(&self, input: &Receiver<Input>, out: &mut impl Write) -> End {
        let (done_tx, done_rx) = channel();
        let mut run = Run {
            session: self,
            out,
            out_failed: false,
            state: State::AwaitHello,
            planned: Vec::new(),
            pending: VecDeque::new(),
            known: BTreeSet::new(),
            active: BTreeMap::new(),
            done_tx,
            done_rx,
        };
        let end = loop {
            run.pump();
            // One job is opened per turn, so a slow open never holds up reading `Cancel`, `Bye` or end of input.
            run.open_next();
            if run.out_failed {
                break End::OutputClosed;
            }
            let wait = if run.pending.is_empty() { TICK } else { Duration::ZERO };
            match input.recv_timeout(wait) {
                Ok(Input::Line(line)) => match wire::parse_client(&line) {
                    Ok(msg) => {
                        if let Some(end) = run.handle(msg) {
                            break end;
                        }
                    }
                    Err(e) => break run.fail(&e),
                },
                Ok(Input::Eof) | Err(RecvTimeoutError::Disconnected) => break End::CallerGone,
                Ok(Input::Bad(message)) => {
                    run.emit(&HelperMsg::error(message));
                    break End::ProtocolError;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        run.wind_down();
        end
    }
}

struct Run<'s, 'a, P: Platform, O: DeviceOpener, W: Write> {
    session: &'s Session<'a, P, O>,
    out: &'s mut W,
    out_failed: bool,
    state: State,
    planned: Vec<Planned>,
    /// Jobs of an accepted `Start` not yet opened.
    pending: VecDeque<Planned>,
    /// Every job id the caller planned, accepted or not, so a late `Cancel` of a finished job is not an error.
    known: BTreeSet<JobId>,
    active: BTreeMap<JobId, Active>,
    done_tx: Sender<(JobId, JobResult)>,
    done_rx: Receiver<(JobId, JobResult)>,
}

impl<P: Platform, O: DeviceOpener, W: Write> Run<'_, '_, P, O, W> {
    fn emit(&mut self, msg: &HelperMsg) {
        if self.out_failed {
            return;
        }
        // A closed pipe is an `io::Error` (Rust ignores SIGPIPE), never a signal that kills the helper mid-write.
        if self
            .out
            .write_all(wire::encode(msg).as_bytes())
            .and_then(|()| self.out.flush())
            .is_err()
        {
            self.out_failed = true;
            self.cancel_all();
        }
    }

    fn fail(&mut self, e: &ParseError) -> End {
        self.emit(&HelperMsg::error(e.to_string()));
        End::ProtocolError
    }

    fn out_of_order(&mut self, what: &str) -> End {
        self.emit(&HelperMsg::error(format!("out-of-order message: {what}")));
        End::ProtocolError
    }

    fn cancel_all(&self) {
        for job in self.active.values() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn handle(&mut self, msg: ClientMsg) -> Option<End> {
        match (self.state, msg) {
            (State::AwaitHello, ClientMsg::Hello { .. }) => {
                let ready = HelperMsg::ready(self.session.helper_version.clone());
                self.emit(&ready);
                self.state = State::Idle;
                None
            }
            (State::AwaitHello, _) => Some(self.out_of_order("expected hello first")),
            (_, ClientMsg::Bye { .. }) => Some(End::Bye),
            (State::Idle, ClientMsg::Plan { jobs, .. }) => {
                let end = self.plan(&jobs);
                // With nothing accepted there is nothing to start: the caller may plan again without a `Start`.
                self.state = if self.planned.is_empty() {
                    State::Idle
                } else {
                    State::Planned
                };
                end
            }
            (State::Planned, ClientMsg::Start { .. }) => {
                self.pending = std::mem::take(&mut self.planned).into();
                self.state = State::Running;
                self.settle();
                None
            }
            (
                State::Planned,
                ClientMsg::Cancel {
                    target: CancelTarget::All,
                    ..
                },
            ) => {
                self.cancel_planned();
                None
            }
            // `Idle` is a batch that has settled (or none yet): a cancel that raced its end does nothing.
            (State::Running | State::Idle, ClientMsg::Cancel { target, .. }) => self.cancel(target),
            (_, ClientMsg::Hello { .. }) => Some(self.out_of_order("hello twice")),
            (_, ClientMsg::Plan { .. }) => Some(self.out_of_order("plan")),
            (_, ClientMsg::Start { .. }) => Some(self.out_of_order("start")),
            (_, ClientMsg::Cancel { .. }) => Some(self.out_of_order("cancel")),
        }
    }

    fn plan(&mut self, jobs: &[JobRequest]) -> Option<End> {
        // Job ids may repeat across batches; the previous batch's ids stay known until here so that a late `Cancel`
        // of one of them (in `Idle`) is not an error.
        self.known.clear();
        let snapshot = match self.session.platform.snapshot() {
            Ok(s) => s,
            Err(e) => {
                self.emit(&HelperMsg::error(format!("cannot read the system: {e}")));
                return Some(End::SystemError);
            }
        };
        let devices = discover(&snapshot);
        let mut bound: BTreeSet<usize> = BTreeSet::new();
        for job in jobs {
            let id = job.job_id;
            if !self.known.insert(id) {
                self.emit(&HelperMsg::refused(id, Refusal::Duplicate));
                continue;
            }
            let verdict = bind(&devices, &job.fingerprint, None).and_then(|i| {
                let verdict = classify(&snapshot, &devices[i]);
                admit(&verdict, job.ack_large).map(|()| i)
            });
            match verdict {
                Err(refusal) => self.emit(&HelperMsg::refused(id, refusal)),
                Ok(i) if !bound.insert(i) => self.emit(&HelperMsg::refused(id, Refusal::Duplicate)),
                Ok(i) => {
                    self.planned.push(Planned {
                        job_id: id,
                        fingerprint: job.fingerprint.clone(),
                        kernel_name: devices[i].platform.kernel_name.clone(),
                        spec: job.clone(),
                    });
                    self.emit(&HelperMsg::accepted(id));
                }
            }
        }
        None
    }

    /// For the next pending job: a fresh snapshot, the match and the gate again, then the open and the size check.
    fn open_next(&mut self) {
        let Some(job) = self.pending.pop_front() else { return };
        match self.open_job(&job) {
            Ok(dev) => self.spawn_job(&job, dev),
            Err(refusal) => self.emit(&HelperMsg::refused(job.job_id, refusal)),
        }
        self.settle();
    }

    /// `Running` ends when nothing is pending or active: every result has been received, so the workers are done and
    /// the session is ready for the next batch.
    fn settle(&mut self) {
        if self.state == State::Running && self.pending.is_empty() && self.active.is_empty() {
            self.state = State::Idle;
        }
    }

    /// `Cancel(All)` after `Plan` and before `Start`: nothing was opened, so each accepted job ends as cancelled with
    /// nothing touched, and the session is ready for another `Plan`.
    fn cancel_planned(&mut self) {
        for job in std::mem::take(&mut self.planned) {
            let result = JobResult::Cancelled {
                report: untouched_report(),
            };
            self.emit(&HelperMsg::finished(job.job_id, crate::wire::outcome(&result)));
        }
        self.state = State::Idle;
    }

    /// A job cancelled before it was opened ends as cancelled with nothing touched.
    fn cancel_pending(&mut self, only: Option<JobId>) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|j| only.is_none_or(|id| j.job_id == id));
        self.pending = kept.into();
        for job in gone {
            let result = JobResult::Cancelled {
                report: untouched_report(),
            };
            self.emit(&HelperMsg::finished(job.job_id, crate::wire::outcome(&result)));
        }
        self.settle();
    }

    fn open_job(&self, job: &Planned) -> Result<Box<dyn RawDevice>, Refusal> {
        let snapshot = self
            .session
            .platform
            .snapshot()
            .map_err(|e| Refusal::SnapshotFailed { message: e.to_string() })?;
        let devices = discover(&snapshot);
        let i = bind(&devices, &job.fingerprint, Some(&job.kernel_name))?;
        admit(&classify(&snapshot, &devices[i]), job.spec.ack_large)?;
        // The helper's own snapshot decides, never the caller's word: a discard on a device that cannot do one
        // is refused before anything is opened (bs-gntl).
        if job.spec.method == Method::Discard && !devices[i].discard_supported {
            return Err(Refusal::DiscardUnsupported);
        }
        let dev = self
            .session
            .opener
            .open(&devices[i].platform.kernel_name)
            .map_err(|e| Refusal::OpenFailed { message: e.to_string() })?;
        // The node may no longer be the device the snapshot described (a replug reusing the kernel name): what was
        // opened must still be the device the fingerprint says, or it is dropped unwritten. The snapshot's `diskseq`
        // catches a same-size replacement at the bind above; asking the opened device for its own `diskseq` closes
        // the window between that snapshot and this open (bs-3yph). A device that cannot report one (`None`) or a
        // fingerprint without one (0) falls back to capacity, sector size and `O_EXCL`.
        let fp = &job.fingerprint;
        let seq = dev
            .diskseq()
            .map_err(|e| Refusal::OpenFailed { message: e.to_string() })?;
        let field = if dev.size() != fp.capacity_bytes {
            Some("capacity_bytes")
        } else if dev.logical_sector() != fp.logical_sector {
            Some("logical_sector")
        } else if fp.diskseq != 0 && seq.is_some_and(|n| n != fp.diskseq) {
            Some("diskseq")
        } else {
            None
        };
        match field {
            Some(field) => Err(Refusal::FingerprintDiffers { field: field.into() }),
            None => Ok(dev),
        }
    }

    fn spawn_job(&mut self, job: &Planned, dev: Box<dyn RawDevice>) {
        let spec = JobSpec::new(
            crate::wire::method(job.spec.method),
            crate::wire::verify(job.spec.verify),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let (ptx, prx) = channel();
        let done = self.done_tx.clone();
        let flag = cancel.clone();
        let id = job.job_id;
        thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| engine::run_job(dev, &spec, &flag, &ptx)))
                .unwrap_or_else(|_| internal_failure());
            let _ = done.send((id, result));
        });
        self.active.insert(id, Active { cancel, progress: prx });
    }

    fn cancel(&mut self, target: CancelTarget) -> Option<End> {
        match target {
            CancelTarget::All => {
                self.cancel_all();
                self.cancel_pending(None);
            }
            CancelTarget::Job(id) => match self.active.get(&id) {
                Some(job) => job.cancel.store(true, Ordering::Relaxed),
                None if self.pending.iter().any(|j| j.job_id == id) => self.cancel_pending(Some(id)),
                // Planned and already finished or refused: nothing to cancel. Never planned: the caller is confused.
                None if self.known.contains(&id) => {}
                None => return Some(self.out_of_order("cancel of a job that was never planned")),
            },
        }
        None
    }

    /// Forwards progress and finished jobs.
    fn pump(&mut self) {
        let ids: Vec<JobId> = self.active.keys().copied().collect();
        for id in ids {
            self.forward_progress(id);
        }
        while let Ok((id, result)) = self.done_rx.try_recv() {
            self.finish(id, &result);
        }
    }

    fn forward_progress(&mut self, id: JobId) {
        let Some(job) = self.active.get(&id) else { return };
        // Only the latest figure matters; older ones are stale by the time they are read.
        let latest = job.progress.try_iter().last();
        if let Some(Event::Progress(p)) = latest {
            self.emit(&HelperMsg::Progress {
                v: wire::Version,
                job_id: id,
                phase: crate::wire::phase(p.phase),
                bytes_done: p.bytes_done,
                total: p.total,
                speed_bps: p.speed_bps,
                eta_s: p.eta_s,
            });
        }
    }

    fn finish(&mut self, id: JobId, result: &JobResult) {
        self.forward_progress(id);
        self.active.remove(&id);
        self.emit(&HelperMsg::finished(id, crate::wire::outcome(result)));
        self.settle();
    }

    /// Cancels what is still running and waits for every job's result before the session returns.
    fn wind_down(&mut self) {
        self.cancel_all();
        self.cancel_pending(None);
        while !self.active.is_empty() {
            if let Ok((id, result)) = self.done_rx.recv() {
                self.finish(id, &result);
            } else {
                break;
            }
        }
    }
}

fn untouched_report() -> engine::Report {
    engine::Report {
        bytes_done: 0,
        phase: None,
        bytes_written: 0,
        bad_ranges: Vec::new(),
        discard: None,
        verify: engine::VerifyOutcome::Skipped,
        peak_bytes: 0,
    }
}

fn internal_failure() -> JobResult {
    JobResult::Failed {
        reason: "internal error in the wipe engine".into(),
        report: untouched_report(),
    }
}
