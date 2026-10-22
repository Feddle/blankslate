#![allow(dead_code)]
//! Runs `wipe::run` in-process against a fixture snapshot and a scripted helper: no terminal, no signal, no `/dev`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Cursor;
use std::rc::Rc;
use std::time::Duration;

use blankslate::cancel::CancelToken;
use blankslate::exit::Exit;
use blankslate::link::{HelperLink, Recv};
use blankslate::list::{Entry, build};
use blankslate::wipe::{self, Args, Clock, Env, Format};
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::protocol::{
    BadRange, CancelTarget, ClientMsg, HelperMsg, JobId, JobOutcome, JobRequest, Method, Phase, Refusal, Report,
    Verify, VerifyOutcome,
};
use blankslate_core::{Error, SystemSnapshot};

pub struct FixturePlatform(pub SystemSnapshot);

impl Platform for FixturePlatform {
    fn snapshot(&self) -> blankslate_core::Result<SystemSnapshot> {
        Ok(self.0.clone())
    }
    fn watch(&self, _tx: std::sync::mpsc::Sender<PlatformEvent>) -> blankslate_core::Result<WatchHandle> {
        Err(Error::Monitor("fixture".into()))
    }
    fn unmount(&self, _: &blankslate_core::Device) -> blankslate_core::Result<Vec<String>> {
        Err(Error::Io("wipe tests unmount nothing".into()))
    }
}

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
                for (i, j) in jobs.iter().enumerate() {
                    match self.behaviours.get(i) {
                        Some(B::Refuse(r)) => self.queue.push_back(Ok(HelperMsg::refused(j.job_id, r.clone()))),
                        _ => self.queue.push_back(Ok(HelperMsg::accepted(j.job_id))),
                    }
                }
            }
            ClientMsg::Start { .. } => self.start(),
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
                B::Hang | B::Refuse(_) | B::RefuseAtStart(_) => {}
            }
        }
    }
}

impl HelperLink for ScriptLink {
    fn send(&mut self, msg: &ClientMsg) -> Result<(), Error> {
        self.sent.borrow_mut().push(msg.clone());
        self.respond(msg);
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

pub struct Out {
    pub exit: Exit,
    pub stdout: String,
    pub stderr: String,
    pub sent: Vec<ClientMsg>,
    pub spawned: usize,
    pub history: Vec<serde_json::Value>,
}

pub struct Case {
    pub snapshot: SystemSnapshot,
    pub args: Args,
    pub link: Option<ScriptLink>,
    pub interactive: bool,
    pub out_tty: bool,
    pub input: String,
    pub cancel: CancelToken,
    pub clock: FakeClock,
    pub grace: u64,
    /// Trip the cancel token as the helper is spawned: a Ctrl-C while waiting for `Ready`.
    pub trip_on_spawn: bool,
}

pub fn args(devices: &[String]) -> Args {
    Args {
        devices: devices.to_vec(),
        method: Method::Zero,
        verify: Some(Verify::Full),
        format: Format::None,
        label: None,
        dry_run: false,
        yes: true,
        confirm: vec![],
        ack_large: vec![],
        json: false,
    }
}

impl Case {
    pub fn new(snapshot: SystemSnapshot, args: Args, link: ScriptLink) -> Self {
        Self {
            snapshot,
            args,
            link: Some(link),
            interactive: false,
            out_tty: false,
            input: String::new(),
            cancel: CancelToken::new(),
            clock: FakeClock::new(),
            grace: 5,
            trip_on_spawn: false,
        }
    }

    pub fn run(mut self) -> Out {
        let dir = std::env::temp_dir().join(format!(
            "bs-wipe-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let history = dir.join("blankslate/history.jsonl");
        let sent = self.link.as_ref().map(|l| l.sent.clone()).unwrap_or_default();
        let link = RefCell::new(self.link.take());
        let spawned = Cell::new(0usize);
        let platform = FixturePlatform(self.snapshot.clone());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut input = Cursor::new(self.input.clone().into_bytes());
        let spawn = || {
            spawned.set(spawned.get() + 1);
            if self.trip_on_spawn {
                self.cancel.trip();
            }
            let l = link.borrow_mut().take().expect("spawned once");
            Ok(Box::new(l) as Box<dyn HelperLink>)
        };
        let exit = {
            let mut env = Env {
                platform: &platform,
                spawn: &spawn,
                cancel: &self.cancel,
                clock: &self.clock,
                input: &mut input,
                out: &mut out,
                err: &mut err,
                interactive: self.interactive,
                out_tty: self.out_tty,
                history: Some(history.clone()),
                hostname: "testhost".into(),
                grace_secs: self.grace,
            };
            wipe::run(&mut env, &self.args)
        };
        let lines = std::fs::read_to_string(&history).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        Out {
            exit,
            stdout: String::from_utf8(out).unwrap(),
            stderr: String::from_utf8(err).unwrap(),
            sent: sent.borrow().clone(),
            spawned: spawned.get(),
            history: lines.lines().map(|l| serde_json::from_str(l).unwrap()).collect(),
        }
    }
}

static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The entries of a fixture, as the CLI lists them (removable first).
pub fn entries(snapshot: &SystemSnapshot) -> Vec<Entry> {
    let l = build(snapshot);
    l.removable.into_iter().chain(l.protected).collect()
}

pub fn suffix(tag: &str) -> String {
    blankslate::confirm::suffix(tag)
}
