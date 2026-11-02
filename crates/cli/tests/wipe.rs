#![allow(clippy::many_single_char_names)]
//! `blankslate wipe` end to end in-process: a fixture snapshot, a scripted helper, a temp history file.
//! Nothing here opens a device or raises a signal.

mod support;

use blankslate::exit::Exit;
use blankslate_core::SystemSnapshot;
use blankslate_core::protocol::{CancelTarget, ClientMsg, Method, Refusal, Verify};
use support::harness::{B, Case, Out, ScriptLink, args, entries, suffix};

fn sticks() -> SystemSnapshot {
    support::load("serialless-sticks-one-path")
}

/// The display tags of the wipeable removable devices of a fixture.
fn tags(s: &SystemSnapshot) -> Vec<String> {
    entries(s)
        .iter()
        .filter(|e| matches!(e.verdict, blankslate_core::Verdict::Wipeable { .. }))
        .map(|e| e.device.display_tag.clone())
        .collect()
}

fn one_stick_case(b: B) -> (Case, String) {
    let s = sticks();
    let tag = tags(&s).remove(0);
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    (Case::new(s, a, ScriptLink::new(vec![b])), tag)
}

fn outcomes(o: &Out) -> Vec<String> {
    o.history
        .iter()
        .map(|h| h["outcome"].as_str().unwrap().to_string())
        .collect()
}

fn kinds(o: &Out) -> Vec<&'static str> {
    o.sent
        .iter()
        .map(|m| match m {
            ClientMsg::Hello { .. } => "hello",
            ClientMsg::Plan { .. } => "plan",
            ClientMsg::Start { .. } => "start",
            ClientMsg::Cancel { .. } => "cancel",
            ClientMsg::Bye { .. } => "bye",
        })
        .collect()
}

#[test]
fn every_helper_outcome_prints_records_and_exits_as_specified() {
    let table: Vec<(B, &str, Exit, &str)> = vec![
        (B::Done, "completed", Exit::Ok, "completed"),
        (B::BadRanges, "completed_bad_ranges", Exit::Failed, "bad range"),
        (B::VerifyFailed, "verify_failed", Exit::Failed, "differ"),
        (B::Failed, "failed", Exit::Failed, "write error"),
        (B::Removed, "removed", Exit::Failed, "removed"),
        (B::Unresponsive, "unresponsive", Exit::Failed, "stopped responding"),
        (
            B::Refuse(Refusal::NoSuchDevice),
            "refused_by_helper",
            Exit::Refused,
            "no such device",
        ),
        (
            B::Refuse(Refusal::FingerprintDiffers { field: "serial".into() }),
            "refused_by_helper",
            Exit::Refused,
            "serial differs",
        ),
        (
            B::Refuse(Refusal::Duplicate),
            "refused_by_helper",
            Exit::Refused,
            "twice",
        ),
        (
            B::Refuse(Refusal::Ambiguous),
            "refused_by_helper",
            Exit::Refused,
            "more than one",
        ),
        (
            B::Refuse(Refusal::DiscardUnsupported),
            "refused_by_helper",
            Exit::Refused,
            "does not support discard",
        ),
        (
            B::Refuse(Refusal::SnapshotFailed {
                message: "no udev".into(),
            }),
            "refused_by_helper",
            Exit::Discovery,
            "no udev",
        ),
        (
            B::Refuse(Refusal::OpenFailed { message: "busy".into() }),
            "failed",
            Exit::Failed,
            "busy",
        ),
        (
            B::RefuseAtStart(Refusal::OpenFailed { message: "busy".into() }),
            "failed",
            Exit::Failed,
            "busy",
        ),
    ];
    for (b, outcome, exit, text) in table {
        let (case, _) = one_stick_case(b);
        let o = case.run();
        assert_eq!(o.exit, exit, "{outcome}: {}{}", o.stdout, o.stderr);
        assert_eq!(outcomes(&o), [outcome], "{}{}", o.stdout, o.stderr);
        assert!(
            o.stdout.contains(text) || o.stderr.contains(text),
            "{outcome}: {text:?} in\n{}\n{}",
            o.stdout,
            o.stderr
        );
        assert_eq!(o.history[0]["schema"], 1);
        assert_eq!(o.history[0]["hostname"], "testhost");
    }
}

#[test]
fn the_flash_note_follows_a_completed_wipe_only() {
    let o = one_stick_case(B::Done).0.run();
    assert!(o.stdout.contains("NIST SP 800-88"));
    let o = one_stick_case(B::Failed).0.run();
    assert!(!o.stdout.contains("NIST SP 800-88"));
}

