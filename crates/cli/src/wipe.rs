//! `blankslate wipe` (PRD §5.3, §5.4, §8): resolve, check the gate's verdicts, confirm, hand the plan to the core's run
//! driver, and render what it reports.
//!
//! Everything the command touches from outside sits in [`Env`], so the whole flow runs in tests against a scripted
//! helper with no terminal, no signal and no `/dev`. The CLI never decides what is safe: it reads the core's
//! verdicts ([`blankslate_core::jobs::admission`]) and the helper re-checks them. Asking the helper, the grace
//! period, per-job cancel and the history are the core's ([`blankslate_core::run`]); this file prompts and prints.

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::PathBuf;

use blankslate_core::history::Outcome;
use blankslate_core::jobs::{Admission, Job, Plan, PlanError, admission, plan};
use blankslate_core::platform::Platform;
use blankslate_core::protocol::{BadRange, JobId, Method, Phase, Verify, VerifyOutcome};
use blankslate_core::run::{
    BatchEnd, Cause, End, Final, HistoryCfg, RunCtx, RunEvent, Session, Sink, fail_batch, write_history,
};
use blankslate_core::{Device, Error, Verdict};
use serde_json::{Value, json};

pub use blankslate_core::run::clock::{Clock, SystemClock};
pub use blankslate_core::run::texts::FLASH_NOTE;

use crate::cancel::CancelToken;
use crate::confirm::{self, Target};
use crate::exit::Exit;
use crate::link::HelperLink;
use crate::list::{DeviceList, Entry, block, block_text, build, bytes_label, reason_text};
use crate::resolve::resolve;

pub const JSON_SCHEMA: u32 = 1;
const REDRAW_MS: u64 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    None,
    Fat32,
    Exfat,
}

#[derive(Debug, Clone)]
pub struct Args {
    pub devices: Vec<String>,
    pub method: Method,
    /// `None`: full for zero and random, sampled for the rest.
    pub verify: Option<Verify>,
    pub format: Format,
    pub label: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
    pub confirm: Vec<String>,
    pub ack_large: Vec<String>,
    pub json: bool,
}

/// Everything `wipe` reaches outside itself.
pub struct Env<'a> {
    pub platform: &'a dyn Platform,
    /// Starts the helper (`pkexec` in a release build).
    pub spawn: &'a dyn Fn() -> Result<Box<dyn HelperLink>, Error>,
    pub cancel: &'a CancelToken,
    pub clock: &'a dyn Clock,
    /// Where the confirmation answers come from.
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    /// Stdin is a terminal: ask, rather than require `--yes`.
    pub interactive: bool,
    /// Stdout is a terminal: redraw one line per device instead of printing a line per phase.
    pub out_tty: bool,
    pub history: Option<PathBuf>,
    pub hostname: String,
    pub grace_secs: u64,
}

impl Env<'_> {
    /// Prompts, the confirmation list and the countdown: stdout, except under `--json` where stdout is only events.
    fn chrome(&mut self, json: bool, s: &str) {
        let w: &mut dyn Write = if json { &mut *self.err } else { &mut *self.out };
        let _ = w.write_all(s.as_bytes());
        let _ = w.flush();
    }

    fn event(&mut self, v: &Value) {
        let _ = writeln!(self.out, "{v}");
        let _ = self.out.flush();
    }

    fn warn(&mut self, s: &str) {
        let _ = writeln!(self.err, "blankslate: {s}");
    }

    fn fail(&mut self, exit: Exit, s: &str) -> Exit {
        self.warn(s);
        exit
    }
}

/// The exit for a cause: the CLI's own vocabulary for the core's.
fn cause_exit(c: Cause) -> Exit {
    match c {
        Cause::Ok => Exit::Ok,
        Cause::Refused => Exit::Refused,
        Cause::Discovery => Exit::Discovery,
        Cause::NotAuthorised => Exit::NotAuthorised,
        Cause::Failed => Exit::Failed,
    }
}

