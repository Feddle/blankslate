//! The wipe engine (PRD §6.1, §6.2, §5.4): five methods, three verify modes, bad ranges, cancel and progress,
//! over any `RawDevice`. `run_job` blocks the calling thread (the job's thread); an I/O worker thread per job
//! holds the device so a hung call ends the job as `Unresponsive` instead of hanging it.
//!
//! Result contract (J1 and history consume it): a job is a clean success only when it is `Done` with no bad
//! ranges and a verify of `Skipped` or `Passed` (`Report::is_clean`). `Done` with bad ranges or a failed verify
//! is not "wiped".

mod clock;
mod io;
mod pass;
mod progress;
mod ranges;
mod source;
mod verify;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::raw::{AlignedBuf, BufBudget, DiscardResult, RawDevice};

pub use clock::{Clock, SystemClock};
use io::Io;
use progress::Tracker;
use ranges::RangeSet;
use source::{Seed, SourceSpec, derive};

pub const BLOCK: usize = 4 * 1024 * 1024;
pub const EDGE: u64 = 64 * 1024 * 1024;
pub const SAMPLE_BLOCK: usize = 1024 * 1024;
pub const DISCARD_CHUNK: u64 = 256 * 1024 * 1024;
pub const RETRIES: u32 = 3;
pub const MAX_BAD_RANGES: usize = 1024;
pub const MAX_BAD_SECTORS: u64 = 16_384;
pub const MAX_MISMATCH_OFFSETS: usize = 16;
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Upper bound of the bounded result lists (bad ranges, unreadable ranges, mismatch offsets) in bytes.
pub const LIST_BOUND_BYTES: usize = 2 * MAX_BAD_RANGES * 16 + MAX_MISMATCH_OFFSETS * 8;
/// Per-job memory budget (PRD §3.4).
pub const BUDGET_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Quick,
    Zero,
    Random,
    Multipass,
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verify {
    None,
    Sampled,
    Full,
}

#[derive(Clone, Debug)]
pub struct JobSpec {
    pub method: Method,
    pub verify: Verify,
    /// A single device call blocking longer than this ends the job as `Unresponsive`.
    pub stall_timeout: Duration,
    /// Fixes the job's master seed (tests). `None` draws 32 bytes from the OS.
    pub seed: Option<Seed>,
    /// Write/read block size: a multiple of the logical sector, at most `BLOCK`.
    pub block_size: usize,
    /// Size of the head and tail regions the quick pass zeroes and sampled verify always reads.
    pub edge_bytes: u64,
    /// One discard call covers at most this many bytes, so each call is bounded and gets its own stall window.
    pub discard_chunk: u64,
}

impl JobSpec {
    pub fn new(method: Method, verify: Verify) -> Self {
        Self {
            method,
            verify,
            stall_timeout: Duration::from_secs(30),
            seed: None,
            block_size: BLOCK,
            edge_bytes: EDGE,
            discard_chunk: DISCARD_CHUNK,
        }
    }
}

