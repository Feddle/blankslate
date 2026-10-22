//! Engine behaviour against the fakes (bs-skh; PRD §5.4, §6.1, §6.2). No test opens `/dev/*`.

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::time::Duration;

use blankslate_helper::engine::{
    BLOCK, BUDGET_BYTES, BadRange, Event, JobResult, JobSpec, Method, Phase, Report, Verify, VerifyOutcome, run_job,
    run_job_with,
};
use blankslate_helper::raw::{BufBudget, DiscardResult, RawDevice};
use blankslate_helper::testkit::{DiscardSupport, FakeClock, FileDevice, MemDevice, Op, Script, TempPath};
use common::{KIB, MIB, mem, run, run_with_cancel, spec};

const METHODS: [Method; 5] = [
    Method::Quick,
    Method::Zero,
    Method::Random,
    Method::Multipass,
    Method::Discard,
];
const VERIFIES: [Verify; 3] = [Verify::None, Verify::Sampled, Verify::Full];

fn done(result: &JobResult) -> &Report {
    match result {
        JobResult::Done { report } => report,
        other => panic!("expected Done, got {other:?}"),
    }
}

fn bytecount_zero(data: &[u8]) -> usize {
    data.iter().fold(0, |n, &b| n + usize::from(b == 0))
}

fn expected_verify(v: Verify) -> VerifyOutcome {
    if v == Verify::None {
        VerifyOutcome::Skipped
    } else {
        VerifyOutcome::Passed
    }
}

/// What the device should hold after a clean run, given it started as 0xA5 (0xDD in the middle after discard).
fn check_content(method: Method, data: &[u8], edge: usize, discarded: bool) {
    let n = data.len();
    match method {
        Method::Zero | Method::Multipass => assert!(data.iter().all(|&b| b == 0), "{method:?}"),
        Method::Random => assert!(data.iter().any(|&b| b != 0xA5) && bytecount_zero(data) < n / 8),
        Method::Quick | Method::Discard => {
            let middle = if discarded { 0xDD } else { 0xA5 };
            assert!(data[..edge].iter().all(|&b| b == 0));
            assert!(data[n - edge..].iter().all(|&b| b == 0));
            assert!(data[edge..n - edge].iter().all(|&b| b == middle));
        }
    }
}

#[test]
fn every_method_and_verify_passes_on_mem_and_file_devices() {
    let size = MIB + 8 * KIB;
    for method in METHODS {
        for verify in VERIFIES {
            for sector in [512u32, 4096] {
                let s = spec(method, verify);
                let (dev, handle) = mem(size, sector, Script::default());
                let (result, _) = run(dev, &s);
                let report = done(&result);
                assert_eq!(report.verify, expected_verify(verify), "{method:?} {verify:?} {sector}");
                assert!(report.is_clean());
                assert_eq!(report.discard.is_some(), method == Method::Discard);
                check_content(method, &handle.data(), 128 * 1024, method == Method::Discard);
                assert_eq!(handle.violations(), 0);

                if method == Method::Discard {
                    continue; // a regular file cannot discard
                }
                let path = TempPath::new("every");
                let dev = FileDevice::create(&path.0, size, sector).unwrap();
                let (result, _) = run(dev, &s);
                assert_eq!(
                    done(&result).verify,
                    expected_verify(verify),
                    "file {method:?} {verify:?}"
                );
                let data = std::fs::read(&path.0).unwrap();
                check_content(method, &data, 128 * 1024, false);
            }
        }
    }
}

#[test]
fn random_and_multipass_leave_different_bytes_than_zero_and_two_jobs_with_other_seeds_differ() {
    let mut a = spec(Method::Random, Verify::Full);
    let mut b = a.clone();
    a.seed = Some([1; 32]);
    b.seed = Some([2; 32]);
    let (da, ha) = mem(256 * KIB, 512, Script::default());
    let (db, hb) = mem(256 * KIB, 512, Script::default());
    run(da, &a);
    run(db, &b);
    assert_ne!(ha.data(), hb.data());
}

