//! The built helper binary over real pipes (PRD §3.1). These paths never reach a snapshot and never touch `/dev`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use blankslate_core::protocol::{ClientMsg, HelperMsg, MAX_LINE, encode, parse_helper};

fn helper_path() -> PathBuf {
    // Cargo sets this for integration tests at run time as well; read it then, because a test binary reused from
    // another worktree would otherwise carry that worktree's path (CLAUDE.md).
    PathBuf::from(std::env::var("CARGO_BIN_EXE_blankslate-helper").expect("cargo sets CARGO_BIN_EXE_blankslate-helper"))
}

fn spawn() -> (Child, ChildStdin, BufReader<ChildStdout>) {
    let mut child = Command::new(helper_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    (child, stdin, stdout)
}

fn recv(out: &mut BufReader<ChildStdout>) -> HelperMsg {
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    parse_helper(line.trim_end().as_bytes()).unwrap_or_else(|e| panic!("{e}: {line:?}"))
}

fn send(stdin: &mut ChildStdin, msg: &ClientMsg) {
    stdin.write_all(encode(msg).as_bytes()).unwrap();
    stdin.flush().unwrap();
}

#[test]
fn hello_ready_bye_exits_zero_and_says_nothing_on_stderr() {
    let (child, mut stdin, mut out) = spawn();
    send(&mut stdin, &ClientMsg::hello("test"));
    assert_eq!(recv(&mut out), HelperMsg::ready(env!("CARGO_PKG_VERSION")));
    send(&mut stdin, &ClientMsg::bye());
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn an_over_long_line_gets_an_error_and_a_non_zero_exit() {
    let (mut child, mut stdin, mut out) = spawn();
    let mut line = vec![b'x'; MAX_LINE + 1];
    line.push(b'\n');
    stdin.write_all(&line).unwrap();
    stdin.flush().unwrap();
    assert!(matches!(recv(&mut out), HelperMsg::Error { .. }));
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(4));
}

#[test]
fn start_before_plan_gets_an_error_and_a_non_zero_exit() {
    let (mut child, mut stdin, mut out) = spawn();
    send(&mut stdin, &ClientMsg::hello("test"));
    assert!(matches!(recv(&mut out), HelperMsg::Ready { .. }));
    send(&mut stdin, &ClientMsg::start());
    assert!(matches!(recv(&mut out), HelperMsg::Error { .. }));
    assert_eq!(child.wait().unwrap().code(), Some(4));
}

#[test]
fn end_of_input_without_bye_exits_non_zero() {
    let (mut child, mut stdin, mut out) = spawn();
    send(&mut stdin, &ClientMsg::hello("test"));
    assert!(matches!(recv(&mut out), HelperMsg::Ready { .. }));
    drop(stdin);
    assert_eq!(child.wait().unwrap().code(), Some(3));
}
