#![allow(dead_code)]
//! A scripted helper and a fake clock, shared by the CLI's wipe tests and the core's run-driver tests: no terminal,
//! no signal, no `/dev`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use blankslate_core::Error;
use blankslate_core::protocol::{
    BadRange, CancelTarget, ClientMsg, HelperMsg, JobId, JobOutcome, JobRequest, Phase, Refusal, Report, VerifyOutcome,
};
use blankslate_core::run::{Clock, HelperLink, Recv};

type SleepHook = Box<dyn FnMut(u64)>;

pub struct FakeClock {
    pub sleeps: Cell<u64>,
    mono: Cell<u64>,
    pub on_sleep: RefCell<Option<SleepHook>>,
}

impl FakeClock {
    pub fn new() -> Self {
        Self {
            sleeps: Cell::new(0),
            mono: Cell::new(0),
            on_sleep: RefCell::new(None),
        }
    }
}

impl Clock for FakeClock {
    fn sleep(&self, _d: Duration) {
        self.sleeps.set(self.sleeps.get() + 1);
        if let Some(f) = self.on_sleep.borrow_mut().as_mut() {
            f(self.sleeps.get());
        }
    }
    fn mono_ms(&self) -> u64 {
        self.mono.set(self.mono.get() + 100);
        self.mono.get()
    }
    fn unix_secs(&self) -> i64 {
        1_800_000_000 + i64::try_from(self.sleeps.get() / 20).unwrap()
    }
}

/// What the scripted helper does with one job.
#[derive(Clone)]
pub enum B {
    Done,
    /// Done, after a secure discard.
    DoneSecureDiscard,
    BadRanges,
    VerifyFailed,
    Failed,
    Removed,
    Unresponsive,
    /// Refused at `Plan`.
    Refuse(Refusal),
    /// Refused at `Start` (the helper's second look).
    RefuseAtStart(Refusal),
    /// Reports progress and never finishes unless cancelled.
    Hang,
    /// The helper dies right after `Start`.
    Die,
    /// The helper sends an `Error` right after `Start`.
    HelperError(String),
}

pub fn report(bytes: u64, verify: VerifyOutcome, bad: Vec<BadRange>) -> Report {
    Report {
        bytes_done: bytes,
        phase: None,
        bytes_written: bytes,
        bad_ranges: bad,
        discard_secure: None,
        verify,
        peak_bytes: 0,
    }
}

type Queued = Result<HelperMsg, Recv2>;
type Responder = Box<dyn FnMut(&HelperMsg)>;

pub struct ScriptLink {
    pub sent: Rc<RefCell<Vec<ClientMsg>>>,
    behaviours: Vec<B>,
    jobs: Vec<JobRequest>,
    queue: VecDeque<Queued>,
    pub on_recv: Option<Responder>,
    idle: usize,
    finished: Vec<JobId>,
    started: bool,
    /// The helper exits instead of answering a `Cancel(All)` that arrives before `Start`.
    pub close_on_planned_cancel: bool,
    /// The helper stays alive and says nothing to a `Cancel(All)` that arrives before `Start`.
    pub silent_on_planned_cancel: bool,
    /// The helper reports an error to it.
    pub error_on_planned_cancel: bool,
    /// The read fails after it.
    pub fail_on_planned_cancel: bool,
    /// Sending any `Cancel` fails (the message is still recorded).
    pub fail_cancel_send: bool,
}

/// A terminal event the script can queue.
pub enum Recv2 {
    Closed,
    Failed(Error),
}

impl ScriptLink {
    pub fn new(behaviours: Vec<B>) -> Self {
        Self {
            sent: Rc::default(),
            behaviours,
            jobs: vec![],
            queue: VecDeque::new(),
            on_recv: None,
            idle: 0,
            finished: vec![],
            started: false,
            close_on_planned_cancel: false,
            silent_on_planned_cancel: false,
            error_on_planned_cancel: false,
            fail_on_planned_cancel: false,
            fail_cancel_send: false,
        }
    }

    /// A helper that fails when first read, like `pkexec` refusing to authorise.
    pub fn failing(e: Error) -> Self {
        let mut l = Self::new(vec![]);
        l.queue.push_back(Err(Recv2::Failed(e)));
        l
    }

    fn finish(&mut self, id: JobId, out: JobOutcome) {
        self.finished.push(id);
        self.queue.push_back(Ok(HelperMsg::finished(id, out)));
    }