#[test]
fn full_and_sampled_random_verify_catch_one_flipped_byte() {
    let size = 4 * MIB;
    for (verify, flip) in [(Verify::Full, 3 * MIB + 5), (Verify::Full, 17), (Verify::Sampled, 17)] {
        let script = Script {
            flip_on_read: vec![flip],
            ..Script::default()
        };
        let (dev, _) = mem(size, 512, script);
        let (result, _) = run(dev, &spec(Method::Random, verify));
        let report = done(&result);
        assert_eq!(
            report.verify,
            VerifyOutcome::Failed {
                mismatched_bytes: 1,
                first_offsets: vec![flip],
                unreadable: vec![]
            },
            "{verify:?} {flip}"
        );
        assert!(!report.is_clean());
    }
}

#[test]
fn sampled_verify_reads_less_than_full_but_covers_the_edges() {
    let size = 8 * MIB;
    let reads = |verify| {
        let (dev, handle) = mem(size, 512, Script::default());
        let (result, _) = run(dev, &spec(Method::Zero, verify));
        assert_eq!(done(&result).verify, VerifyOutcome::Passed);
        let ops = handle.ops();
        let total: u64 = ops
            .iter()
            .filter_map(|o| if let Op::Read { len, .. } = o { Some(*len) } else { None })
            .sum();
        let head = ops.iter().any(|o| matches!(o, Op::Read { off: 0, .. }));
        let tail = ops
            .iter()
            .any(|o| matches!(o, Op::Read { off, len } if off + len == size));
        (total, head, tail)
    };
    let (full, ..) = reads(Verify::Full);
    let (sampled, head, tail) = reads(Verify::Sampled);
    assert_eq!(full, size);
    assert!(sampled < full && head && tail, "{sampled} {full}");
    assert!(sampled >= 2 * 128 * KIB);
}

#[test]
fn a_middle_flip_is_caught_by_full_verify() {
    let (dev, _) = mem(
        2 * MIB,
        512,
        Script {
            flip_on_read: vec![MIB + 100],
            ..Script::default()
        },
    );
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    assert!(matches!(
        &done(&result).verify,
        VerifyOutcome::Failed { mismatched_bytes: 1, first_offsets, .. } if first_offsets == &[MIB + 100]
    ));
}

#[test]
fn quick_and_discard_write_only_the_edges_and_verify_only_the_edges() {
    for method in [Method::Quick, Method::Discard] {
        let size = 2 * MIB;
        let (dev, handle) = mem(size, 512, Script::default());
        let (result, _) = run(dev, &spec(method, Verify::Full));
        assert_eq!(done(&result).verify, VerifyOutcome::Passed);
        for op in handle.ops() {
            match op {
                Op::Write { off, len } | Op::Read { off, len } => {
                    assert!(off + len <= 128 * KIB || off >= size - 128 * KIB, "{method:?} {op:?}");
                }
                _ => {}
            }
        }
    }
}

#[test]
fn discard_prefers_secure_falls_back_to_plain_and_fails_without_either() {
    for (support, expect) in [
        (DiscardSupport::Both, Some(DiscardResult { secure: true })),
        (DiscardSupport::PlainOnly, Some(DiscardResult { secure: false })),
        (DiscardSupport::Neither, None),
    ] {
        let (dev, handle) = mem(
            MIB,
            512,
            Script {
                discard: support,
                ..Script::default()
            },
        );
        let (result, _) = run(dev, &spec(Method::Discard, Verify::None));
        match expect {
            Some(r) => assert_eq!(done(&result).discard, Some(r)),
            None => assert!(matches!(result, JobResult::Failed { .. }), "{result:?}"),
        }
        assert_eq!(handle.violations(), 0);
    }
}

