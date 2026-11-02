//! `blankslate wipe` (PRD §5.3, §5.4, §8): resolve, check the gate's verdicts, confirm, ask the helper, count down,
//! start, show progress, record every job, summarise.
//!
//! Everything the command touches from outside sits in [`Env`], so the whole flow runs in tests against a scripted
//! helper with no terminal, no signal and no `/dev`. The CLI never decides what is safe: it reads the core's
//! verdicts ([`blankslate_core::jobs::admission`]) and the helper re-checks them.

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use blankslate_core::history::{self, Outcome, Record};
use blankslate_core::jobs::{Admission, Job, Plan, PlanError, admission, plan};
use blankslate_core::platform::Platform;
use blankslate_core::protocol::{
    BadRange, CancelTarget, ClientMsg, HelperMsg, JobId, JobOutcome, Method, Phase, Refusal, Report, Verify,
    VerifyOutcome,
};
use blankslate_core::{Device, Error, Verdict};
use serde_json::{Value, json};

use crate::cancel::CancelToken;
use crate::confirm::{self, Target};
use crate::exit::Exit;
use crate::link::{HelperLink, Recv};
use crate::list::{DeviceList, Entry, block, block_text, build, bytes_label, reason_text};
use crate::resolve::resolve;

/// PRD §6.3, printed after a completed wipe and carried in the `--json` summary.
pub const FLASH_NOTE: &str = "Overwriting a USB stick or SD card erases everything the device lets the computer address, but flash controllers keep spare and remapped blocks that no overwrite can reach. A verified full overwrite is the accepted standard for most uses (NIST SP 800-88 Clear). For media that held secrets that must never be recovered, physically destroy the device.";

/// What `wipe --help` says about the methods, including the honest note on flash (PRD §6.1, §6.3).
pub const METHOD_HELP: &str = "Methods:\n  zero       one pass of zeros (default; NIST SP 800-88 Clear for flash)\n  random     one pass of random data\n  quick      clears the first and last 64 MiB (partition tables and signatures); not a secure erase\n  multipass  three passes (random, random, zero); adds nothing on flash and wears it\n  discard    hardware discard (secure erase where the device has it), then the quick pass; only for devices that advertise it (see show)\n\nOverwriting flash erases everything the device lets the computer address, but spare and remapped blocks are out of reach. For secrets that must never be recovered, destroy the device.";

pub const JSON_SCHEMA: u32 = 1;
const TICK: Duration = Duration::from_millis(50);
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

pub trait Clock {
    fn sleep(&self, d: Duration);
    /// Milliseconds on a monotonic clock.
    fn mono_ms(&self) -> u64;
    fn unix_secs(&self) -> i64;
}

pub struct SystemClock(std::time::Instant);

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
    fn mono_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    fn unix_secs(&self) -> i64 {
        history::now_secs()
    }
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

/// How one job ended, in the three vocabularies.
#[derive(Debug, Clone)]
struct Final {
    outcome: Outcome,
    exit: Exit,
    reason: Option<String>,
}

fn final_of(result: &JobOutcome) -> (Final, &Report) {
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
    let exit = if outcome == Outcome::Completed {
        Exit::Ok
    } else {
        Exit::Failed
    };
    (Final { outcome, exit, reason }, report)
}

fn final_of_refusal(r: &Refusal) -> Final {
    let (outcome, exit, reason) = match r {
        Refusal::SnapshotFailed { message } => (Outcome::RefusedByHelper, Exit::Discovery, message.clone()),
        Refusal::OpenFailed { message } => (Outcome::Failed, Exit::Failed, message.clone()),
        Refusal::NoSuchDevice => (Outcome::RefusedByHelper, Exit::Refused, "no such device".into()),
        Refusal::FingerprintDiffers { field } => (
            Outcome::RefusedByHelper,
            Exit::Refused,
            format!("the device changed ({field} differs)"),
        ),
        Refusal::NotWipeable { verdict } => (Outcome::RefusedByHelper, Exit::Refused, verdict_text(verdict)),
        Refusal::Duplicate => (Outcome::RefusedByHelper, Exit::Refused, "listed twice".into()),
        Refusal::DiscardUnsupported => (
            Outcome::RefusedByHelper,
            Exit::Refused,
            "the device does not support discard".into(),
        ),
        Refusal::Ambiguous => (
            Outcome::RefusedByHelper,
            Exit::Refused,
            "more than one device looks like it".into(),
        ),
    };
    Final {
        outcome,
        exit,
        reason: Some(reason),
    }
}