#[test]
fn one_failing_device_never_stops_the_other() {
    let s = sticks();
    let t = tags(&s);
    assert!(t.len() >= 2, "{t:?}");
    let mut a = args(&[suffix(&t[0]), suffix(&t[1])]);
    a.confirm = vec![suffix(&t[0]), suffix(&t[1])];
    let o = Case::new(s, a, ScriptLink::new(vec![B::Failed, B::Done])).run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(outcomes(&o), ["failed", "completed"]);
    assert_eq!(kinds(&o), ["hello", "plan", "start", "bye"]);
}

#[test]
fn a_wrong_confirm_is_exit_2_before_the_helper_and_records_nothing() {
    let s = sticks();
    let tag = tags(&s).remove(0);
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec!["0000".into()];
    let o = Case::new(s, a, ScriptLink::new(vec![B::Done])).run();
    assert_eq!(o.exit, Exit::Usage);
    assert_eq!(o.spawned, 0);
    assert_eq!(o.history.len(), 0);
    assert!(o.stderr.contains("matches none"), "{}", o.stderr);
}

#[test]
fn a_run_that_is_not_interactive_needs_yes() {
    let (mut case, _) = one_stick_case(B::Done);
    case.args.yes = false;
    let o = case.run();
    assert_eq!(o.exit, Exit::Usage);
    assert_eq!(o.spawned, 0);
}

#[test]
fn format_and_label_are_usage_errors() {
    let (mut case, _) = one_stick_case(B::Done);
    case.args.format = blankslate::wipe::Format::Fat32;
    assert_eq!(case.run().exit, Exit::Usage);
    let (mut case, _) = one_stick_case(B::Done);
    case.args.label = Some("X".into());
    assert_eq!(case.run().exit, Exit::Usage);
}

#[test]
fn discard_on_a_device_that_does_not_advertise_it_is_a_usage_error_naming_it() {
    let (mut case, tag) = one_stick_case(B::Done);
    case.args.method = Method::Discard;
    let o = case.run();
    assert_eq!(o.exit, Exit::Usage);
    assert_eq!(o.spawned, 0);
    assert!(
        o.stderr.contains(&tag) && o.stderr.contains("does not support hardware discard"),
        "{}",
        o.stderr
    );
    assert_eq!(o.history.len(), 0);
}

#[test]
fn discard_on_a_device_that_advertises_it_runs_and_is_recorded() {
    let mut s = sticks();
    let tag = tags(&s).remove(0);
    let wipeable = entries(&s)
        .into_iter()
        .find(|e| e.device.display_tag == tag)
        .expect("the stick");
    let name = wipeable.device.platform.kernel_name.clone();
    for b in s.block_devices.iter_mut().filter(|b| b.name == name) {
        b.discard_max_bytes = 2 << 30;
    }
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    a.method = Method::Discard;
    let o = Case::new(s, a, ScriptLink::new(vec![B::DoneSecureDiscard])).run();
    assert_eq!(o.exit, Exit::Ok, "{}{}", o.stdout, o.stderr);
    assert_eq!(o.history[0]["method"], "discard");
    assert_eq!(o.history[0]["discard_secure"], true);
    let planned = o.sent.iter().find_map(|m| match m {
        ClientMsg::Plan { jobs, .. } => Some(jobs.clone()),
        _ => None,
    });
    assert_eq!(planned.unwrap()[0].method, Method::Discard);
}

#[test]
fn a_mounted_device_is_exit_3_before_confirmation_and_recorded() {
    let s = support::load("usb-stick-mounted");
    let e = entries(&s)
        .into_iter()
        .find(|e| e.device.fingerprint.serial.is_some() && e.device.display_tag.contains("4F2A"))
        .unwrap();
    let a = args(&[suffix(&e.device.display_tag)]);
    let o = Case::new(s.clone(), a.clone(), ScriptLink::new(vec![B::Done])).run();
    assert_eq!(o.exit, Exit::Refused);
    assert_eq!(o.spawned, 0);
    assert_eq!(outcomes(&o), ["refused_before_helper"]);
    assert!(o.stderr.contains("mounted"), "{}", o.stderr);
    // A dry run is not recorded.
    let mut d = a;
    d.dry_run = true;
    let o = Case::new(s, d, ScriptLink::new(vec![])).run();
    assert_eq!(o.exit, Exit::Refused);
    assert_eq!(o.history.len(), 0);
}

