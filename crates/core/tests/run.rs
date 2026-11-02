//! The run driver (PRD §5.3, §5.4, §7, §8) against a scripted helper: cancel one job in the grace period and mid-wipe,
//! helper errors, `NotAuthorised` at open, a history line for every job, and two batches on one session. No terminal,
//! no signal, no `/dev`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use blankslate_core::history::Outcome;
use blankslate_core::jobs::{Plan, plan};
use blankslate_core::protocol::{CancelTarget, ClientMsg, JobId, Method, Refusal, Verify};
use blankslate_core::run::{
    BatchEnd, CancelToken, Cause, End, HelperLink, HistoryCfg, OpenError, RunCtx, RunEvent, Session, Sink, fail_batch,
};
use blankslate_core::{Error, Verdict, classify, discover};
use common::script::{B, FakeClock, PlannedCancel, ScriptLink};

static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A plan of `n` jobs over the wipeable devices of the two-stick fixture (reused round the list if `n` is more than
/// two: the driver does not look at fingerprints), numbered from 1.
fn plan_of(n: usize) -> Plan {
    let snap = common::load("serialless-sticks-one-path");
    let devices: Vec<_> = discover(&snap)
        .into_iter()
        .map(|d| {
            let v = classify(&snap, &d);
            (d, v)
        })
        .filter(|(_, v)| matches!(v, Verdict::Wipeable { .. }))
        .collect();
    assert!(!devices.is_empty(), "the fixture has wipeable devices");
    let pairs: Vec<_> = (0..n)
        .map(|i| &devices[i % devices.len()])
        .map(|(d, v)| (d, v))
        .collect();
    plan(&pairs, Method::Zero, Verify::Full).unwrap()
}

#[derive(Default)]
struct Rec {
    events: Vec<RunEvent>,
}

impl Sink for Rec {
    fn event(&mut self, e: &RunEvent) {
        self.events.push(e.clone());
    }
}

struct Bench {
    dir: std::path::PathBuf,
    clock: FakeClock,
    cancel: CancelToken,
    rec: Rec,
    grace: u64,
}

impl Bench {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bs-core-run-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self {
            dir,
            clock: FakeClock::new(),
            cancel: CancelToken::new(),
            rec: Rec::default(),
            grace: 2,
        }
    }

    fn ctx(&mut self) -> RunCtx<'_> {
        RunCtx {
            clock: &self.clock,
            cancel: &self.cancel,
            sink: &mut self.rec,
            history: HistoryCfg {
                path: Some(self.dir.join("blankslate/history.jsonl")),
                hostname: "testhost".into(),
                app_version: "0.0.0-test".into(),
            },
            grace_secs: self.grace,
        }
    }

    fn history(&self) -> Vec<serde_json::Value> {
        let text = std::fs::read_to_string(self.dir.join("blankslate/history.jsonl")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn open(&self, link: ScriptLink) -> Result<Session, OpenError> {
        let cell = RefCell::new(Some(link));
        let spawn = || Ok(Box::new(cell.borrow_mut().take().expect("spawned once")) as Box<dyn HelperLink>);
        Session::open(&spawn, "core-test", &self.cancel)
    }

    /// One batch on a fresh session, then close it.
    fn run(&mut self, p: &Plan, link: ScriptLink) -> BatchEnd {
        let mut session = self.open(link).expect("the script says ready");
        let end = session.run_batch(p, &mut self.ctx());
        session.close();
        end
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn kinds(sent: &[ClientMsg]) -> Vec<String> {
    sent.iter()
        .map(|m| match m {
            ClientMsg::Hello { .. } => "hello".into(),
            ClientMsg::Plan { .. } => "plan".into(),
            ClientMsg::Start { .. } => "start".into(),
            ClientMsg::Bye { .. } => "bye".into(),
            ClientMsg::Cancel { target, .. } => match target {
                CancelTarget::All => "cancel(all)".into(),
                CancelTarget::Job(id) => format!("cancel(job {id})"),
            },
        })
        .collect()
}

fn outcomes(end: &BatchEnd) -> Vec<Outcome> {
    end.jobs.iter().map(|j| j.fin.outcome).collect()
}

fn notices(b: &Bench) -> Vec<String> {
    b.rec
        .events
        .iter()
        .filter_map(|e| match e {
            RunEvent::Notice(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// Which job a `Finished` event is for, in event order.
fn finished_order(b: &Bench) -> Vec<JobId> {
    b.rec
        .events
        .iter()
        .filter_map(|e| match e {
            RunEvent::Finished { job_id, .. } => Some(*job_id),
            _ => None,
        })
        .collect()
}

/// A cancel of job 1 once the grace period is `n` ticks in.
fn cancel_job_at_sleep(b: &Bench, n: u64, id: JobId) {
    let token = b.cancel.clone();
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |slept| {
        if slept == n {
            token.cancel_job(id);
        }
    }));
}

#[test]
fn a_clean_batch_finishes_every_job_and_leaves_the_bye_to_close() {
    let mut b = Bench::new();
    let link = ScriptLink::new(vec![B::Done, B::Done]);
    let sent = link.sent.clone();
    let end = b.run(&plan_of(2), link);
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(&end), [Outcome::Completed, Outcome::Completed]);
    assert!(end.jobs.iter().all(|j| j.fin.cause == Cause::Ok));
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "start", "bye"]);
    assert_eq!(b.history().len(), 2);
    assert_eq!(b.history()[0]["app_version"], "0.0.0-test");
    assert_eq!(b.history()[0]["hostname"], "testhost");
}

#[test]
fn one_job_cancelled_in_the_grace_period_is_cancelled_after_start_and_the_other_completes() {
    let mut b = Bench::new();
    cancel_job_at_sleep(&b, 3, 1);
    let link = ScriptLink::new(vec![B::Hang, B::Done]);
    let sent = link.sent.clone();
    let end = b.run(&plan_of(2), link);
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Completed]);
    // The helper rejects Cancel while only planned, so it goes out right after Start, once.
    assert_eq!(
        kinds(&sent.borrow()),
        ["hello", "plan", "start", "cancel(job 1)", "bye"]
    );
    assert!(
        b.rec
            .events
            .iter()
            .any(|e| matches!(e, RunEvent::JobCancelRequested { job_id: 1 }))
    );
    // The history line is the helper's answer (it had written bytes), not a made-up zero.
    let h = b.history();
    let cancelled = h.iter().find(|l| l["outcome"] == "cancelled").unwrap();
    assert_eq!(cancelled["bytes_written"], 5);
    assert_eq!(h.len(), 2);
}

