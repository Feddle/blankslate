//! The helper's gate and the core's `admission` (what the app's cards render, bs-vsvo; PRD §5.2) are two spellings of
//! one rule. This pins them together so neither can drift: nothing opens `/dev/*`.

use blankslate_core::jobs::{Admission, admission};
use blankslate_core::{Block, Reason, Verdict};
use blankslate_helper::gate::admit;

fn verdicts() -> Vec<Verdict> {
    let large = || Block::LargeNeedsAck {
        capacity_bytes: 600_000_000_000,
    };
    let mounted = || Block::Mounted {
        mount_points: vec!["/media/x".into()],
    };
    let blocked = |blocks| Verdict::Blocked {
        blocks,
        warnings: vec![],
    };
    vec![
        Verdict::Wipeable { warnings: vec![] },
        blocked(vec![large()]),
        blocked(vec![large(), large()]),
        blocked(vec![mounted()]),
        blocked(vec![large(), mounted()]),
        blocked(vec![]),
        Verdict::Protected {
            reason: Reason::ReadOnly,
        },
        Verdict::Protected {
            reason: Reason::Optical,
        },
    ]
}

#[test]
fn the_helper_admits_exactly_what_the_core_admission_allows() {
    for v in verdicts() {
        let a = admission(&v);
        assert_eq!(
            admit(&v, true).is_ok(),
            a != Admission::Refused,
            "ack_large=true: {v:?}"
        );
        assert_eq!(
            admit(&v, false).is_ok(),
            a == Admission::Ready,
            "ack_large=false: {v:?}"
        );
    }
}