/// The exit code of a whole run: a discovery error beats everything, `3` only when every job was refused by the
/// gate, any other failure is `1`.
fn run_exit(end: &BatchEnd) -> Exit {
    let exits: Vec<Exit> = end.jobs.iter().map(|j| cause_exit(j.fin.cause)).collect();
    if exits.contains(&Exit::Discovery) {
        Exit::Discovery
    } else if !exits.is_empty() && exits.iter().all(|e| *e == Exit::Refused) {
        Exit::Refused
    } else if exits.iter().any(|e| *e != Exit::Ok) {
        Exit::Failed
    } else {
        Exit::Ok
    }
}

fn phase_text(p: Phase) -> String {
    match p {
        Phase::Discard => "discard".into(),
        Phase::Pass { n, of } => format!("pass {n}/{of}"),
        Phase::Flush => "flush".into(),
        Phase::Verify => "verify".into(),
    }
}

#[derive(Debug, Clone, Copy)]
struct Prog {
    phase: Phase,
    done: u64,
    total: u64,
    speed: u64,
    eta: Option<u64>,
}

struct State {
    id: JobId,
    tag: String,
    fin: Option<Final>,
    prog: Option<Prog>,
    shown_phase: Option<Phase>,
    last_json_ms: u64,
}

impl State {
    fn new(job: &Job) -> Self {
        Self {
            id: job.job_id,
            tag: job.display_tag.clone(),
            fin: None,
            prog: None,
            shown_phase: None,
            last_json_ms: 0,
        }
    }

    fn line(&self) -> String {
        let tag = &self.tag;
        if let Some(f) = &self.fin {
            return match &f.reason {
                Some(r) => format!("{tag}  {} ({r})", f.outcome.text()),
                None => format!("{tag}  {}", f.outcome.text()),
            };
        }
        match self.prog {
            None => format!("{tag}  waiting"),
            Some(p) => {
                let pct = p.done.saturating_mul(100).checked_div(p.total).unwrap_or(0);
                let eta = p
                    .eta
                    .map_or_else(|| "-".into(), |s| format!("{}:{:02}", s / 60, s % 60));
                format!(
                    "{tag}  {}  {pct}%  {}/s  ETA {eta}",
                    phase_text(p.phase),
                    bytes_label(p.speed)
                )
            }
        }
    }
}

/// Turns the driver's events into the CLI's output: human lines, the redrawn block on a terminal, or `--json` events.
struct CliSink<'e, 'a> {
    env: &'e mut Env<'a>,
    states: Vec<State>,
    json: bool,
    lines_drawn: usize,
    last_draw_ms: u64,
}

impl<'e, 'a> CliSink<'e, 'a> {
    fn new(env: &'e mut Env<'a>, json: bool, jobs: &[Job]) -> Self {
        Self {
            env,
            states: jobs.iter().map(State::new).collect(),
            json,
            lines_drawn: 0,
            last_draw_ms: 0,
        }
    }

    fn index(&self, id: JobId) -> Option<usize> {
        self.states.iter().position(|s| s.id == id)
    }

    /// Erases the live block (a terminal) before a message is printed, so the next redraw starts below the message
    /// instead of moving the cursor over it.
    fn clear_block(&mut self) {
        if self.env.out_tty && !self.json && self.lines_drawn > 0 {
            let _ = write!(self.env.out, "\x1b[{}A\x1b[J", self.lines_drawn);
            let _ = self.env.out.flush();
            self.lines_drawn = 0;
        }
    }

