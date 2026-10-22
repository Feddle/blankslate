//! The CLI against a real child process: the scripted `fake-helper` binary, started the way the real helper is
//! (`HelperConn::spawn`, which gives it its own process group). Only with `test-devices`, which `scripts/verify` runs.
#![cfg(feature = "test-devices")]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use blankslate::cancel::CancelToken;
use blankslate::exit::Exit;
use blankslate::link::{HelperLink, Threaded};
use blankslate::wipe::{Env, SystemClock, run};
use blankslate_core::platform::{HelperConn, Launch};
use blankslate_core::protocol::{ClientMsg, HelperMsg};
use support::harness::{FixturePlatform, args, entries, suffix};

/// `target/<profile>/fake-helper`, found from this test binary (`target/<profile>/deps/spawn-<hash>`) at run time.
fn fake_helper() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().parent().unwrap().join("fake-helper");
    assert!(
        path.exists(),
        "{} is missing: build with --features test-devices",
        path.display()
    );
    path
}

fn done(i: usize) -> serde_json::Value {
    serde_json::json!({"v":1,"type":"finished","job_id":i,"result":{"outcome":"done","report":{
        "bytes_done":10,"phase":null,"bytes_written":10,"bad_ranges":[],"discard_secure":null,
        "verify":{"result":"passed"},"peak_bytes":0}}})
}

/// An executable that runs the fake helper with a script: `Launch::Direct` takes a program, not environment.
fn wrapper(name: &str, jobs: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bs-fake-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let accepted: Vec<_> = (1..=jobs)
        .map(|i| serde_json::json!({"v":1,"type":"accepted","job_id":i}))
        .collect();
    let finished: Vec<_> = (1..=jobs).map(done).collect();
    let script = serde_json::json!({"rules":[{"on":"plan","send":accepted},{"on":"start","send":finished}]});
    std::fs::write(dir.join("script.json"), script.to_string()).unwrap();
    let sh = dir.join("helper.sh");
    std::fs::write(
        &sh,
        format!(
            "#!/bin/sh\nFAKE_HELPER_SCRIPT={} exec {}\n",
            dir.join("script.json").display(),
            fake_helper().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh
}

fn pgrp_of(stat: &str) -> String {
    stat.rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .nth(2)
        .unwrap()
        .to_string()
}

#[test]
fn the_helper_runs_in_its_own_process_group_so_a_terminal_ctrl_c_does_not_reach_it() {
    let mut conn = HelperConn::spawn(&Launch::Direct {
        path: wrapper("pgrp", 1),
    })
    .unwrap();
    conn.send(&ClientMsg::hello("test")).unwrap();
    let Some(HelperMsg::Ready { helper_version, .. }) = conn.recv().unwrap() else {
        panic!("no ready")
    };
    let field = |k: &str| {
        helper_version
            .split_whitespace()
            .find_map(|w| w.strip_prefix(k))
            .unwrap()
            .to_string()
    };
    let ours = pgrp_of(&std::fs::read_to_string("/proc/self/stat").unwrap());
    assert_eq!(field("parent_pgrp="), ours, "{helper_version}");
    assert_ne!(field("pgrp="), ours, "{helper_version}");
    conn.send(&ClientMsg::bye()).unwrap();
}

#[test]
fn a_wipe_through_a_real_child_process_completes_and_is_recorded() {
    let snap = support::load("serialless-sticks-one-path");
    let tag = entries(&snap)
        .into_iter()
        .find(|e| e.device.platform.kernel_name == "sdb")
        .unwrap()
        .device
        .display_tag;
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    let helper = wrapper("run", 1);
    let history = std::env::temp_dir().join(format!("bs-spawn-hist-{}/h.jsonl", std::process::id()));
    let _ = std::fs::remove_dir_all(history.parent().unwrap());
    let platform = FixturePlatform(snap);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let spawn = || {
        HelperConn::spawn(&Launch::Direct { path: helper.clone() })
            .map(|c| Box::new(Threaded::new(c)) as Box<dyn HelperLink>)
    };
    let exit = run(
        &mut Env {
            platform: &platform,
            spawn: &spawn,
            cancel: &CancelToken::new(),
            clock: &SystemClock::new(),
            input: &mut std::io::empty(),
            out: &mut out,
            err: &mut err,
            interactive: false,
            out_tty: false,
            history: Some(history.clone()),
            hostname: "h".into(),
            grace_secs: 0,
        },
        &a,
    );
    assert_eq!(
        exit,
        Exit::Ok,
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    let lines = std::fs::read_to_string(&history).unwrap();
    assert_eq!(lines.lines().count(), 1);
    assert!(lines.contains("\"outcome\":\"completed\""));
}