#[test]
fn a_protected_device_is_exit_3() {
    let s = sticks();
    let sda = entries(&s)
        .into_iter()
        .find(|e| e.device.platform.kernel_name == "sda")
        .unwrap();
    let o = Case::new(s, args(&["sda".into()]), ScriptLink::new(vec![B::Done])).run();
    assert_eq!(o.exit, Exit::Refused, "{}", sda.device.display_tag);
    assert_eq!(o.spawned, 0);
}

#[test]
fn an_unknown_device_is_a_usage_error_and_the_same_device_twice_too() {
    let s = sticks();
    let o = Case::new(s.clone(), args(&["nope-nothing".into()]), ScriptLink::new(vec![])).run();
    assert_eq!(o.exit, Exit::Usage);
    let tag = tags(&s).remove(0);
    let mut a = args(&[suffix(&tag), "sdb".into()]);
    a.confirm = vec![suffix(&tag)];
    let o = Case::new(s, a, ScriptLink::new(vec![])).run();
    assert_eq!(o.exit, Exit::Usage);
    assert!(o.stderr.contains("already selected"), "{}", o.stderr);
}

#[test]
fn a_dry_run_stops_after_the_confirmation() {
    let (mut case, _) = one_stick_case(B::Done);
    case.args.dry_run = true;
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok);
    assert_eq!(o.spawned, 0);
    assert_eq!(o.history.len(), 0);
    assert!(o.stdout.contains("Dry run"));
}

/// A large device: the sda-sized disk is resized so the gate says `LargeNeedsAck`.
fn large_case(ack: bool, link: ScriptLink) -> (Case, String) {
    let mut s = sticks();
    s.block_devices
        .iter_mut()
        .find(|b| b.name == "sdc")
        .unwrap()
        .size_sectors = 2_000_000_000_000 / 512;
    let tag = entries(&s)
        .iter()
        .find(|e| e.device.platform.kernel_name == "sdc")
        .unwrap()
        .device
        .display_tag
        .clone();
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    if ack {
        a.ack_large = vec![suffix(&tag)];
    }
    (Case::new(s, a, link), tag)
}

#[test]
fn a_large_device_without_ack_large_is_exit_2_before_the_helper() {
    let (case, _) = large_case(false, ScriptLink::new(vec![B::Done]));
    let o = case.run();
    assert_eq!(o.exit, Exit::Usage);
    assert_eq!(o.spawned, 0);
    assert!(o.stderr.contains("--ack-large"), "{}", o.stderr);
    assert_eq!(o.history.len(), 0);
}

#[test]
fn ack_large_reaches_the_helper_only_for_the_large_device() {
    let (case, _) = large_case(true, ScriptLink::new(vec![B::Done]));
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok, "{}{}", o.stdout, o.stderr);
    let ClientMsg::Plan { jobs, .. } = &o.sent[1] else {
        panic!("{:?}", o.sent)
    };
    assert!(jobs[0].ack_large);
    let (mut case, _) = one_stick_case(B::Done);
    case.args.ack_large = vec![];
    let o = case.run();
    let ClientMsg::Plan { jobs, .. } = &o.sent[1] else {
        panic!()
    };
    assert!(!jobs[0].ack_large);
}

#[test]
fn ctrl_c_in_the_grace_period_starts_no_write() {
    let (case, _) = one_stick_case(B::Done);
    let token = case.cancel.clone();
    *case.clock.on_sleep.borrow_mut() = Some(Box::new(move |n| {
        if n == 25 {
            token.trip();
        }
    }));
    let o = case.run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(kinds(&o), ["hello", "plan", "bye"]);
    assert_eq!(outcomes(&o), ["cancelled"]);
    assert_eq!(o.history[0]["bytes_written"], 0);
    assert!(o.stdout.contains("Cancelled before any write"));
}

#[test]
fn ctrl_c_mid_wipe_cancels_every_job_and_waits_for_them() {
    let s = sticks();
    let t = tags(&s);
    let mut a = args(&[suffix(&t[0]), suffix(&t[1])]);
    a.confirm = vec![suffix(&t[0]), suffix(&t[1])];
    let mut link = ScriptLink::new(vec![B::Hang, B::Hang]);
    let case_token = blankslate::cancel::CancelToken::new();
    let token = case_token.clone();
    let mut seen = 0;
    link.on_recv = Some(Box::new(move |m| {
        if matches!(m, blankslate_core::protocol::HelperMsg::Progress { .. }) {
            seen += 1;
            if seen == 2 {
                token.trip();
                token.trip(); // a second Ctrl-C while waiting
            }
        }
    }));
    let mut case = Case::new(s, a, link);
    case.cancel = case_token;
    let o = case.run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(kinds(&o), ["hello", "plan", "start", "cancel", "bye"]);
    assert!(matches!(
        &o.sent[3],
        ClientMsg::Cancel {
            target: CancelTarget::All,
            ..
        }
    ));
    assert_eq!(outcomes(&o), ["cancelled", "cancelled"]);
    assert_eq!(o.history[0]["bytes_written"], 5);
    assert!(o.stdout.contains("Still waiting"), "{}", o.stdout);
}