    /// Redraws the live block (a terminal) at 4 Hz, or prints the phase changes (anything else).
    fn draw(&mut self, force: bool) {
        if self.json {
            return;
        }
        if !self.env.out_tty {
            for s in &mut self.states {
                let phase = s.prog.map(|p| p.phase);
                if s.fin.is_none() && phase.is_some() && phase != s.shown_phase {
                    s.shown_phase = phase;
                    let _ = writeln!(self.env.out, "{}", s.line());
                }
            }
            return;
        }
        let now = self.env.clock.mono_ms();
        if !force && self.lines_drawn > 0 && now.saturating_sub(self.last_draw_ms) < REDRAW_MS {
            return;
        }
        self.last_draw_ms = now;
        let mut buf = String::new();
        if self.lines_drawn > 0 {
            let _ = write!(buf, "\x1b[{}A", self.lines_drawn);
        }
        for s in &self.states {
            let _ = writeln!(buf, "\r\x1b[2K{}", s.line());
        }
        self.lines_drawn = self.states.len();
        let _ = self.env.out.write_all(buf.as_bytes());
        let _ = self.env.out.flush();
    }

    fn progress(&mut self, id: JobId, p: Prog) {
        let Some(i) = self.index(id) else { return };
        if self.states[i].fin.is_some() {
            return;
        }
        self.states[i].prog = Some(p);
        if self.json {
            let now = self.env.clock.mono_ms();
            let s = &mut self.states[i];
            if now.saturating_sub(s.last_json_ms) >= REDRAW_MS || s.last_json_ms == 0 {
                s.last_json_ms = now.max(1);
                let tag = s.tag.clone();
                self.env
                    .event(&json!({"schema": JSON_SCHEMA, "event": "progress", "job_id": id,
                    "display_tag": tag, "phase": p.phase, "bytes_done": p.done, "total": p.total,
                    "speed_bps": p.speed, "eta_s": p.eta}));
            }
        }
        self.draw(false);
    }

    /// The end of a job: the event or line, then the live block.
    fn finished(&mut self, id: JobId, fin: &Final, bytes_written: u64) {
        let Some(i) = self.index(id) else { return };
        self.states[i].fin = Some(fin.clone());
        if self.json {
            let tag = self.states[i].tag.clone();
            self.env.event(
                &json!({"schema": JSON_SCHEMA, "event": "finished", "job_id": id, "display_tag": tag,
                "outcome": fin.outcome, "reason": fin.reason,
                "bytes_written": bytes_written}),
            );
        } else if !self.env.out_tty {
            let line = self.states[i].line();
            let _ = writeln!(self.env.out, "{line}");
        }
        self.draw(true);
    }
}

impl Sink for CliSink<'_, '_> {
    fn event(&mut self, e: &RunEvent) {
        let json = self.json;
        match e {
            RunEvent::Notice(s) => self.env.warn(s),
            RunEvent::Refused {
                job_id,
                tag,
                refusal,
                reason,
            } => {
                self.clear_block();
                if json {
                    self.env
                        .event(&json!({"schema": JSON_SCHEMA, "event": "refused", "job_id": job_id,
                        "display_tag": tag, "refusal": refusal}));
                } else {
                    self.env.warn(&format!("refused by the helper: {tag}: {reason}"));
                }
            }
            RunEvent::Countdown { seconds_left: left } => {
                if json {
                    self.env
                        .event(&json!({"schema": JSON_SCHEMA, "event": "countdown", "seconds_left": left}));
                }
                let text = if self.env.out_tty || json {
                    format!("\rStarting in {left} s - Ctrl-C cancels\x1b[K")
                } else {
                    format!("Starting in {left} s - Ctrl-C cancels\n")
                };
                self.env.chrome(json, &text);
            }
            RunEvent::GraceCancelled => self.env.chrome(json, "\nCancelled before any write.\n"),
            RunEvent::GraceOver => {
                if self.env.out_tty || json {
                    self.env.chrome(json, "\r\x1b[K");
                }
            }
            RunEvent::Started => {
                if json {
                    self.env.event(&json!({"schema": JSON_SCHEMA, "event": "start"}));
                }
                self.draw(true);
            }
            RunEvent::Tick => self.draw(false),
            RunEvent::Progress {
                job_id,
                phase,
                done,
                total,
                speed,
                eta,
            } => self.progress(
                *job_id,
                Prog {
                    phase: *phase,
                    done: *done,
                    total: *total,
                    speed: *speed,
                    eta: *eta,
                },
            ),
            RunEvent::CancelRequested { count, first } => {
                self.clear_block();
                if *first {
                    self.env
                        .chrome(json, "\nCancelling every job and waiting for the devices to close...\n");
                }
                if *count > 1 {
                    self.env.chrome(
                        json,
                        "Still waiting for the devices to close; the helper has to finish first.\n",
                    );
                }
            }
            // The command line cancels everything at once; only the app cancels one job.
            RunEvent::JobCancelRequested { .. } => {}
            RunEvent::Finished {
                job_id, fin, report, ..
            } => self.finished(*job_id, fin, report.as_ref().map_or(0, |r| r.bytes_written)),
        }
    }
}