fn verdict_text(v: &Verdict) -> String {
    match v {
        Verdict::Wipeable { .. } => "wipeable".into(),
        Verdict::Blocked { blocks, .. } => block_text(blocks),
        Verdict::Protected { reason } => reason_text(reason),
    }
}

/// The exit code of a whole run: a discovery error beats everything, `3` only when every job was refused by the
/// gate, any other failure is `1`.
fn run_exit(finals: &[Final]) -> Exit {
    if finals.iter().any(|f| f.exit == Exit::Discovery) {
        Exit::Discovery
    } else if !finals.is_empty() && finals.iter().all(|f| f.exit == Exit::Refused) {
        Exit::Refused
    } else if finals.iter().any(|f| f.exit != Exit::Ok) {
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
    job: Job,
    started: i64,
    ended: i64,
    fin: Option<Final>,
    report: Option<Report>,
    prog: Option<Prog>,
    shown_phase: Option<Phase>,
    last_json_ms: u64,
}

impl State {
    fn new(job: Job) -> Self {
        Self {
            job,
            started: 0,
            ended: 0,
            fin: None,
            report: None,
            prog: None,
            shown_phase: None,
            last_json_ms: 0,
        }
    }

    fn line(&self) -> String {
        let tag = &self.job.display_tag;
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

struct Run {
    states: Vec<State>,
    json: bool,
    lines_drawn: usize,
    last_draw_ms: u64,
}

impl Run {
    fn index(&self, id: JobId) -> Option<usize> {
        self.states.iter().position(|s| s.job.job_id == id)
    }

    /// Erases the live block (a terminal) before a message is printed, so the next redraw starts below the message
    /// instead of moving the cursor over it.
    fn clear_block(&mut self, env: &mut Env<'_>) {
        if env.out_tty && !self.json && self.lines_drawn > 0 {
            let _ = write!(env.out, "\x1b[{}A\x1b[J", self.lines_drawn);
            let _ = env.out.flush();
            self.lines_drawn = 0;
        }
    }

    fn pending(&self) -> bool {
        self.states.iter().any(|s| s.fin.is_none())
    }

    /// Redraws the live block (a terminal) at 4 Hz, or prints the phase changes (anything else).
    fn draw(&mut self, env: &mut Env<'_>, force: bool) {
        if self.json {
            return;
        }
        if !env.out_tty {
            for s in &mut self.states {
                let phase = s.prog.map(|p| p.phase);
                if s.fin.is_none() && phase.is_some() && phase != s.shown_phase {
                    s.shown_phase = phase;
                    let _ = writeln!(env.out, "{}", s.line());
                }
            }
            return;
        }
        let now = env.clock.mono_ms();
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
        let _ = env.out.write_all(buf.as_bytes());
        let _ = env.out.flush();
    }

    fn progress(&mut self, env: &mut Env<'_>, id: JobId, p: Prog) {
        let Some(i) = self.index(id) else { return };
        if self.states[i].fin.is_some() {
            return;
        }
        self.states[i].prog = Some(p);
        if self.json {
            let now = env.clock.mono_ms();
            let s = &mut self.states[i];
            if now.saturating_sub(s.last_json_ms) >= REDRAW_MS || s.last_json_ms == 0 {
                s.last_json_ms = now.max(1);
                env.event(&json!({"schema": JSON_SCHEMA, "event": "progress", "job_id": id,
                    "display_tag": s.job.display_tag, "phase": p.phase, "bytes_done": p.done, "total": p.total,
                    "speed_bps": p.speed, "eta_s": p.eta}));
            }
        }
        self.draw(env, false);
    }

    /// Records the end of a job: the history line, the event, the live block.
    fn settle(&mut self, env: &mut Env<'_>, i: usize, fin: &Final, report: Option<&Report>) {
        if self.states[i].fin.is_some() {
            return;
        }
        let ended = env.clock.unix_secs();
        let s = &mut self.states[i];
        s.fin = Some(fin.clone());
        s.ended = ended;
        s.report = report.cloned();
        write_history(env, &s.job, s.started, ended, fin, report);
        if self.json {
            let id = s.job.job_id;
            let tag = s.job.display_tag.clone();
            env.event(
                &json!({"schema": JSON_SCHEMA, "event": "finished", "job_id": id, "display_tag": tag,
                "outcome": fin.outcome, "reason": fin.reason,
                "bytes_written": report.map_or(0, |r| r.bytes_written)}),
            );
        } else if !env.out_tty {
            let line = s.line();
            let _ = writeln!(env.out, "{line}");
        }
        self.draw(env, true);
    }

    fn settle_pending(&mut self, env: &mut Env<'_>, fin: &Final) {
        for i in 0..self.states.len() {
            if self.states[i].fin.is_none() {
                self.settle(env, i, fin, None);
            }
        }
    }
}

fn write_history(env: &mut Env<'_>, job: &Job, started: i64, ended: i64, fin: &Final, report: Option<&Report>) {
    let Some(path) = env.history.clone() else { return };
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
        app_version: env!("CARGO_PKG_VERSION").into(),
        hostname: env.hostname.clone(),
    };
    if let Err(e) = history::append(&path, &record) {
        env.warn(&format!("could not write {}: {e}", path.display()));
    }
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
                let fin = Final {
                    outcome: Outcome::RefusedBeforeHelper,
                    exit: Exit::Refused,
                    reason: Some(text),
                };
                write_history(env, &job, now, now, &fin, None);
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

/// Steps 4 to 9: the helper, the grace period, the wipe and the summary.
fn session(env: &mut Env<'_>, json: bool, planned: &Plan) -> Exit {
    let mut run = Run {
        states: planned.jobs.iter().cloned().map(State::new).collect(),
        json,
        lines_drawn: 0,
        last_draw_ms: 0,
    };
    let now = env.clock.unix_secs();
    for s in &mut run.states {
        s.started = now;
    }

    if env.cancel.is_set() {
        run.settle_pending(env, &cancelled_final("cancelled before the helper started"));
        return finish(env, &mut run);
    }

    // 4. The helper: Hello, then Plan.
    let mut link = match (env.spawn)() {
        Ok(l) => l,
        Err(e) => {
            let fin = Final {
                outcome: Outcome::Failed,
                exit: Exit::Discovery,
                reason: Some(e.to_string()),
            };
            run.settle_pending(env, &fin);
            env.warn(&e.to_string());
            return Exit::Discovery;
        }
    };
    let _ = link.send(&ClientMsg::hello(concat!("blankslate ", env!("CARGO_PKG_VERSION"))));
    if let Some(exit) = await_ready(env, &mut *link, &mut run) {
        return exit;
    }
    if link
        .send(&ClientMsg::plan(planned.jobs.iter().map(Job::request).collect()))
        .is_err()
    {
        return abort(env, &mut run, Exit::Discovery, "the helper went away before the plan");
    }
    if let Some(exit) = await_plan(env, &mut *link, &mut run) {
        return exit;
    }
    if !run.pending() {
        let _ = link.send(&ClientMsg::bye());
        return finish(env, &mut run);
    }

    // 5. The grace period.
    if grace(env, &mut run, json) {
        let _ = link.send(&ClientMsg::bye());
        run.settle_pending(env, &cancelled_final("cancelled in the grace period"));
        return finish(env, &mut run);
    }

    // 6. Start, and 7. Ctrl-C mid-wipe.
    let begun = env.clock.unix_secs();
    for s in &mut run.states {
        s.started = begun;
    }
    if link.send(&ClientMsg::start()).is_err() {
        return abort(env, &mut run, Exit::Failed, "the helper went away before the start");
    }
    if json {
        env.event(&json!({"schema": JSON_SCHEMA, "event": "start"}));
    }
    run.draw(env, true);
    let broke = wipe_loop(env, &mut *link, &mut run, json);
    if let Some(exit) = broke {
        let fin = Final {
            outcome: Outcome::Failed,
            exit,
            reason: Some("the helper stopped before the job finished".into()),
        };
        run.settle_pending(env, &fin);
    }
    let _ = link.send(&ClientMsg::bye());
    finish(env, &mut run)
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

fn cancelled_final(reason: &str) -> Final {
    Final {
        outcome: Outcome::Cancelled,
        exit: Exit::Failed,
        reason: Some(reason.into()),
    }
}

fn refuse(env: &mut Env<'_>, run: &mut Run, job_id: JobId, refusal: &Refusal) {
    let Some(i) = run.index(job_id) else { return };
    let fin = final_of_refusal(refusal);
    run.clear_block(env);
    if run.json {
        env.event(&json!({"schema": JSON_SCHEMA, "event": "refused", "job_id": job_id,
            "display_tag": run.states[i].job.display_tag, "refusal": refusal}));
    } else {
        let tag = run.states[i].job.display_tag.clone();
        env.warn(&format!(
            "refused by the helper: {tag}: {}",
            fin.reason.clone().unwrap_or_default()
        ));
    }
    run.settle(env, i, &fin, None);
}

/// Waits for an `Accepted` or `Refused` per job. `Some(exit)` ends the run.
fn await_plan(env: &mut Env<'_>, link: &mut dyn HelperLink, run: &mut Run) -> Option<Exit> {
    let mut answered = 0;
    while answered < run.states.len() {
        if env.cancel.is_set() {
            let _ = link.send(&ClientMsg::bye());
            run.settle_pending(env, &cancelled_final("cancelled before the wipe started"));
            return Some(finish(env, run));
        }
        match link.recv(TICK) {
            Recv::Msg(HelperMsg::Accepted { .. }) => answered += 1,
            Recv::Msg(HelperMsg::Refused { job_id, refusal, .. }) => {
                answered += 1;
                refuse(env, run, job_id, &refusal);
            }
            Recv::Msg(HelperMsg::Error { message, .. }) => {
                return Some(abort(
                    env,
                    run,
                    Exit::Discovery,
                    &format!("the helper reported: {message}"),
                ));
            }
            Recv::Timeout | Recv::Msg(_) => {}
            Recv::Closed => return Some(abort(env, run, Exit::Discovery, "the helper exited before the wipe")),
            Recv::Failed(e) => return Some(abort(env, run, Exit::Discovery, &e.to_string())),
        }
    }
    None
}

/// Runs until every job has ended; returns an exit if the helper broke first.
fn wipe_loop(env: &mut Env<'_>, link: &mut dyn HelperLink, run: &mut Run, json: bool) -> Option<Exit> {
    let mut seen_cancels = 0;
    let mut broke: Option<Exit> = None;
    while run.pending() {
        let c = env.cancel.count();
        if c > seen_cancels {
            run.clear_block(env);
            if seen_cancels == 0 {
                env.chrome(json, "\nCancelling every job and waiting for the devices to close...\n");
                let _ = link.send(&ClientMsg::cancel(CancelTarget::All));
            }
            if c > 1 {
                env.chrome(
                    json,
                    "Still waiting for the devices to close; the helper has to finish first.\n",
                );
            }
            seen_cancels = c;
        }
        match link.recv(TICK) {
            Recv::Timeout => run.draw(env, false),
            Recv::Msg(HelperMsg::Progress {
                job_id,
                phase,
                bytes_done,
                total,
                speed_bps,
                eta_s,
                ..
            }) => run.progress(
                env,
                job_id,
                Prog {
                    phase,
                    done: bytes_done,
                    total,
                    speed: speed_bps,
                    eta: eta_s,
                },
            ),
            Recv::Msg(HelperMsg::Finished { job_id, result, .. }) => {
                if let Some(i) = run.index(job_id) {
                    let (fin, report) = final_of(&result);
                    run.settle(env, i, &fin, Some(report));
                }
            }
            Recv::Msg(HelperMsg::Refused { job_id, refusal, .. }) => refuse(env, run, job_id, &refusal),
            Recv::Msg(HelperMsg::Error { message, .. }) => {
                broke = Some(Exit::Discovery);
                env.warn(&format!("the helper reported: {message}"));
                break;
            }
            Recv::Msg(_) => {}
            Recv::Closed => {
                broke = Some(Exit::Failed);
                env.warn("the helper exited before every job finished");
                break;
            }
            Recv::Failed(e) => {
                broke = Some(Exit::Failed);
                env.warn(&e.to_string());
                break;
            }
        }
    }
    broke
}

/// Waits for `Ready`. `Some(exit)` ends the run.
fn await_ready(env: &mut Env<'_>, link: &mut dyn HelperLink, run: &mut Run) -> Option<Exit> {
    loop {
        if env.cancel.is_set() {
            let _ = link.send(&ClientMsg::bye());
            run.settle_pending(env, &cancelled_final("cancelled before the helper was ready"));
            return Some(finish(env, run));
        }
        match link.recv(TICK) {
            Recv::Timeout => {}
            Recv::Msg(HelperMsg::Ready { .. }) => return None,
            Recv::Msg(HelperMsg::Error { message, .. }) => {
                return Some(abort(
                    env,
                    run,
                    Exit::Discovery,
                    &format!("the helper reported: {message}"),
                ));
            }
            Recv::Msg(_) => return Some(abort(env, run, Exit::Discovery, "the helper did not say ready")),
            Recv::Failed(Error::NotAuthorised) => {
                return Some(abort(
                    env,
                    run,
                    Exit::NotAuthorised,
                    "not authorised: the helper could not be started with administrator rights",
                ));
            }
            Recv::Failed(e) => return Some(abort(env, run, Exit::Discovery, &e.to_string())),
            Recv::Closed => {
                return Some(abort(
                    env,
                    run,
                    Exit::Discovery,
                    "the helper exited before saying ready",
                ));
            }
        }
    }
}

/// Ends the run early: every job still open is recorded as failed with `why`.
fn abort(env: &mut Env<'_>, run: &mut Run, exit: Exit, why: &str) -> Exit {
    env.warn(why);
    let fin = Final {
        outcome: Outcome::Failed,
        exit,
        reason: Some(why.into()),
    };
    run.settle_pending(env, &fin);
    exit
}

/// Counts down; `true` if cancelled.
fn grace(env: &mut Env<'_>, run: &mut Run, json: bool) -> bool {
    let _ = run;
    for left in (1..=env.grace_secs).rev() {
        if json {
            env.event(&json!({"schema": JSON_SCHEMA, "event": "countdown", "seconds_left": left}));
        }
        let text = if env.out_tty || json {
            format!("\rStarting in {left} s - Ctrl-C cancels\x1b[K")
        } else {
            format!("Starting in {left} s - Ctrl-C cancels\n")
        };
        env.chrome(json, &text);
        for _ in 0..(1000 / TICK.as_millis()) {
            if env.cancel.is_set() {
                env.chrome(json, "\nCancelled before any write.\n");
                return true;
            }
            env.clock.sleep(TICK);
        }
    }
    if env.cancel.is_set() {
        env.chrome(json, "\nCancelled before any write.\n");
        return true;
    }
    if env.out_tty || json {
        env.chrome(json, "\r\x1b[K");
    }
    false
}

/// The summary and the exit code.
fn finish(env: &mut Env<'_>, run: &mut Run) -> Exit {
    let finals: Vec<Final> = run.states.iter().filter_map(|s| s.fin.clone()).collect();
    let exit = run_exit(&finals);
    let any_done = finals.iter().any(|f| f.outcome == Outcome::Completed);
    if run.json {
        let jobs: Vec<Value> = run
            .states
            .iter()
            .map(|s| {
                let f = s.fin.as_ref();
                let r = s.report.as_ref();
                json!({"job_id": s.job.job_id, "display_tag": s.job.display_tag,
                    "outcome": f.map(|f| f.outcome), "reason": f.and_then(|f| f.reason.clone()),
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
    for s in &run.states {
        let Some(f) = &s.fin else { continue };
        let _ = write!(text, "  {}: {}", s.job.display_tag, f.outcome.text());
        if let Some(r) = &s.report {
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
        if let Some(reason) = &f.reason {
            let _ = write!(text, " ({reason})");
        }
        let _ = writeln!(text, ", {} s", s.ended.saturating_sub(s.started).max(0));
    }
    if any_done {
        let _ = write!(text, "\n{FLASH_NOTE}\n");
    }
    env.chrome(false, &text);
    exit
}
