//! `blankslate history`: filters, `--json` shape, unknown schemas, and the log a wipe leaves behind.

mod support;

use blankslate::exit::Exit;
use blankslate::history_cmd::run;
use blankslate_core::history::{self, Outcome, Record};
use blankslate_core::protocol::{Method, Verify, VerifyOutcome};

fn record(tag: &str, serial: Option<&str>, outcome: Outcome, secs: i64) -> Record {
    let snap = support::load("usb-stick-mounted");
    let mut fingerprint = blankslate_core::discover(&snap).into_iter().next().unwrap().fingerprint;
    fingerprint.serial = serial.map(str::to_string);
    fingerprint.by_id = None;
    Record {
        schema: history::SCHEMA,
        job_id: 1,
        started: history::rfc3339(secs),
        ended: history::rfc3339(secs + 60),
        display_tag: tag.into(),
        fingerprint,
        method: Method::Zero,
        verify: Verify::Full,
        verify_result: Some(VerifyOutcome::Passed),
        outcome,
        reason: None,
        bytes_written: 32_000_000_000,
        bad_ranges: vec![],
        discard_secure: None,
        app_version: "0.0.0".into(),
        hostname: "host".into(),
    }
}

fn file(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bs-histcmd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("blankslate/history.jsonl")
}

fn seed(path: &std::path::Path) {
    history::append(
        path,
        &record(
            "SanDisk Ultra 32 GB · ...4F2A",
            Some("S1"),
            Outcome::Completed,
            1_800_000_000,
        ),
    )
    .unwrap();
    history::append(
        path,
        &record("Kingston 16 GB · ...9C1B", None, Outcome::Cancelled, 1_800_001_000),
    )
    .unwrap();
}

fn call(path: Option<&std::path::Path>, json: bool, device: Option<&str>) -> (Exit, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(path, json, device, &mut out, &mut err);
    (exit, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn lists_every_job_oldest_first_and_filters_by_tag_or_serial() {
    let p = file("list");
    seed(&p);
    let (exit, out, _) = call(Some(&p), false, None);
    assert_eq!(exit, Exit::Ok);
    support::with_snapshots(|| insta::assert_snapshot!("history_human", out));
    for q in ["4F2A", "S1"] {
        let (_, out, _) = call(Some(&p), false, Some(q));
        assert_eq!(out.lines().count(), 1, "{q}: {out}");
        assert!(out.contains("completed"));
    }
    let (exit, out, _) = call(Some(&p), false, Some("9c1b"));
    assert_eq!((exit, out.lines().count()), (Exit::Ok, 1));
    let (_, out, _) = call(Some(&p), false, Some("nothing"));
    assert_eq!(out.trim(), "No wipes recorded.");
}

#[test]
fn json_is_schema_1_jobs_and_filtered() {
    let p = file("json");
    seed(&p);
    let (_, out, _) = call(Some(&p), true, None);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["schema"], 1);
    assert_eq!(v["jobs"].as_array().unwrap().len(), 2);
    assert_eq!(v["jobs"][0]["schema"], 1);
    support::with_snapshots(|| insta::assert_snapshot!("history_json", out));
    let (_, out, _) = call(Some(&p), true, Some("S1"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["jobs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn lines_of_another_schema_are_skipped_and_counted_on_stderr() {
    let p = file("skip");
    seed(&p);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&p)
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"{\"schema\":2,\"x\":1}\ngarbage\n"))
        .unwrap();
    let (exit, out, err) = call(Some(&p), true, None);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["jobs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(err.contains("skipped 2"), "{err}");
}

#[test]
fn a_missing_log_is_an_empty_history_and_no_home_is_a_system_error() {
    let (exit, out, _) = call(Some(&file("none")), false, None);
    assert_eq!((exit, out.trim()), (Exit::Ok, "No wipes recorded."));
    let (exit, _, err) = call(None, false, None);
    assert_eq!(exit, Exit::Discovery);
    assert!(err.contains("HOME"));
}