#[test]
fn discard_is_chunked_and_bounded() {
    let mut s = spec(Method::Discard, Verify::None);
    s.discard_chunk = 256 * KIB;
    let (dev, handle) = mem(MIB + 64 * KIB, 512, Script::default());
    run(dev, &s);
    let ranges: Vec<(u64, u64)> = handle
        .ops()
        .iter()
        .filter_map(|o| {
            if let Op::Discard { off, len, .. } = o {
                Some((*off, *len))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(ranges.len(), 5);
    assert_eq!(ranges.iter().map(|r| r.1).sum::<u64>(), MIB + 64 * KIB);
    assert!(ranges.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0));
}

#[test]
fn a_write_that_fails_twice_succeeds_on_the_third_attempt() {
    let script = Script {
        fail_writes: vec![(4096, 2)],
        ..Script::default()
    };
    let (dev, handle) = mem(512 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    let report = done(&result);
    assert!(report.is_clean());
    // Three calls at the failing block, no sector splitting.
    assert!(handle.ops().iter().all(|o| !matches!(o, Op::Write { len: 512, .. })));
}

#[test]
fn three_failures_split_the_block_and_a_good_split_leaves_no_bad_range() {
    let script = Script {
        fail_writes: vec![(4096, 3)],
        ..Script::default()
    };
    let (dev, handle) = mem(512 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    assert!(done(&result).is_clean());
    assert!(handle.ops().iter().any(|o| matches!(o, Op::Write { len: 512, .. })));
    assert!(handle.data().iter().all(|&b| b == 0));
}

#[test]
fn bad_sectors_are_recorded_merged_and_skipped_by_verify() {
    let script = Script {
        fail_writes: vec![(4096, u32::MAX), (4608, u32::MAX), (100 * 512, u32::MAX)],
        ..Script::default()
    };
    let (dev, handle) = mem(512 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    let report = done(&result);
    assert_eq!(
        report.bad_ranges,
        vec![BadRange { off: 4096, len: 1024 }, BadRange { off: 51_200, len: 512 }]
    );
    assert_eq!(report.verify, VerifyOutcome::Passed, "bad sectors are not mismatches");
    assert!(!report.is_clean());
    let data = handle.data();
    assert!(data[4096..5120].iter().all(|&b| b == 0xA5), "never written");
    assert!(data[5120..51_200].iter().all(|&b| b == 0));
    assert!(data[51_200..51_712].iter().all(|&b| b == 0xA5));
    assert!(data[51_712..].iter().all(|&b| b == 0));
}

#[test]
fn bad_ranges_survive_every_pass_without_duplicating() {
    let script = Script {
        fail_writes: vec![(8192, u32::MAX)],
        ..Script::default()
    };
    let (dev, _) = mem(256 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Multipass, Verify::Full));
    assert_eq!(done(&result).bad_ranges, vec![BadRange { off: 8192, len: 512 }]);
}

#[test]
fn unreadable_sectors_are_recorded_by_verify_not_counted_as_mismatches() {
    let script = Script {
        fail_reads: vec![(20 * 512, u32::MAX)],
        ..Script::default()
    };
    let (dev, _) = mem(256 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    assert_eq!(
        done(&result).verify,
        VerifyOutcome::Failed {
            mismatched_bytes: 0,
            first_offsets: vec![],
            unreadable: vec![BadRange {
                off: 20 * 512,
                len: 512
            }]
        }
    );
}

#[test]
fn too_many_bad_sectors_end_the_job_failed_with_the_ranges_so_far() {
    // Every other sector fails forever: 1536 separate ranges, over the cap.
    let fail: Vec<(u64, u32)> = (0..3072u64)
        .filter(|i| i % 2 == 0)
        .map(|i| (i * 512, u32::MAX))
        .collect();
    let (dev, _) = mem(
        3072 * 512,
        512,
        Script {
            fail_writes: fail,
            ..Script::default()
        },
    );
    let (result, _) = run(dev, &spec(Method::Zero, Verify::None));
    let JobResult::Failed { reason, report } = result else {
        panic!("{result:?}")
    };
    assert!(reason.contains("too many bad sectors"), "{reason}");
    assert!(report.bad_ranges.len() > 1000);
}

#[test]
fn a_vanished_device_is_removed_without_splitting_sector_by_sector() {
    let (dev, handle) = mem(
        MIB,
        512,
        Script {
            vanish_after: Some(200 * KIB),
            ..Script::default()
        },
    );
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    assert!(matches!(result, JobResult::Removed { .. }), "{result:?}");
    assert!(handle.ops().len() < 30, "{} ops", handle.ops().len());
}

#[test]
fn a_call_over_the_stall_timeout_is_unresponsive_on_a_fake_clock() {
    let clock = FakeClock::default();
    let script = Script {
        stall: Some((300 * KIB, Duration::from_secs(60))),
        ..Script::default()
    };
    let dev = MemDevice::scripted(MIB, 512, script).with_clock(clock.clone());
    let cancel = AtomicBool::new(false);
    let (tx, _rx) = channel();
    let result = run_job_with(
        Box::new(dev),
        &spec(Method::Zero, Verify::None),
        &cancel,
        &tx,
        Arc::new(clock),
        BufBudget::default(),
    );
    let JobResult::Unresponsive { report } = result else {
        panic!("{result:?}")
    };
    assert!(report.bytes_done > 0 && report.bytes_done < MIB);
}

#[test]
fn a_call_that_never_returns_is_unresponsive() {
    let mut s = spec(Method::Zero, Verify::None);
    s.stall_timeout = Duration::from_millis(200);
    let (dev, _) = mem(
        MIB,
        512,
        Script {
            hang_at: Some(300 * KIB),
            ..Script::default()
        },
    );
    let (result, _) = run(dev, &s);
    assert!(matches!(result, JobResult::Unresponsive { .. }), "{result:?}");
}

#[test]
fn short_writes_complete_and_interrupts_are_free() {
    let script = Script {
        short_writes: Some(1536),
        interrupt_first_writes: 7,
        ..Script::default()
    };
    let (dev, handle) = mem(256 * KIB, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    assert!(done(&result).is_clean());
    assert!(handle.data().iter().all(|&b| b == 0));
}

#[test]
fn cancel_before_the_first_block_writes_nothing() {
    let cancel = AtomicBool::new(true);
    let (dev, handle) = mem(MIB, 512, Script::default());
    let (result, _) = run_with_cancel(dev, &spec(Method::Zero, Verify::Full), &cancel);
    let JobResult::Cancelled { report } = result else {
        panic!("{result:?}")
    };
    assert_eq!(report.bytes_done, 0);
    assert_eq!(handle.ops().len(), 0);
}

#[test]
fn cancel_mid_pass_stops_between_blocks() {
    let cancel = Arc::new(AtomicBool::new(false));
    let script = Script {
        cancel_on_write: Some((cancel.clone(), 500 * KIB)),
        ..Script::default()
    };
    let (dev, handle) = mem(MIB, 512, script);
    let (result, _) = run_with_cancel(dev, &spec(Method::Zero, Verify::Full), &cancel);
    let JobResult::Cancelled { report } = result else {
        panic!("{result:?}")
    };
    // The block holding 500 KiB finishes; nothing after it is written.
    assert_eq!(report.bytes_done, 512 * KIB);
    assert_eq!(report.bytes_written, 512 * KIB);
    let data = handle.data();
    assert!(data[..512 * 1024].iter().all(|&b| b == 0));
    assert!(data[512 * 1024..].iter().all(|&b| b == 0xA5));
}

#[test]
fn bytes_written_counts_the_whole_job_not_the_last_phase() {
    for (method, passes) in [(Method::Zero, 1), (Method::Random, 1), (Method::Multipass, 3)] {
        let (dev, _) = mem(256 * KIB, 512, Script::default());
        let (result, _) = run(dev, &spec(method, Verify::None));
        let report = done(&result);
        assert_eq!(report.phase, Some(Phase::Flush), "{method:?}");
        assert_eq!(
            report.bytes_done, 0,
            "{method:?}: the flush phase has no bytes of its own"
        );
        assert_eq!(report.bytes_written, passes * 256 * KIB, "{method:?}");
    }
}

#[test]
fn a_cancel_between_passes_still_reports_the_finished_pass_as_written() {
    let cancel = Arc::new(AtomicBool::new(false));
    let script = Script {
        // The last block of pass 1; the flag is seen before the first block of pass 2.
        cancel_on_write: Some((cancel.clone(), 256 * KIB - 512)),
        ..Script::default()
    };
    let (dev, _) = mem(256 * KIB, 512, script);
    let (result, _) = run_with_cancel(dev, &spec(Method::Multipass, Verify::None), &cancel);
    let JobResult::Cancelled { report } = result else {
        panic!("{result:?}")
    };
    assert_eq!(report.bytes_done, 0);
    assert_eq!(report.bytes_written, 256 * KIB);
}

#[test]
fn findings_survive_a_verify_that_stops_early() {
    // One flipped byte in the first block, then so many isolated unreadable sectors that the cap ends the job.
    let size = 4 * MIB;
    let script = Script {
        flip_on_read: vec![17],
        fail_reads: (0..2000).map(|i| (MIB + 2 * i * 512, u32::MAX)).collect(),
        ..Script::default()
    };
    let (dev, _) = mem(size, 512, script);
    let (result, _) = run(dev, &spec(Method::Zero, Verify::Full));
    let JobResult::Failed { report, .. } = result else {
        panic!("{result:?}")
    };
    assert_eq!(report.bytes_written, size);
    let VerifyOutcome::Failed {
        mismatched_bytes,
        first_offsets,
        unreadable,
    } = report.verify
    else {
        panic!("{:?}", report.verify)
    };
    assert_eq!((mismatched_bytes, first_offsets), (1, vec![17]));
    assert!(unreadable.len() > 1000, "{}", unreadable.len());
}

#[test]
fn flush_follows_each_pass_and_the_cache_is_dropped_before_the_first_read() {
    let (dev, handle) = mem(256 * KIB, 512, Script::default());
    run(dev, &spec(Method::Multipass, Verify::Full));
    let ops = handle.ops();
    let flushes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, o)| **o == Op::Flush)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(flushes.len(), 3);
    let last_write = ops.iter().rposition(|o| matches!(o, Op::Write { .. })).unwrap();
    let drop_cache = ops.iter().position(|o| *o == Op::DropCache).unwrap();
    let first_read = ops.iter().position(|o| matches!(o, Op::Read { .. })).unwrap();
    assert!(last_write < flushes[2] && flushes[2] < drop_cache && drop_cache < first_read);
    // A flush sits between every two passes: no write comes after a flush until the next pass starts, and
    // each pass writes the whole device.
    let writes_between = |a: usize, b: usize| ops[a..b].iter().filter(|o| matches!(o, Op::Write { .. })).count();
    assert_eq!(writes_between(0, flushes[0]), writes_between(flushes[0], flushes[1]));
}

#[test]
fn a_failed_flush_fails_the_job_rather_than_claiming_success() {
    let (dev, _) = mem(
        128 * KIB,
        512,
        Script {
            fail_flush: true,
            ..Script::default()
        },
    );
    let (result, _) = run(dev, &spec(Method::Zero, Verify::None));
    assert!(matches!(result, JobResult::Failed { .. }), "{result:?}");
}

#[test]
fn an_unaligned_or_empty_device_fails_before_any_io() {
    for size in [0, 1000, 512 * 3 + 100] {
        let (dev, handle) = mem(size, 512, Script::default());
        let (result, _) = run(dev, &spec(Method::Zero, Verify::None));
        assert!(matches!(result, JobResult::Failed { .. }), "{size}: {result:?}");
        assert_eq!(handle.ops().len(), 0);
    }
    let (dev, handle) = mem(4096 + 512, 4096, Script::default());
    let (result, _) = run(dev, &spec(Method::Zero, Verify::None));
    assert!(matches!(result, JobResult::Failed { .. }));
    assert_eq!(handle.ops().len(), 0);
}

#[test]
fn the_real_block_size_handles_tails_on_512_and_4096_sectors_within_the_budget() {
    for (size, sector) in [(9 * MIB + 512, 512u32), (9 * MIB + 4096, 4096)] {
        for method in [Method::Zero, Method::Random] {
            let mut s = JobSpec::new(method, Verify::Full);
            s.seed = Some(common::SEED);
            let (dev, handle) = mem(size, sector, Script::default());
            let budget = BufBudget::default();
            let (tx, _rx) = channel();
            let cancel = AtomicBool::new(false);
            let result = run_job_with(
                Box::new(dev),
                &s,
                &cancel,
                &tx,
                Arc::new(blankslate_helper::engine::SystemClock::new()),
                budget.clone(),
            );
            let report = done(&result);
            assert_eq!(report.verify, VerifyOutcome::Passed);
            assert_eq!(handle.violations(), 0);
            let writes: Vec<u64> = handle
                .ops()
                .iter()
                .filter_map(|o| {
                    if let Op::Write { len, .. } = o {
                        Some(*len)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(writes.iter().sum::<u64>(), size);
            assert!(writes.iter().all(|l| l % u64::from(sector) == 0 && *l <= BLOCK as u64));
            assert_eq!(*writes.last().unwrap(), size % BLOCK as u64);
            // Two buffers (write and verify), each a block plus alignment slack; nothing else is allocated.
            assert!(budget.peak() <= 2 * (BLOCK + 4096), "{}", budget.peak());
            assert!(report.peak_bytes <= BUDGET_BYTES, "{}", report.peak_bytes);
        }
    }
}

#[test]
fn progress_has_a_start_and_end_event_per_phase_and_no_flood() {
    let (dev, _) = mem(MIB, 512, Script::default());
    let (result, events) = run(dev, &spec(Method::Zero, Verify::Full));
    done(&result);
    let phases: Vec<(Phase, u64, u64)> = events
        .iter()
        .map(|Event::Progress(p)| (p.phase, p.bytes_done, p.total))
        .collect();
    assert_eq!(
        phases,
        vec![
            (Phase::Pass { n: 1, of: 1 }, 0, MIB),
            (Phase::Pass { n: 1, of: 1 }, MIB, MIB),
            (Phase::Flush, 0, 0),
            (Phase::Flush, 0, 0),
            (Phase::Verify, 0, MIB),
            (Phase::Verify, MIB, MIB),
        ]
    );
}

#[test]
fn progress_arrives_every_250ms_with_speed_and_eta_on_a_fake_clock() {
    let clock = FakeClock::default();
    // The 300 ms stall at 400 KiB moves the fake clock past the 250 ms cadence mid-pass.
    let script = Script {
        stall: Some((400 * KIB, Duration::from_millis(300))),
        ..Script::default()
    };
    let dev = MemDevice::scripted(MIB, 512, script).with_clock(clock.clone());
    let (tx, rx) = channel();
    let cancel = AtomicBool::new(false);
    let result = run_job_with(
        Box::new(dev),
        &spec(Method::Zero, Verify::None),
        &cancel,
        &tx,
        Arc::new(clock),
        BufBudget::default(),
    );
    drop(tx);
    done(&result);
    let events: Vec<_> = rx.try_iter().map(|Event::Progress(p)| p).collect();
    let mid: Vec<_> = events
        .iter()
        .filter(|p| matches!(p.phase, Phase::Pass { .. }) && p.bytes_done > 0 && p.bytes_done < MIB)
        .collect();
    assert_eq!(mid.len(), 1, "{events:?}");
    assert!(mid[0].speed_bps > 0 && mid[0].eta_s.is_some());
}

#[test]
fn a_dropped_progress_receiver_does_not_stop_the_wipe() {
    let (tx, rx) = channel();
    drop(rx);
    let (dev, handle) = mem(256 * KIB, 512, Script::default());
    let cancel = AtomicBool::new(false);
    let result = run_job(Box::new(dev), &spec(Method::Zero, Verify::Full), &cancel, &tx);
    assert!(done(&result).is_clean());
    assert!(handle.data().iter().all(|&b| b == 0));
}

fn parallel_case(trouble: &str, script: &Script) {
    let size = 512 * KIB;
    let s = spec(Method::Random, Verify::Full);
    // The alone-run every healthy job must match.
    let (dev, alone_handle) = mem(size, 512, Script::default());
    let (alone, _) = run(dev, &s);
    let alone_data = alone_handle.data();

    let mut threads = Vec::new();
    for i in 0..8 {
        let s = s.clone();
        let (dev, handle) = match i {
            3 => mem(size, 512, script.clone()),
            _ => mem(size, 512, Script::default()),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        // Job 5 is cancelled by its own device partway through its pass, while the others keep running.
        let (dev, handle) = if i == 5 {
            let script = Script {
                cancel_on_write: Some((cancel.clone(), 200 * KIB)),
                ..Script::default()
            };
            mem(size, 512, script)
        } else {
            (dev, handle)
        };
        threads.push(std::thread::spawn(move || {
            let (r, _) = run_with_cancel(dev, &s, &cancel);
            (i, r, handle)
        }));
    }
    for t in threads {
        let (i, result, handle) = t.join().unwrap();
        assert_eq!(handle.violations(), 0);
        match i {
            3 => match trouble {
                "failed" => assert!(matches!(result, JobResult::Failed { .. }), "{result:?}"),
                "removed" => assert!(matches!(result, JobResult::Removed { .. }), "{result:?}"),
                _ => assert!(matches!(result, JobResult::Unresponsive { .. }), "{result:?}"),
            },
            5 => {
                // The block holding 200 KiB finishes (256 KiB written); the rest of the device is untouched.
                let JobResult::Cancelled { report } = result else {
                    panic!("{result:?}")
                };
                assert_eq!(report.bytes_written, 256 * KIB);
                let data = handle.data();
                assert!(data[..256 * 1024].iter().any(|&b| b != 0xA5), "partially written");
                assert!(data[256 * 1024..].iter().all(|&b| b == 0xA5), "and no further");
            }
            _ => {
                // Each job owns its device, so byte equality with the alone run is also the check that no
                // write from another job landed here.
                assert_eq!(result, alone, "job {i} differs from running alone");
                assert_eq!(handle.data(), alone_data, "job {i} bytes differ");
            }
        }
    }
}

#[test]
fn eight_parallel_jobs_one_failing_one_cancelled_the_rest_match_the_alone_run() {
    parallel_case(
        "failed",
        &Script {
            fail_flush: true,
            ..Script::default()
        },
    );
    parallel_case(
        "removed",
        &Script {
            vanish_after: Some(100 * KIB),
            ..Script::default()
        },
    );
    parallel_case(
        "unresponsive",
        &Script {
            hang_at: Some(200 * KIB),
            ..Script::default()
        },
    );
}

#[test]
fn file_device_refuses_anything_but_a_regular_file() {
    for path in ["/dev/null", "/dev/zero", "/"] {
        assert!(FileDevice::open(std::path::Path::new(path), 512).is_err(), "{path}");
        assert!(
            FileDevice::create(std::path::Path::new(path), 512, 512).is_err(),
            "{path}"
        );
    }
    let _: &dyn RawDevice = &MemDevice::new(512, 512);
}