#[test]
fn one_job_cancelled_mid_wipe_gets_one_cancel_job_and_the_other_completes() {
    let mut b = Bench::new();
    let mut link = ScriptLink::new(vec![B::Hang, B::Done]);
    let token = b.cancel.clone();
    let mut seen = false;
    link.on_recv = Some(Box::new(move |m| {
        if !seen && matches!(m, blankslate_core::protocol::HelperMsg::Progress { job_id: 1, .. }) {
            seen = true;
            token.cancel_job(1);
            token.cancel_job(1);
        }
    }));
    let sent = link.sent.clone();
    let end = b.run(&plan_of(2), link);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Completed]);
    assert_eq!(
        kinds(&sent.borrow()),
        ["hello", "plan", "start", "cancel(job 1)", "bye"],
        "one Cancel(Job), never Cancel(All)"
    );
    assert!(!b.cancel.is_set());
}

#[test]
fn every_job_cancelled_in_the_grace_period_is_a_whole_batch_cancel_that_ends_the_session() {
    let mut b = Bench::new();
    cancel_job_at_sleep(&b, 2, 1);
    let token = b.cancel.clone();
    let prev = b.clock.on_sleep.borrow_mut().take().unwrap();
    let mut prev = prev;
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        prev(n);
        if n == 4 {
            token.cancel_job(2);
        }
    }));
    let link = ScriptLink::new(vec![B::Hang, B::Hang]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap();
    let end = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Cancelled]);
    assert_eq!(end.jobs[0].fin.reason.as_deref(), Some("cancelled in the grace period"));
    assert!(b.history().iter().all(|l| l["bytes_written"] == 0));
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "bye"]);
    // The session is over: another batch fails without touching the helper, and close adds no second Bye.
    let again = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(again.end, End::Aborted(Cause::Failed));
    session.close();
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "bye"]);
}

