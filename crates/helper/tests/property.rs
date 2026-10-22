//! No script ever makes the engine touch a byte outside `[0, size)` (PRD §5.4), checked with a std-only
//! xorshift generator. The fake device counts out-of-range and unaligned calls itself, so the property does not
//! rely on the engine's own guard being correct. Discard is scripted too.

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use blankslate_helper::engine::{JobResult, Method, Verify};
use blankslate_helper::testkit::{DiscardSupport, Op, Script};
use common::{KIB, Xorshift, mem, run_with_cancel, spec};

fn random_script(rng: &mut Xorshift, size: u64, sector: u64, cancel: &Arc<AtomicBool>) -> Script {
    let sectors = size / sector;
    let mut script = Script::default();
    for _ in 0..rng.below(6) {
        let n = if rng.below(3) == 0 {
            u32::MAX
        } else {
            u32::try_from(rng.below(5)).unwrap()
        };
        script.fail_writes.push((rng.below(sectors) * sector, n));
    }
    for _ in 0..rng.below(3) {
        script
            .fail_reads
            .push((rng.below(sectors) * sector, u32::try_from(rng.below(5)).unwrap()));
    }
    if rng.below(3) == 0 {
        script.short_writes =
            Some(usize::try_from(sector * (1 + rng.below(7))).unwrap() + usize::try_from(rng.below(sector)).unwrap());
    }
    if rng.below(5) == 0 {
        script.vanish_after = Some(rng.below(size));
    }
    if rng.below(4) == 0 {
        script.flip_on_read.push(rng.below(size));
    }
    script.discard = match rng.below(3) {
        0 => DiscardSupport::Both,
        1 => DiscardSupport::PlainOnly,
        _ => DiscardSupport::Neither,
    };
    script.fail_flush = rng.below(10) == 0;
    script.interrupt_first_writes = u32::try_from(rng.below(4)).unwrap();
    if rng.below(5) == 0 {
        script.cancel_on_write = Some((cancel.clone(), rng.below(size)));
    }
    script
}

#[test]
fn no_script_makes_the_engine_touch_bytes_outside_the_device() {
    let methods = [
        Method::Quick,
        Method::Zero,
        Method::Random,
        Method::Multipass,
        Method::Discard,
    ];
    let verifies = [Verify::None, Verify::Sampled, Verify::Full];
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    let mut outcomes = [0usize; 5];
    for case in 0..300 {
        let sector = if rng.below(2) == 0 { 512u64 } else { 4096 };
        let size = sector * (1 + rng.below(160_000 / sector));
        let mut s = spec(
            methods[usize::try_from(rng.below(5)).unwrap()],
            verifies[usize::try_from(rng.below(3)).unwrap()],
        );
        s.block_size = usize::try_from(sector * (1 + rng.below(16))).unwrap();
        s.edge_bytes = sector * (1 + rng.below(20));
        s.discard_chunk = sector * (1 + rng.below(30));
        s.stall_timeout = Duration::from_secs(5);
        let cancel = Arc::new(AtomicBool::new(false));
        let script = random_script(&mut rng, size, sector, &cancel);
        let (dev, handle) = mem(size, u32::try_from(sector).unwrap(), script);
        let (result, _) = run_with_cancel(dev, &s, &cancel);
        assert_eq!(handle.violations(), 0, "case {case}: {s:?} size {size} sector {sector}");
        for op in handle.ops() {
            let (Op::Write { off, len } | Op::Read { off, len } | Op::Discard { off, len, .. }) = op else {
                continue;
            };
            assert!(
                len > 0 && off % sector == 0 && len % sector == 0 && off + len <= size,
                "case {case}: {op:?}"
            );
        }
        outcomes[match result {
            JobResult::Done { .. } => 0,
            JobResult::Cancelled { .. } => 1,
            JobResult::Failed { .. } => 2,
            JobResult::Removed { .. } => 3,
            JobResult::Unresponsive { .. } => 4,
        }] += 1;
        assert!(result.report().peak_bytes <= blankslate_helper::engine::BUDGET_BYTES);
    }
    // The generator reaches every outcome that does not need a hung call, so the property is not vacuous.
    assert!(
        outcomes[0] > 20 && outcomes[1] > 0 && outcomes[2] > 0 && outcomes[3] > 0,
        "{outcomes:?}"
    );
    let _ = KIB;
}