fn history_cfg(env: &Env<'_>) -> HistoryCfg {
    HistoryCfg {
        path: env.history.clone(),
        hostname: env.hostname.clone(),
        app_version: env!("CARGO_PKG_VERSION").into(),
    }
}

/// Steps 4 to 9: the helper, the grace period, the wipe and the summary.
fn session(env: &mut Env<'_>, json: bool, planned: &Plan) -> Exit {
    let (cancel, clock, spawn, grace_secs) = (env.cancel, env.clock, env.spawn, env.grace_secs);
    let history = history_cfg(env);
    let opened = Session::open(spawn, concat!("blankslate ", env!("CARGO_PKG_VERSION")), cancel);
    let mut sink = CliSink::new(env, json, &planned.jobs);
    let mut ctx = RunCtx {
        clock,
        cancel,
        sink: &mut sink,
        history,
        grace_secs,
    };
    let (end, session) = match opened {
        Ok(mut session) => (session.run_batch(planned, &mut ctx), Some(session)),
        Err(e) => (fail_batch(planned, &e, &mut ctx), None),
    };
    if let Some(session) = session {
        session.close();
    }
    finish(sink.env, json, &end)
}

/// The summary and the exit code. A run that aborted has no summary: what went wrong is already on stderr.
fn finish(env: &mut Env<'_>, json: bool, end: &BatchEnd) -> Exit {
    if let End::Aborted(cause) = end.end {
        return cause_exit(cause);
    }
    let exit = run_exit(end);
    let any_done = end.jobs.iter().any(|j| j.fin.outcome == Outcome::Completed);
    if json {
        let jobs: Vec<Value> = end
            .jobs
            .iter()
            .map(|j| {
                let r = j.report.as_ref();
                json!({"job_id": j.job.job_id, "display_tag": j.job.display_tag,
                    "outcome": j.fin.outcome, "reason": j.fin.reason,
                    "verify": r.map(|r| r.verify.clone()), "bad_ranges": r.map(|r| r.bad_ranges.clone()).unwrap_or_default(),
                    "bytes_written": r.map_or(0, |r| r.bytes_written)})
            })
            .collect();
        env.event(
            &json!({"schema": JSON_SCHEMA, "event": "summary", "exit": exit.code(), "jobs": jobs,
            "flash_note": any_done.then_some(FLASH_NOTE)}),
        );
        return exit;
    }
    let mut text = String::from("\nSummary:\n");
    for j in &end.jobs {
        let _ = write!(text, "  {}: {}", j.job.display_tag, j.fin.outcome.text());
        if let Some(r) = &j.report {
            match &r.verify {
                VerifyOutcome::Passed => text.push_str(", verified"),
                VerifyOutcome::Failed { mismatched_bytes, .. } => {
                    let _ = write!(text, ", verify found {mismatched_bytes} bytes that differ");
                }
                VerifyOutcome::Skipped => text.push_str(", not verified"),
            }
            if !r.bad_ranges.is_empty() {
                let total: u64 = r.bad_ranges.iter().map(|b: &BadRange| b.len).sum();
                let _ = write!(text, ", {} bad range(s) ({})", r.bad_ranges.len(), bytes_label(total));
            }
        }
        if let Some(reason) = &j.fin.reason {
            let _ = write!(text, " ({reason})");
        }
        let _ = writeln!(text, ", {} s", j.ended.saturating_sub(j.started).max(0));
    }
    if any_done {
        let _ = write!(text, "\n{FLASH_NOTE}\n");
    }
    env.chrome(false, &text);
    exit
}