#[test]
fn every_job_cancelled_in_the_grace_period_keeps_a_reusable_session_ready_for_the_next_batch() {
    let mut b = Bench::new();
    cancel_job_at_sleep(&b, 2, 1);
    let token = b.cancel.clone();
    let prev = b.clock.on_sleep.borrow_mut().take().unwrap();
    let mut prev = prev;
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        prev(n);
        if n == 4 {
            token.cancel_job(2);
        }
    }));
    let link = ScriptLink::new(vec![B::Done, B::Done]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap().reusable();
    let end = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Cancelled]);
    assert_eq!(end.jobs[0].fin.reason.as_deref(), Some("cancelled in the grace period"));
    assert!(b.history().iter().all(|l| l["bytes_written"] == 0));
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "cancel(all)"]);
    // The session is still open: the next batch runs on it, and close says the one Bye.
    b.clock.on_sleep.borrow_mut().take();
    let again = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(outcomes(&again), [Outcome::Completed, Outcome::Completed]);
    session.close();
    let k = kinds(&sent.borrow());
    assert_eq!(&k[..4], ["hello", "plan", "cancel(all)", "plan"]);
    assert_eq!(k.iter().filter(|m| *m == "bye").count(), 1);
    assert_eq!(k.last().map(String::as_str), Some("bye"));
}

#[test]
fn a_reusable_session_stays_ready_when_the_token_cancels_the_grace_period() {
    let mut b = Bench::new();
    let token = b.cancel.clone();
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        if n == 5 {
            token.trip();
        }
    }));
    let link = ScriptLink::new(vec![B::Done, B::Done]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap().reusable();
    let end = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Cancelled]);
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "cancel(all)"]);
    assert!(b.rec.events.iter().any(|e| matches!(e, RunEvent::GraceCancelled)));
    session.close();
    assert_eq!(kinds(&sent.borrow()).last().map(String::as_str), Some("bye"));
}

/// A reusable session, the token tripped in the grace period, and a helper that misbehaves when told `Cancel(All)`.
fn broken_by_grace_cancel(
    tweak: impl FnOnce(&mut ScriptLink),
) -> (Bench, BatchEnd, Session, Rc<RefCell<Vec<ClientMsg>>>) {
    let mut b = Bench::new();
    let token = b.cancel.clone();
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        if n == 5 {
            token.trip();
        }
    }));
    let mut link = ScriptLink::new(vec![B::Done, B::Done]);
    tweak(&mut link);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap().reusable();
    let end = session.run_batch(&plan_of(2), &mut b.ctx());
    (b, end, session, sent)
}

fn assert_cancelled_and_broken(
    b: &mut Bench,
    end: &BatchEnd,
    mut session: Session,
    sent: &Rc<RefCell<Vec<ClientMsg>>>,
    notice: &str,
) {
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(end), [Outcome::Cancelled, Outcome::Cancelled]);
    assert!(b.history().iter().all(|l| l["bytes_written"] == 0));
    assert_eq!(b.history().len(), 2);
    assert!(
        b.rec
            .events
            .iter()
            .any(|e| matches!(e, RunEvent::Notice(n) if n.contains(notice))),
        "a notice mentioning {notice:?}"
    );
    let again = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(again.end, End::Aborted(Cause::Failed));
    session.close();
    assert_eq!(
        kinds(&sent.borrow()).last().map(String::as_str),
        Some("bye"),
        "close still says Bye"
    );
}

#[test]
fn a_reusable_session_whose_helper_exits_on_the_grace_cancel_is_broken() {
    let (mut b, end, session, sent) = broken_by_grace_cancel(|l| l.planned_cancel = PlannedCancel::Close);
    assert_cancelled_and_broken(&mut b, &end, session, &sent, "exited");
}