#[test]
fn a_helper_that_cannot_be_authorised_is_exit_4_and_recorded_failed() {
    let s = sticks();
    let tag = tags(&s).remove(0);
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    let o = Case::new(s, a, ScriptLink::failing(blankslate_core::Error::NotAuthorised)).run();
    assert_eq!(o.exit, Exit::NotAuthorised);
    assert_eq!(outcomes(&o), ["failed"]);
    assert!(o.stderr.contains("not authorised"));
}

#[test]
fn a_helper_that_dies_mid_wipe_fails_every_open_job_with_exit_1() {
    let (case, _) = one_stick_case(B::Die);
    let o = case.run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(outcomes(&o), ["failed"]);
    assert!(o.history[0]["reason"].as_str().unwrap().contains("helper"));
}

#[test]
fn json_stdout_is_only_schema_1_events_in_order_and_chrome_goes_to_stderr() {
    let (mut case, _) = one_stick_case(B::Done);
    case.args.json = true;
    case.grace = 2;
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok);
    let events: Vec<serde_json::Value> = o.stdout.lines().map(|l| serde_json::from_str(l).expect(l)).collect();
    assert!(events.iter().all(|e| e["schema"] == 1));
    let names: Vec<&str> = events.iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "plan",
            "countdown",
            "countdown",
            "start",
            "progress",
            "finished",
            "summary"
        ]
    );
    assert!(o.stderr.contains("About to erase"));
    assert!(!o.stdout.contains("About to erase"));
    assert_eq!(events.last().unwrap()["exit"], 0);
    support::with_snapshots(|| insta::assert_snapshot!("wipe_json_stream", o.stdout));
}

#[test]
fn interactive_confirmation_takes_the_count_the_suffix_or_refuses() {
    for (input, exit) in [
        ("1\n", Exit::Ok),
        ("\n", Exit::Usage),
        ("2\n", Exit::Usage),
        ("", Exit::Usage),
    ] {
        let (mut case, _) = one_stick_case(B::Done);
        case.interactive = true;
        case.args.yes = false;
        case.args.confirm = vec![];
        case.input = input.into();
        let o = case.run();
        assert_eq!(o.exit, exit, "{input:?}: {}", o.stderr);
        assert_eq!(o.spawned, usize::from(exit == Exit::Ok));
    }
    let (mut case, tag) = one_stick_case(B::Done);
    case.interactive = true;
    case.args.yes = false;
    case.args.confirm = vec![];
    case.input = format!("{}\n", suffix(&tag));
    assert_eq!(case.run().exit, Exit::Ok);
}

#[test]
fn interactive_confirmation_with_confirm_flags_but_no_yes_is_a_usage_error() {
    let (mut case, _) = one_stick_case(B::Done);
    case.interactive = true;
    case.args.yes = false;
    let o = case.run();
    assert_eq!(o.exit, Exit::Usage);
}

#[test]
fn interactive_json_prompts_on_stderr_and_keeps_stdout_clean() {
    let (mut case, _) = one_stick_case(B::Done);
    case.interactive = true;
    case.args.yes = false;
    case.args.confirm = vec![];
    case.args.json = true;
    case.grace = 1;
    case.input = "1\n".into();
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok);
    assert!(o.stderr.contains("Type 1"));
    assert!(
        o.stdout
            .lines()
            .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok())
    );
}

#[test]
fn a_large_device_needs_large_typed_when_interactive() {
    for (input, exit) in [
        ("1\nlarge\n", Exit::Ok),
        ("1\nyes\n", Exit::Usage),
        ("1\n", Exit::Usage),
    ] {
        let (mut case, _) = large_case(false, ScriptLink::new(vec![B::Done]));
        case.interactive = true;
        case.args.yes = false;
        case.args.confirm = vec![];
        case.input = input.into();
        let o = case.run();
        assert_eq!(o.exit, exit, "{input:?}: {}", o.stderr);
        if exit == Exit::Ok {
            let ClientMsg::Plan { jobs, .. } = &o.sent[1] else {
                panic!()
            };
            assert!(jobs[0].ack_large);
        }
    }
}

#[test]
fn human_output_off_a_terminal_is_one_line_per_phase() {
    let (mut case, _) = one_stick_case(B::Done);
    case.grace = 1;
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok);
    support::with_snapshots(|| insta::assert_snapshot!("wipe_human_completed", o.stdout));
}

