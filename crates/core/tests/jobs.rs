//! `jobs::admission` and `jobs::plan` over verdicts, and the history file (temp dir; no /dev).

mod common;

use blankslate_core::history::{self, Outcome, Record};
use blankslate_core::jobs::{Admission, PlanError, admission, plan};
use blankslate_core::protocol::{Method, Verify, VerifyOutcome};
use blankslate_core::{Block, Device, Reason, Verdict, classify, discover};

fn mounted() -> Block {
    Block::Mounted {
        mount_points: vec!["/media/x".into()],
    }
}
fn large() -> Block {
    Block::LargeNeedsAck {
        capacity_bytes: 600_000_000_000,
    }
}
fn blocked(blocks: Vec<Block>) -> Verdict {
    Verdict::Blocked {
        blocks,
        warnings: vec![],
    }
}

fn a_device() -> Device {
    let snap = common::load("sd-card-reader");
    discover(&snap).into_iter().next().expect("a device in the fixture")
}

#[test]
fn only_wipeable_and_large_only_blocks_are_admitted() {
    assert_eq!(admission(&Verdict::Wipeable { warnings: vec![] }), Admission::Ready);
    assert_eq!(admission(&blocked(vec![large()])), Admission::NeedsLargeAck);
    assert_eq!(admission(&blocked(vec![mounted()])), Admission::Refused);
    assert_eq!(admission(&blocked(vec![large(), mounted()])), Admission::Refused);
    assert_eq!(admission(&blocked(vec![])), Admission::Refused);
    assert_eq!(
        admission(&Verdict::Protected {
            reason: Reason::ReadOnly
        }),
        Admission::Refused
    );
}

#[test]
fn admission_is_three_snake_case_strings_on_the_wire() {
    for (a, text) in [
        (Admission::Ready, "ready"),
        (Admission::NeedsLargeAck, "needs_large_ack"),
        (Admission::Refused, "refused"),
    ] {
        assert_eq!(serde_json::to_value(a).expect("serialises"), text);
        assert_eq!(serde_json::from_value::<Admission>(text.into()).expect("parses"), a);
    }
}

#[test]
fn plan_numbers_jobs_from_one_and_sets_ack_large_only_for_large_devices() {
    let d = a_device();
    let (ok, big) = (Verdict::Wipeable { warnings: vec![] }, blocked(vec![large()]));
    let p = plan(&[(&d, &ok), (&d, &big)], Method::Zero, Verify::Full).unwrap();
    assert_eq!(p.jobs.iter().map(|j| j.job_id).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(
        p.jobs.iter().map(|j| j.request().ack_large).collect::<Vec<_>>(),
        [false, true]
    );
}

#[test]
fn plan_refuses_a_mounted_device_and_a_large_one_that_is_also_mounted() {
    let d = a_device();
    for v in [blocked(vec![mounted()]), blocked(vec![large(), mounted()])] {
        assert_eq!(
            plan(&[(&d, &v)], Method::Zero, Verify::None),
            Err(PlanError::NotAdmitted {
                display_tag: d.display_tag.clone()
            })
        );
    }
}

#[test]
fn discard_is_planned_only_for_devices_that_advertise_it() {
    let (mut with, without) = (a_device(), a_device());
    with.discard_supported = true;
    let ok = Verdict::Wipeable { warnings: vec![] };
    let p = plan(&[(&with, &ok)], Method::Discard, Verify::None).unwrap();
    assert_eq!(p.jobs[0].method, Method::Discard);
    let unsupported = Err(PlanError::DiscardUnsupported {
        display_tag: without.display_tag.clone(),
    });
    assert_eq!(plan(&[(&without, &ok)], Method::Discard, Verify::None), unsupported);
    // One device without support fails the whole plan, whatever its place in the selection.
    assert_eq!(
        plan(&[(&with, &ok), (&without, &ok)], Method::Discard, Verify::None),
        unsupported
    );
    // Other methods do not care.
    assert!(plan(&[(&without, &ok)], Method::Zero, Verify::None).is_ok());
}

#[test]
fn a_device_that_is_not_admitted_is_refused_before_discard_support_is_considered_whatever_the_order() {
    let (unsupported, refused) = (a_device(), a_device());
    let (ok, mounted) = (Verdict::Wipeable { warnings: vec![] }, blocked(vec![mounted()]));
    let not_admitted = Err(PlanError::NotAdmitted {
        display_tag: refused.display_tag.clone(),
    });
    for pairs in [
        [(&unsupported, &ok), (&refused, &mounted)],
        [(&refused, &mounted), (&unsupported, &ok)],
    ] {
        assert_eq!(plan(&pairs, Method::Discard, Verify::None), not_admitted);
    }
}

#[test]
fn a_fixture_stick_that_is_mounted_is_refused_by_the_real_classifier() {
    let snap = common::load("usb-stick-mounted");
    let devices = discover(&snap);
    let verdicts: Vec<_> = devices.iter().map(|d| classify(&snap, d)).collect();
    assert!(verdicts.iter().any(|v| admission(v) == Admission::Refused));
}

fn record(tag: &str, serial: Option<&str>, outcome: Outcome) -> Record {
    let mut fingerprint = a_device().fingerprint;
    fingerprint.serial = serial.map(str::to_string);
    Record {
        schema: history::SCHEMA,
        job_id: 1,
        started: history::rfc3339(0),
        ended: history::rfc3339(5),
        display_tag: tag.into(),
        fingerprint,
        method: Method::Zero,
        verify: Verify::Full,
        verify_result: Some(VerifyOutcome::Passed),
        outcome,
        reason: None,
        bytes_written: 7,
        bad_ranges: vec![],
        discard_secure: None,
        app_version: "0.0.0".into(),
        hostname: "host".into(),
    }
}

#[test]
fn history_appends_one_line_per_record_with_private_permissions_and_reads_back() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("bs-hist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("blankslate/history.jsonl");
    history::append(&path, &record("Stick ...AAAA", Some("S1"), Outcome::Completed)).unwrap();
    history::append(&path, &record("Stick ...BBBB", None, Outcome::Cancelled)).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"{\"schema\":2}\nnot json\n"))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 4);
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let loaded = history::read(&path).unwrap();
    assert_eq!(loaded.records.len(), 2);
    assert_eq!(loaded.skipped, 2);
    assert_eq!(loaded.records[1].outcome, Outcome::Cancelled);
    assert_eq!(history::read(&dir.join("none.jsonl")).unwrap().records.len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_matches_tag_suffix_serial_and_by_id_but_not_kernel_names() {
    let mut r = record("SanDisk 32 GB · ...4F2A", Some("SER123"), Outcome::Completed);
    r.fingerprint.by_id = Some("/dev/disk/by-id/usb-X".into());
    for q in ["4F2A", "4f2a", "...4F2A", "SER123", "/dev/disk/by-id/usb-X"] {
        assert!(history::matches(&r, q), "{q}");
    }
    for q in ["sda", "/dev/sda", "", "SER12", "9999"] {
        assert!(!history::matches(&r, q), "{q}");
    }
}

#[test]
fn the_default_verify_follows_the_method() {
    use blankslate_core::jobs::default_verify;
    assert_eq!(default_verify(Method::Zero), Verify::Full);
    assert_eq!(default_verify(Method::Random), Verify::Full);
    assert_eq!(default_verify(Method::Quick), Verify::Sampled);
    assert_eq!(default_verify(Method::Multipass), Verify::Sampled);
}