#[test]
fn a_reusable_session_whose_helper_stays_silent_after_the_grace_cancel_gives_up_and_is_broken() {
    let (mut b, end, session, sent) = broken_by_grace_cancel(|l| l.planned_cancel = PlannedCancel::Silent);
    assert_cancelled_and_broken(&mut b, &end, session, &sent, "did not answer");
}

#[test]
fn a_reusable_session_whose_helper_reports_an_error_on_the_grace_cancel_is_broken() {
    let (mut b, end, session, sent) = broken_by_grace_cancel(|l| l.planned_cancel = PlannedCancel::Error);
    assert_cancelled_and_broken(&mut b, &end, session, &sent, "boom");
}

#[test]
fn a_reusable_session_whose_read_fails_after_the_grace_cancel_is_broken() {
    let (mut b, end, session, sent) = broken_by_grace_cancel(|l| l.planned_cancel = PlannedCancel::ReadFails);
    assert_cancelled_and_broken(&mut b, &end, session, &sent, "");
}

#[test]
fn a_reusable_session_whose_grace_cancel_cannot_be_sent_is_broken() {
    let (mut b, end, session, sent) = broken_by_grace_cancel(|l| l.fail_cancel_send = true);
    assert_cancelled_and_broken(&mut b, &end, session, &sent, "went away");
}

#[test]
fn a_reusable_session_cancels_the_accepted_jobs_of_a_partly_refused_batch_and_stays_ready() {
    let mut b = Bench::new();
    let token = b.cancel.clone();
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        if n == 5 {
            token.trip();
        }
    }));
    let link = ScriptLink::new(vec![B::Refuse(Refusal::NoSuchDevice), B::Done]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap().reusable();
    let end = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(end.end, End::Summary);
    assert_ne!(
        outcomes(&end)[0],
        Outcome::Cancelled,
        "the refused job keeps its refusal"
    );
    assert_eq!(outcomes(&end)[1], Outcome::Cancelled);
    assert_eq!(b.history().len(), 2);
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "cancel(all)"]);
    session.close();
    assert_eq!(kinds(&sent.borrow()).last().map(String::as_str), Some("bye"));
}

#[test]
fn cancelling_everything_in_the_grace_period_writes_nothing() {
    let mut b = Bench::new();
    let token = b.cancel.clone();
    *b.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        if n == 5 {
            token.trip();
        }
    }));
    let link = ScriptLink::new(vec![B::Done, B::Done]);
    let sent = link.sent.clone();
    let end = b.run(&plan_of(2), link);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Cancelled]);
    assert_eq!(kinds(&sent.borrow()), ["hello", "plan", "bye"]);
    assert!(b.rec.events.iter().any(|e| matches!(e, RunEvent::GraceCancelled)));
}

#[test]
fn a_job_cancelled_in_grace_stays_cancelled_if_the_helper_dies_before_answering() {
    let mut b = Bench::new();
    cancel_job_at_sleep(&b, 3, 1);
    let link = ScriptLink::new(vec![B::Die, B::Done]);
    let end = b.run(&plan_of(2), link);
    assert_eq!(end.end, End::Summary);
    assert_eq!(outcomes(&end), [Outcome::Cancelled, Outcome::Failed]);
    assert_eq!(end.jobs[0].fin.reason.as_deref(), Some("cancelled in the grace period"));
    assert_eq!(end.jobs[1].fin.cause, Cause::Failed);
}

#[test]
fn a_helper_that_dies_mid_wipe_fails_the_open_jobs_and_close_still_says_bye() {
    let mut b = Bench::new();
    let link = ScriptLink::new(vec![B::Done, B::Die]);
    let sent = link.sent.clone();
    let end = b.run(&plan_of(2), link);
    assert_eq!(end.end, End::Summary);
    assert!(
        end.jobs
            .iter()
            .all(|j| j.fin.outcome == Outcome::Failed && j.fin.cause == Cause::Failed)
    );
    assert_eq!(notices(&b), ["the helper exited before every job finished"]);
    assert_eq!(kinds(&sent.borrow()).last().map(String::as_str), Some("bye"));
    assert_eq!(b.history().len(), 2);
}