#[test]
fn human_output_on_a_terminal_redraws_one_block() {
    let (mut case, _) = one_stick_case(B::Done);
    case.out_tty = true;
    case.grace = 1;
    let o = case.run();
    assert_eq!(o.exit, Exit::Ok);
    assert!(o.stdout.contains("\x1b[1A"), "{:?}", o.stdout);
    assert!(
        o.stdout.contains("waiting") && o.stdout.contains("completed"),
        "{:?}",
        o.stdout
    );
}

#[test]
fn human_summary_for_a_mixed_run() {
    let s = sticks();
    let t = tags(&s);
    let mut a = args(&[suffix(&t[0]), suffix(&t[1])]);
    a.confirm = vec![suffix(&t[0]), suffix(&t[1])];
    a.method = Method::Random;
    a.verify = None;
    let mut c = Case::new(s, a, ScriptLink::new(vec![B::BadRanges, B::Failed]));
    c.grace = 1;
    let o = c.run();
    assert_eq!(o.history[0]["method"], "random");
    assert_eq!(o.history[0]["verify"], "full");
    support::with_snapshots(|| insta::assert_snapshot!("wipe_human_mixed", o.stdout));
    let _ = Verify::Full;
}

#[test]
fn json_gate_refusal_puts_a_refused_event_on_stdout_and_exits_3() {
    let s = support::load("usb-stick-mounted");
    let e = entries(&s)
        .into_iter()
        .find(|e| e.device.fingerprint.serial.is_some() && e.device.display_tag.contains("4F2A"))
        .unwrap();
    let mut a = args(&[suffix(&e.device.display_tag)]);
    a.json = true;
    let o = Case::new(s, a, ScriptLink::new(vec![])).run();
    assert_eq!(o.exit, Exit::Refused);
    assert_eq!(o.spawned, 0);
    let events: Vec<serde_json::Value> = o.stdout.lines().map(|l| serde_json::from_str(l).expect(l)).collect();
    assert_eq!(events.len(), 1, "{}", o.stdout);
    assert_eq!(events[0]["schema"], 1);
    assert_eq!(events[0]["event"], "refused");
    assert_eq!(events[0]["stage"], "gate");
    assert_eq!(events[0]["display_tag"], e.device.display_tag.as_str());
    assert!(events[0]["reason"].as_str().unwrap().contains("mounted"));
}

#[test]
fn ctrl_c_while_waiting_for_ready_cancels_without_a_plan() {
    let (mut case, _) = one_stick_case(B::Done);
    case.trip_on_spawn = true;
    let o = case.run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(kinds(&o), ["hello", "bye"]);
    assert_eq!(outcomes(&o), ["cancelled"]);
    assert_eq!(o.history[0]["bytes_written"], 0);
}

#[test]
fn ctrl_c_while_waiting_for_accepted_starts_no_write() {
    let (mut case, _) = one_stick_case(B::Done);
    let token = case.cancel.clone();
    case.link.as_mut().unwrap().on_recv = Some(Box::new(move |m| {
        if matches!(m, blankslate_core::protocol::HelperMsg::Ready { .. }) {
            token.trip();
        }
    }));
    let o = case.run();
    assert_eq!(o.exit, Exit::Failed);
    assert_eq!(kinds(&o), ["hello", "plan", "bye"]);
    assert_eq!(outcomes(&o), ["cancelled"]);
    assert_eq!(o.history[0]["bytes_written"], 0);
}

#[test]
fn a_notice_on_a_terminal_clears_the_live_block_first() {
    let s = sticks();
    let t = tags(&s);
    let mut a = args(&[suffix(&t[0]), suffix(&t[1])]);
    a.confirm = vec![suffix(&t[0]), suffix(&t[1])];
    let mut link = ScriptLink::new(vec![B::Hang, B::Hang]);
    let token = blankslate::cancel::CancelToken::new();
    let t2 = token.clone();
    let mut seen = 0;
    link.on_recv = Some(Box::new(move |m| {
        if matches!(m, blankslate_core::protocol::HelperMsg::Progress { .. }) {
            seen += 1;
            if seen == 2 {
                t2.trip();
            }
        }
    }));
    let mut case = Case::new(s, a, link);
    case.cancel = token;
    case.out_tty = true;
    case.grace = 1;
    let o = case.run();
    let at = o.stdout.find("Cancelling every job").expect(&o.stdout);
    assert!(o.stdout[..at].ends_with("\x1b[2A\x1b[J\n"), "{:?}", &o.stdout[..at]);
}