/// Progress phases. `bytes_done` and `total` in `Progress` count within the current phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Discard,
    /// Write pass `n` of `of` (1-based).
    Pass {
        n: u8,
        of: u8,
    },
    Flush,
    Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub bytes_done: u64,
    pub total: u64,
    pub phase: Phase,
    pub speed_bps: u64,
    pub eta_s: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Progress(Progress),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadRange {
    pub off: u64,
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyOutcome {
    Skipped,
    Passed,
    Failed {
        /// Number of bytes that differ from what was written.
        mismatched_bytes: u64,
        /// The first mismatching offsets, capped at `MAX_MISMATCH_OFFSETS`.
        first_offsets: Vec<u64>,
        /// Ranges that could not be read back.
        unreadable: Vec<BadRange>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Bytes processed in the phase the job was in when it ended (the last phase for `Done`).
    pub bytes_done: u64,
    pub phase: Option<Phase>,
    /// Bytes written or discarded over the whole job, summed across passes (so a multipass wipe can exceed the
    /// device size). Zero means nothing was touched; `bytes_done` cannot say that, it resets at each phase.
    pub bytes_written: u64,
    /// Sectors that could not be written, merged. Non-empty means the wipe is not clean.
    pub bad_ranges: Vec<BadRange>,
    /// Set for the discard method: which discard ran. A plain discard is not a secure erase.
    pub discard: Option<DiscardResult>,
    pub verify: VerifyOutcome,
    /// Peak buffer bytes plus the bound of the capped lists; must stay within `BUDGET_BYTES`.
    pub peak_bytes: usize,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.bad_ranges.is_empty() && matches!(self.verify, VerifyOutcome::Skipped | VerifyOutcome::Passed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobResult {
    Done { report: Report },
    Cancelled { report: Report },
    Failed { reason: String, report: Report },
    Removed { report: Report },
    Unresponsive { report: Report },
}

impl JobResult {
    pub fn report(&self) -> &Report {
        match self {
            Self::Done { report }
            | Self::Cancelled { report }
            | Self::Failed { report, .. }
            | Self::Removed { report }
            | Self::Unresponsive { report } => report,
        }
    }
}

/// Why a job stopped early.
pub(crate) enum Stop {
    Cancelled,
    Removed,
    Unresponsive,
    Failed(String),
}

/// One planned write pass; the last one defines what verify checks.
#[derive(Clone, Debug)]
pub(crate) struct PassPlan {
    pub regions: Vec<(u64, u64)>,
    pub source: SourceSpec,
}

pub(crate) struct Job<'a> {
    pub io: Io,
    pub spec: &'a JobSpec,
    pub cancel: &'a AtomicBool,
    pub size: u64,
    pub sector: u32,
    pub master: Seed,
    pub wbuf: Option<AlignedBuf>,
    pub vbuf: Option<AlignedBuf>,
    pub bad: RangeSet,
    pub prog: Tracker,
    pub discard: Option<DiscardResult>,
    pub verify: VerifyOutcome,
    /// Findings of the verify phase so far; they survive a stop in the middle of it.
    pub vtally: verify::Tally,
    pub vunread: RangeSet,
    pub bytes_written: u64,
    pub budget: BufBudget,
}

impl Job<'_> {
    pub fn check_cancel(&self) -> Result<(), Stop> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Runs one job with the system clock.
pub fn run_job(dev: Box<dyn RawDevice>, spec: &JobSpec, cancel: &AtomicBool, progress: &Sender<Event>) -> JobResult {
    run_job_with(
        dev,
        spec,
        cancel,
        progress,
        Arc::new(SystemClock::new()),
        BufBudget::default(),
    )
}

pub fn run_job_with(
    dev: Box<dyn RawDevice>,
    spec: &JobSpec,
    cancel: &AtomicBool,
    progress: &Sender<Event>,
    clock: Arc<dyn Clock>,
    budget: BufBudget,
) -> JobResult {
    let (size, sector) = (dev.size(), dev.logical_sector());
    let empty = |reason: String| JobResult::Failed {
        reason,
        report: Report {
            bytes_done: 0,
            phase: None,
            bytes_written: 0,
            bad_ranges: Vec::new(),
            discard: None,
            verify: VerifyOutcome::Skipped,
            peak_bytes: 0,
        },
    };
    let s = u64::from(sector);
    if sector == 0 || !sector.is_power_of_two() {
        return empty(format!("device reports logical sector {sector}"));
    }
    if size == 0 || !size.is_multiple_of(s) {
        return empty(format!(
            "device size {size} is not a positive multiple of the {sector}-byte sector"
        ));
    }
    if spec.block_size == 0 || spec.block_size > BLOCK || !spec.block_size.is_multiple_of(sector as usize) {
        return empty(format!("block size {} does not fit sector {sector}", spec.block_size));
    }
    if spec.edge_bytes == 0
        || !spec.edge_bytes.is_multiple_of(s)
        || spec.discard_chunk == 0
        || !spec.discard_chunk.is_multiple_of(s)
    {
        return empty("edge and discard sizes must be sector multiples".into());
    }
    let mut master = spec.seed.unwrap_or_default();
    if spec.seed.is_none() && getrandom::fill(&mut master).is_err() {
        return empty("no OS randomness for the job seed".into());
    }
    let mut job = Job {
        io: Io::start(dev, spec.stall_timeout, clock.clone()),
        spec,
        cancel,
        size,
        sector,
        master,
        wbuf: Some(AlignedBuf::new(spec.block_size, &budget)),
        vbuf: Some(AlignedBuf::new(spec.block_size, &budget)),
        bad: RangeSet::new(sector),
        prog: Tracker::new(progress.clone(), clock),
        discard: None,
        verify: VerifyOutcome::Skipped,
        vtally: verify::Tally::default(),
        vunread: RangeSet::new(sector),
        bytes_written: 0,
        budget,
    };
    let outcome = job.run();
    let report = Report {
        bytes_done: job.prog.bytes_done,
        phase: job.prog.phase,
        bytes_written: job.bytes_written,
        bad_ranges: job.bad.as_slice().to_vec(),
        discard: job.discard,
        verify: std::mem::replace(&mut job.verify, VerifyOutcome::Skipped),
        peak_bytes: job.budget.peak() + LIST_BOUND_BYTES,
    };
    match outcome {
        Ok(()) => JobResult::Done { report },
        Err(Stop::Cancelled) => JobResult::Cancelled { report },
        Err(Stop::Removed) => JobResult::Removed { report },
        Err(Stop::Unresponsive) => JobResult::Unresponsive { report },
        Err(Stop::Failed(reason)) => JobResult::Failed { reason, report },
    }
}

impl Job<'_> {
    fn plans(&self) -> (bool, Vec<PassPlan>) {
        let whole = vec![(0, self.size)];
        let edges = ranges::edge_regions(self.size, self.spec.edge_bytes);
        let a = SourceSpec::Stream(derive(&self.master, 1));
        let b = SourceSpec::Stream(derive(&self.master, 2));
        let plan = |regions: &Vec<(u64, u64)>, source| PassPlan {
            regions: regions.clone(),
            source,
        };
        match self.spec.method {
            Method::Quick => (false, vec![plan(&edges, SourceSpec::Zero)]),
            Method::Discard => (true, vec![plan(&edges, SourceSpec::Zero)]),
            Method::Zero => (false, vec![plan(&whole, SourceSpec::Zero)]),
            Method::Random => (false, vec![plan(&whole, a)]),
            Method::Multipass => (
                false,
                vec![plan(&whole, a), plan(&whole, b), plan(&whole, SourceSpec::Zero)],
            ),
        }
    }

    fn run(&mut self) -> Result<(), Stop> {
        let (discard_first, plans) = self.plans();
        if discard_first {
            self.discard_phase()?;
        }
        let of = u8::try_from(plans.len()).unwrap_or(u8::MAX);
        for (i, plan) in plans.iter().enumerate() {
            self.write_pass(plan, u8::try_from(i + 1).unwrap_or(u8::MAX), of)?;
            self.flush_phase()?;
        }
        if self.spec.verify != Verify::None {
            let last = plans.last().expect("every method has a pass");
            self.verify_phase(last)?;
        }
        Ok(())
    }
}