#[test]
fn a_helper_error_mid_wipe_is_a_discovery_failure_for_the_open_jobs() {
    let mut b = Bench::new();
    let link = ScriptLink::new(vec![B::HelperError("boom".into()), B::Done]);
    let end = b.run(&plan_of(2), link);
    assert_eq!(end.end, End::Summary);
    assert_eq!(notices(&b), ["the helper reported: boom"]);
    assert!(end.jobs.iter().all(|j| j.fin.cause == Cause::Discovery));
    assert_eq!(
        end.jobs[0].fin.reason.as_deref(),
        Some("the helper stopped before the job finished")
    );
}

#[test]
fn not_authorised_at_open_is_an_error_and_fail_batch_records_every_job_notice_first() {
    let mut b = Bench::new();
    let Err(err) = b.open(ScriptLink::failing(Error::NotAuthorised)) else {
        panic!("the helper could not be authorised");
    };
    assert!(err.is_not_authorised());
    let p = plan_of(2);
    let end = fail_batch(&p, &err, &mut b.ctx());
    assert_eq!(end.end, End::Aborted(Cause::NotAuthorised));
    assert_eq!(outcomes(&end), [Outcome::Failed, Outcome::Failed]);
    assert_eq!(b.history().len(), 2);
    // abort order: the notice, then each job's end.
    assert!(matches!(b.rec.events[0], RunEvent::Notice(_)));
    assert_eq!(finished_order(&b), [1, 2]);
}

#[test]
fn a_helper_that_cannot_be_spawned_settles_the_jobs_and_then_warns() {
    let mut b = Bench::new();
    let spawn = || Err(Error::Io("no pkexec".into()));
    let Err(err) = Session::open(&spawn, "core-test", &b.cancel) else {
        panic!("no helper");
    };
    let p = plan_of(2);
    let end = fail_batch(&p, &err, &mut b.ctx());
    assert_eq!(end.end, End::Aborted(Cause::Discovery));
    let last = b.rec.events.last().unwrap();
    assert!(
        matches!(last, RunEvent::Notice(_)),
        "spawn failures warn after settling"
    );
    assert_eq!(b.history().len(), 2);
}

#[test]
fn a_cancel_before_the_helper_starts_spawns_nothing() {
    let mut b = Bench::new();
    b.cancel.trip();
    let spawned = std::cell::Cell::new(false);
    let spawn = || {
        spawned.set(true);
        Err(Error::Io("must not spawn".into()))
    };
    let Err(err) = Session::open(&spawn, "core-test", &b.cancel) else {
        panic!("cancelled");
    };
    assert!(!spawned.get());
    let end = fail_batch(&plan_of(1), &err, &mut b.ctx());
    assert_eq!(end.end, End::Summary);
    assert_eq!(end.jobs[0].fin.outcome, Outcome::Cancelled);
}

#[test]
fn history_has_a_line_for_every_job_refused_ones_included() {
    let mut b = Bench::new();
    let link = ScriptLink::new(vec![
        B::Refuse(Refusal::NoSuchDevice),
        B::RefuseAtStart(Refusal::Duplicate),
        B::Done,
    ]);
    let end = b.run(&plan_of(3), link);
    assert_eq!(end.end, End::Summary);
    assert_eq!(
        outcomes(&end),
        [Outcome::RefusedByHelper, Outcome::RefusedByHelper, Outcome::Completed]
    );
    assert_eq!(end.jobs[0].fin.cause, Cause::Refused);
    assert_eq!(b.history().len(), 3);
    // A refusal is announced before the job ends.
    let first_refused = b
        .rec
        .events
        .iter()
        .position(|e| matches!(e, RunEvent::Refused { job_id: 1, .. }))
        .unwrap();
    let first_finished = b
        .rec
        .events
        .iter()
        .position(|e| matches!(e, RunEvent::Finished { job_id: 1, .. }))
        .unwrap();
    assert!(first_refused < first_finished);
}

