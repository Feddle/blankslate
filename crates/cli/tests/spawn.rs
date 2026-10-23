//! The CLI against a real child process: the scripted `fake-helper` binary, started the way the real helper is
//! (`HelperConn::spawn`, which makes it ignore SIGINT). Only with `test-devices`, which `scripts/verify` runs.
#![cfg(feature = "test-devices")]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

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
    let accepted: Vec<_> = (1..=jobs)
        .map(|i| serde_json::json!({"v":1,"type":"accepted","job_id":i}))
        .collect();
    let finished: Vec<_> = (1..=jobs).map(done).collect();
    scripted(
        name,
        &serde_json::json!({"rules":[{"on":"plan","send":accepted},{"on":"start","send":finished}]}),
    )
}

/// Like [`wrapper`] with any script.
fn scripted(name: &str, script: &serde_json::Value) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bs-fake-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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

#[test]
fn the_helper_ignores_sigint_so_a_terminal_ctrl_c_does_not_stop_it() {
    let mut conn = HelperConn::spawn(&Launch::Direct {
        path: wrapper("sigint", 1),
    })
    .unwrap();
    conn.send(&ClientMsg::hello("test")).unwrap();
    let Some(HelperMsg::Ready { helper_version, .. }) = conn.recv().unwrap() else {
        panic!("no ready")
    };
    assert_eq!(helper_version, "ignores_sigint=true");
    conn.send(&ClientMsg::bye()).unwrap();
}

/// The pid of our child process named `fake-helper` that was started with `script` as its `FAKE_HELPER_SCRIPT`, once it
/// has exec'd. The tests in this file are threads of one process, so the parent pid alone also matches a sibling
/// test's helper (which may have exited already).
fn helper_pid(script: &Path) -> Option<String> {
    let me = std::process::id().to_string();
    let want = format!("FAKE_HELPER_SCRIPT={}", script.display());
    for _ in 0..200 {
        for e in std::fs::read_dir("/proc").unwrap().flatten() {
            let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
                continue;
            };
            let Some((head, rest)) = stat.rsplit_once(')') else {
                continue;
            };
            if !head.ends_with("(fake-helper") || rest.split_whitespace().nth(1) != Some(me.as_str()) {
                continue;
            }
            let Ok(environ) = std::fs::read(e.path().join("environ")) else {
                continue;
            };
            if environ.split(|b| *b == 0).any(|var| var == want.as_bytes()) {
                return Some(e.file_name().to_string_lossy().into_owned());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    None
}

#[test]
fn a_real_sigint_at_the_helper_still_ends_in_a_cancelled_job() {
    let snap = support::load("serialless-sticks-one-path");
    let tag = entries(&snap)
        .into_iter()
        .find(|e| e.device.platform.kernel_name == "sdb")
        .unwrap()
        .device
        .display_tag;
    let mut a = args(&[suffix(&tag)]);
    a.confirm = vec![suffix(&tag)];
    let report = serde_json::json!({"bytes_done":7,"phase":null,"bytes_written":7,"bad_ranges":[],
        "discard_secure":null,"verify":{"result":"skipped"},"peak_bytes":0});
    let helper = scripted(
        "cancel",
        &serde_json::json!({"rules":[
            {"on":"plan","send":[{"v":1,"type":"accepted","job_id":1}]},
            {"on":"cancel","send":[{"v":1,"type":"finished","job_id":1,"result":{"outcome":"cancelled","report":report}}]}]}),
    );
    let history = std::env::temp_dir().join(format!("bs-sigint-hist-{}/h.jsonl", std::process::id()));
    let _ = std::fs::remove_dir_all(history.parent().unwrap());
    let token = CancelToken::new();
    let t = token.clone();
    // What a terminal Ctrl-C does to the foreground group: SIGINT at the helper, and the CLI's handler trips.
    // The token is tripped whatever happens to the kill, so a failure fails the test below instead of hanging `run`.
    let script = helper.with_file_name("script.json");
    let killer = std::thread::spawn(move || {
        let killed = (|| {
            let pid = helper_pid(&script).ok_or("no fake-helper child with this test's script")?;
            std::thread::sleep(std::time::Duration::from_millis(300));
            let st = std::process::Command::new("kill")
                .args(["-INT", &pid])
                .status()
                .map_err(|e| format!("kill: {e}"))?;
            if st.success() {
                Ok(())
            } else {
                Err(format!("kill -INT {pid}: {st}"))
            }
        })();
        std::thread::sleep(std::time::Duration::from_millis(200));
        t.trip();
        killed
    });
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
            cancel: &token,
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
    killer.join().unwrap().expect("the SIGINT reached this test's helper");
    assert_eq!(exit, Exit::Failed, "{}", String::from_utf8_lossy(&err));
    let lines = std::fs::read_to_string(&history).unwrap();
    assert!(lines.contains("\"outcome\":\"cancelled\""), "{lines}");
    assert!(lines.contains("\"bytes_written\":7"), "{lines}");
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