    fn respond(&mut self, msg: &ClientMsg) {
        match msg {
            ClientMsg::Hello { .. } => self.queue.push_back(Ok(HelperMsg::ready("test"))),
            ClientMsg::Plan { jobs, .. } => {
                self.jobs.clone_from(jobs);
                self.finished.clear();
                self.started = false;
                for (i, j) in jobs.iter().enumerate() {
                    match self.behaviours.get(i) {
                        Some(B::Refuse(r)) => self.queue.push_back(Ok(HelperMsg::refused(j.job_id, r.clone()))),
                        _ => self.queue.push_back(Ok(HelperMsg::accepted(j.job_id))),
                    }
                }
            }
            ClientMsg::Start { .. } => {
                self.started = true;
                self.start();
            }
            ClientMsg::Cancel {
                target: CancelTarget::All,
                ..
            } if !self.started => {
                // Planned: every accepted job ends as cancelled, none was opened.
                if self.close_on_planned_cancel {
                    self.queue.push_back(Err(Recv2::Closed));
                    return;
                }
                if self.silent_on_planned_cancel {
                    return;
                }
                if self.error_on_planned_cancel {
                    self.queue.push_back(Ok(HelperMsg::error("boom".to_string())));
                    return;
                }
                if self.fail_on_planned_cancel {
                    self.queue.push_back(Err(Recv2::Failed(Error::NotAuthorised)));
                    return;
                }
                let ids: Vec<(usize, JobId)> = self.jobs.iter().map(|j| j.job_id).enumerate().collect();
                for (i, id) in ids {
                    if !matches!(self.behaviours.get(i), Some(B::Refuse(_))) && !self.finished.contains(&id) {
                        let r = report(0, VerifyOutcome::Skipped, vec![]);
                        self.finish(id, JobOutcome::Cancelled { report: r });
                    }
                }
            }
            ClientMsg::Cancel { target, .. } => {
                let ids: Vec<JobId> = self.jobs.iter().map(|j| j.job_id).collect();
                for (i, id) in ids.into_iter().enumerate() {
                    let hit = matches!(target, CancelTarget::All) || *target == CancelTarget::Job(id);
                    if hit && matches!(self.behaviours.get(i), Some(B::Hang)) && !self.finished.contains(&id) {
                        let r = report(5, VerifyOutcome::Skipped, vec![]);
                        self.finish(id, JobOutcome::Cancelled { report: r });
                    }
                }
            }
            ClientMsg::Bye { .. } => {}
        }
    }

    fn start(&mut self) {
        let jobs = self.jobs.clone();
        for (i, j) in jobs.iter().enumerate() {
            let b = self.behaviours.get(i).cloned().unwrap_or(B::Done);
            if matches!(b, B::Refuse(_)) {
                continue;
            }
            if let B::RefuseAtStart(r) = b {
                self.queue.push_back(Ok(HelperMsg::refused(j.job_id, r)));
                self.finished.push(j.job_id);
                continue;
            }
            self.queue.push_back(Ok(HelperMsg::Progress {
                v: blankslate_core::protocol::Version,
                job_id: j.job_id,
                phase: Phase::Pass { n: 1, of: 1 },
                bytes_done: 500,
                total: 1000,
                speed_bps: 2_000_000,
                eta_s: Some(65),
            }));
            let ok = |v| report(1000, v, vec![]);
            match b {
                B::Done => self.finish(
                    j.job_id,
                    JobOutcome::Done {
                        report: ok(VerifyOutcome::Passed),
                    },
                ),
                B::DoneSecureDiscard => {
                    let mut r = ok(VerifyOutcome::Passed);
                    r.discard_secure = Some(true);
                    self.finish(j.job_id, JobOutcome::Done { report: r });
                }
                B::BadRanges => {
                    let r = report(1000, VerifyOutcome::Passed, vec![BadRange { off: 4096, len: 4096 }]);
                    self.finish(j.job_id, JobOutcome::Done { report: r });
                }
                B::VerifyFailed => {
                    let v = VerifyOutcome::Failed {
                        mismatched_bytes: 7,
                        first_offsets: vec![1],
                        unreadable: vec![],
                    };
                    self.finish(j.job_id, JobOutcome::Done { report: ok(v) });
                }
                B::Failed => self.finish(
                    j.job_id,
                    JobOutcome::Failed {
                        reason: "write error".into(),
                        report: ok(VerifyOutcome::Skipped),
                    },
                ),
                B::Removed => self.finish(
                    j.job_id,
                    JobOutcome::Removed {
                        report: ok(VerifyOutcome::Skipped),
                    },
                ),
                B::Unresponsive => self.finish(
                    j.job_id,
                    JobOutcome::Unresponsive {
                        report: ok(VerifyOutcome::Skipped),
                    },
                ),
                B::Die => {
                    self.queue.clear();
                    self.queue.push_back(Err(Recv2::Closed));
                    return;
                }
                B::HelperError(message) => {
                    self.queue.clear();
                    self.queue.push_back(Ok(HelperMsg::error(message)));
                    return;
                }
                B::Hang | B::Refuse(_) | B::RefuseAtStart(_) => {}
            }
        }
    }
}

impl HelperLink for ScriptLink {
    fn send(&mut self, msg: &ClientMsg) -> Result<(), Error> {
        self.sent.borrow_mut().push(msg.clone());
        self.respond(msg);
        if self.fail_cancel_send && matches!(msg, ClientMsg::Cancel { .. }) {
            return Err(Error::NotAuthorised);
        }
        Ok(())
    }

    fn recv(&mut self, _wait: Duration) -> Recv {
        match self.queue.pop_front() {
            Some(Ok(m)) => {
                if let Some(f) = self.on_recv.as_mut() {
                    f(&m);
                }
                self.idle = 0;
                Recv::Msg(m)
            }
            Some(Err(Recv2::Closed)) => Recv::Closed,
            Some(Err(Recv2::Failed(e))) => Recv::Failed(e),
            None => {
                self.idle += 1;
                assert!(self.idle < 10_000, "the CLI waits for a message the script never sends");
                Recv::Timeout
            }
        }
    }
}