#[test]
fn two_batches_on_one_session_and_a_late_job_cancel_never_reaches_the_next_batch() {
    let mut b = Bench::new();
    let link = ScriptLink::new(vec![B::Done, B::Done]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap();
    let p = plan_of(2);
    let first = session.run_batch(&p, &mut b.ctx());
    assert_eq!(outcomes(&first), [Outcome::Completed, Outcome::Completed]);
    // Job 1 of batch 1 is long over; the same id means a different device in batch 2.
    b.cancel.cancel_job(1);
    let second = session.run_batch(&p, &mut b.ctx());
    assert_eq!(outcomes(&second), [Outcome::Completed, Outcome::Completed]);
    session.close();
    assert_eq!(
        kinds(&sent.borrow()),
        ["hello", "plan", "start", "plan", "start", "bye"],
        "one Bye, from close"
    );
    assert_eq!(b.history().len(), 4);
}

#[test]
fn a_batch_the_helper_refuses_whole_sends_no_start_and_the_next_batch_runs_on_the_same_session() {
    let mut b = Bench::new();
    // Job 0 is refused at Plan in every batch; job 1 (only in the second batch) is wiped.
    let link = ScriptLink::new(vec![B::Refuse(Refusal::NoSuchDevice), B::Done]);
    let sent = link.sent.clone();
    let mut session = b.open(link).unwrap();
    let first = session.run_batch(&plan_of(1), &mut b.ctx());
    assert_eq!(outcomes(&first), [Outcome::RefusedByHelper]);
    let second = session.run_batch(&plan_of(2), &mut b.ctx());
    assert_eq!(outcomes(&second), [Outcome::RefusedByHelper, Outcome::Completed]);
    session.close();
    assert_eq!(
        kinds(&sent.borrow()),
        ["hello", "plan", "plan", "start", "bye"],
        "no Start for a batch with nothing accepted, and the session lives on"
    );
}

#[test]
fn is_ready_and_is_broken_follow_what_happened_to_the_helper() {
    // A normal batch leaves the session ready.
    let mut b = Bench::new();
    let mut session = b.open(ScriptLink::new(vec![B::Done])).unwrap();
    assert!(session.is_ready() && !session.is_broken());
    session.run_batch(&plan_of(1), &mut b.ctx());
    assert!(session.is_ready() && !session.is_broken());
    session.close();

    // A helper that dies mid-wipe breaks it.
    let mut b = Bench::new();
    let mut session = b.open(ScriptLink::new(vec![B::Die])).unwrap();
    session.run_batch(&plan_of(1), &mut b.ctx());
    assert!(!session.is_ready() && session.is_broken());
    session.close();

    // A plain session's whole-batch grace cancel says Bye: over, but not broken.
    let mut b = Bench::new();
    b.cancel.trip();
    let token = b.cancel.clone();
    let mut session = {
        // Tripped only after the session is open (open itself refuses a tripped token).
        let fresh = CancelToken::new();
        let cell = RefCell::new(Some(ScriptLink::new(vec![B::Done])));
        let spawn = || Ok(Box::new(cell.borrow_mut().take().unwrap()) as Box<dyn HelperLink>);
        Session::open(&spawn, "core-test", &fresh).unwrap()
    };
    session.run_batch(&plan_of(1), &mut b.ctx());
    assert!(token.is_set());
    assert!(
        !session.is_ready() && !session.is_broken(),
        "a user cancel is not a broken helper"
    );
    session.close();
}

#[test]
fn a_cancel_before_the_plan_is_answered_ends_the_session_without_breaking_it() {
    let mut b = Bench::new();
    let mut session = b.open(ScriptLink::new(vec![B::Done])).unwrap();
    b.cancel.trip();
    let end = session.run_batch(&plan_of(1), &mut b.ctx());
    assert_eq!(outcomes(&end), [Outcome::Cancelled]);
    assert!(!session.is_ready());
    assert!(!session.is_broken());
}
