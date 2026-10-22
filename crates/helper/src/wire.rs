//! Conversions between the protocol's wire types (core) and the engine's types. Exhaustive matches: a new engine
//! variant is a compile error here, not a silently dropped case.

use blankslate_core::protocol as wire;

use crate::engine::{self, JobResult};

pub fn method(m: wire::Method) -> engine::Method {
    match m {
        wire::Method::Quick => engine::Method::Quick,
        wire::Method::Zero => engine::Method::Zero,
        wire::Method::Random => engine::Method::Random,
        wire::Method::Multipass => engine::Method::Multipass,
        wire::Method::Discard => engine::Method::Discard,
    }
}

pub fn verify(v: wire::Verify) -> engine::Verify {
    match v {
        wire::Verify::None => engine::Verify::None,
        wire::Verify::Sampled => engine::Verify::Sampled,
        wire::Verify::Full => engine::Verify::Full,
    }
}

pub fn phase(p: engine::Phase) -> wire::Phase {
    match p {
        engine::Phase::Discard => wire::Phase::Discard,
        engine::Phase::Pass { n, of } => wire::Phase::Pass { n, of },
        engine::Phase::Flush => wire::Phase::Flush,
        engine::Phase::Verify => wire::Phase::Verify,
    }
}

fn range(r: &engine::BadRange) -> wire::BadRange {
    wire::BadRange { off: r.off, len: r.len }
}

fn verify_outcome(v: &engine::VerifyOutcome) -> wire::VerifyOutcome {
    match v {
        engine::VerifyOutcome::Skipped => wire::VerifyOutcome::Skipped,
        engine::VerifyOutcome::Passed => wire::VerifyOutcome::Passed,
        engine::VerifyOutcome::Failed {
            mismatched_bytes,
            first_offsets,
            unreadable,
        } => wire::VerifyOutcome::Failed {
            mismatched_bytes: *mismatched_bytes,
            first_offsets: first_offsets.clone(),
            unreadable: unreadable.iter().map(range).collect(),
        },
    }
}

fn report(r: &engine::Report) -> wire::Report {
    wire::Report {
        bytes_done: r.bytes_done,
        phase: r.phase.map(phase),
        bytes_written: r.bytes_written,
        bad_ranges: r.bad_ranges.iter().map(range).collect(),
        discard_secure: r.discard.map(|d| d.secure),
        verify: verify_outcome(&r.verify),
        peak_bytes: r.peak_bytes as u64,
    }
}

pub fn outcome(r: &JobResult) -> wire::JobOutcome {
    match r {
        JobResult::Done { report: rep } => wire::JobOutcome::Done { report: report(rep) },
        JobResult::Cancelled { report: rep } => wire::JobOutcome::Cancelled { report: report(rep) },
        JobResult::Failed { reason, report: rep } => wire::JobOutcome::Failed {
            reason: reason.clone(),
            report: report(rep),
        },
        JobResult::Removed { report: rep } => wire::JobOutcome::Removed { report: report(rep) },
        JobResult::Unresponsive { report: rep } => wire::JobOutcome::Unresponsive { report: report(rep) },
    }
}