fn name<T: serde::Serialize>(t: &T) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn entry_text(e: &Entry) -> String {
    match &e.verdict {
        Verdict::Blocked { blocks, .. } => block_text(blocks),
        Verdict::Protected { reason } => reason_text(reason),
        Verdict::Wipeable { .. } => String::new(),
    }
}

fn read_answer(env: &mut Env<'_>, json: bool, prompt: &str) -> Option<String> {
    env.chrome(json, prompt);
    let mut line = String::new();
    match env.input.read_line(&mut line) {
        Ok(n) if n > 0 => Some(line),
        _ => None,
    }
}

/// Runs `blankslate wipe` and returns the process exit.
pub fn run(env: &mut Env<'_>, args: &Args) -> Exit {
    let json = args.json;
    if args.format != Format::None || args.label.is_some() {
        return env.fail(
            Exit::Usage,
            "--format and --label arrive with the post-wipe format (M2)",
        );
    }
    let method = args.method;
    let verify = args.verify.unwrap_or(match method {
        Method::Zero | Method::Random => Verify::Full,
        _ => Verify::Sampled,
    });

    // 1. Resolve, snapshot, classify.
    let snapshot = match env.platform.snapshot() {
        Ok(s) => s,
        Err(e) => return env.fail(Exit::Discovery, &e.to_string()),
    };
    let list = build(&snapshot);
    let picked = match select(env, &list, args, method, verify) {
        Ok(p) => p,
        Err(exit) => return exit,
    };

    let pairs: Vec<(&Device, &Verdict)> = picked.iter().map(|e| (&e.device, &e.verdict)).collect();
    let planned = match plan(&pairs, method, verify) {
        Ok(p) => p,
        Err(e @ PlanError::DiscardUnsupported { .. }) => return env.fail(Exit::Usage, &e.to_string()),
        Err(e @ PlanError::NotAdmitted { .. }) => return env.fail(Exit::Refused, &e.to_string()),
    };

    // 2. The confirmation list and the confirmation.
    let targets: Vec<Target> = planned
        .jobs
        .iter()
        .map(|j| Target {
            tag: j.display_tag.clone(),
            large: j.large,
        })
        .collect();
    let mut shown = format!(
        "About to erase {} device(s) - method {}, verify {}:\n\n",
        targets.len(),
        name(&method),
        name(&verify)
    );
    for e in &picked {
        shown.push_str(&block(e));
        shown.push('\n');
    }
    env.chrome(json, &shown);

    if let Some(exit) = confirmation(env, args, &targets) {
        return exit;
    }

    if json {
        let jobs: Vec<Value> = planned
            .jobs
            .iter()
            .map(|j| {
                json!({"job_id": j.job_id, "display_tag": j.display_tag, "capacity_bytes": j.fingerprint.capacity_bytes,
                "large": j.large})
            })
            .collect();
        env.event(
            &json!({"schema": JSON_SCHEMA, "event": "plan", "dry_run": args.dry_run, "method": method,
            "verify": verify, "jobs": jobs}),
        );
    }

    // 3. A dry run stops here.
    if args.dry_run {
        env.chrome(json, "Dry run: nothing was written.\n");
        return Exit::Ok;
    }

    session(env, json, &planned)
}

/// Resolves the arguments to devices and refuses (exit 3, recorded) any the gate does not admit.
fn select<'l>(
    env: &mut Env<'_>,
    list: &'l DeviceList,
    args: &Args,
    method: Method,
    verify: Verify,
) -> Result<Vec<&'l Entry>, Exit> {
    let mut picked: Vec<&Entry> = Vec::new();
    for q in &args.devices {
        let entry = match resolve(list, q) {
            Ok(e) => e,
            Err(e) => return Err(env.fail(Exit::Usage, &e.to_string())),
        };
        if let Some(prev) = picked
            .iter()
            .find(|p| p.device.fingerprint.sysfs_path == entry.device.fingerprint.sysfs_path)
        {
            let msg = format!("\"{q}\" is {}, which is already selected", prev.device.display_tag);
            return Err(env.fail(Exit::Usage, &msg));
        }
        picked.push(entry);
    }

    let refused: Vec<usize> = (0..picked.len())
        .filter(|i| admission(&picked[*i].verdict) == Admission::Refused)
        .collect();
    if !refused.is_empty() {
        let now = env.clock.unix_secs();
        for i in refused {
            let e = picked[i];
            let text = entry_text(e);
            env.warn(&format!("refused: {}: {text}", e.device.display_tag));
            if args.json {
                env.event(&json!({"schema": JSON_SCHEMA, "event": "refused", "stage": "gate",
                    "display_tag": e.device.display_tag, "reason": text}));
            }
            if !args.dry_run {
                let job = job_for(&e.device, i, method, verify);
                let fin = Final::new(Outcome::RefusedBeforeHelper, Cause::Refused, Some(text));
                if let Err(notice) = write_history(&history_cfg(env), &job, now, now, &fin, None) {
                    env.warn(&notice);
                }
            }
        }
        return Err(Exit::Refused);
    }
    Ok(picked)
}

/// The confirmation of PRD §5.3. `Some(exit)` means it failed and nothing starts.
fn confirmation(env: &mut Env<'_>, args: &Args, targets: &[Target]) -> Option<Exit> {
    let json = args.json;
    let usage = |env: &mut Env<'_>, m: &str| Some(env.fail(Exit::Usage, m));
    if args.yes || !env.interactive {
        if !args.yes {
            return usage(
                env,
                "not interactive: pass --yes and a --confirm <tag-suffix> for each device",
            );
        }
        return match confirm::check_flags(targets, &args.confirm, &args.ack_large) {
            Ok(()) => None,
            Err(e) => usage(env, &e.to_string()),
        };
    }
    if !args.confirm.is_empty() || !args.ack_large.is_empty() {
        return usage(env, "--confirm and --ack-large need --yes");
    }
    let n = targets.len();
    let prompt = if n == 1 {
        "Type 1, or the last 4 characters of the tag, to erase it: ".to_string()
    } else {
        format!("Type {n} to erase these {n} devices: ")
    };
    if !read_answer(env, json, &prompt).is_some_and(|a| confirm::check_answer(targets, &a)) {
        return usage(env, "the confirmation does not match; nothing was written");
    }
    for t in targets.iter().filter(|t| t.large) {
        let p = format!(
            "{} is larger than a typical stick - it may be an external drive. Type large to continue: ",
            t.tag
        );
        if !read_answer(env, json, &p).is_some_and(|a| confirm::check_large_answer(&a)) {
            return usage(
                env,
                "the large-device acknowledgement does not match; nothing was written",
            );
        }
    }
    None
}

fn job_for(d: &Device, i: usize, method: Method, verify: Verify) -> Job {
    Job {
        job_id: JobId::try_from(i + 1).unwrap_or(JobId::MAX),
        display_tag: d.display_tag.clone(),
        fingerprint: d.fingerprint.clone(),
        method,
        verify,
        large: false,
    }
}
