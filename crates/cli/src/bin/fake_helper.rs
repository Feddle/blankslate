//! A scripted stand-in for `blankslate-helper`, for the end-to-end wipe tests (PRD §11). Built only with
//! `test-devices`; it opens no device and decides nothing: it answers each message from the script in
//! `$FAKE_HELPER_SCRIPT`, `{"rules": [{"on": "hello", "send": [<helper message>, ...]}, ...]}`, using the first rule for
//! that message type that has not been used. Its `Ready` says whether it ignores SIGINT, so a test can check that a terminal Ctrl-C would not stop it.

use std::io::{BufRead, Write};

use blankslate_core::protocol::{HelperMsg, encode, parse_client, parse_helper};
use serde_json::Value;

/// Whether SIGINT (bit 2 of `SigIgn`) is ignored.
fn ignores_sigint() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let m = s.lines().find_map(|l| l.strip_prefix("SigIgn:"))?;
            u64::from_str_radix(m.trim(), 16).ok()
        })
        .is_some_and(|m| m & 2 != 0)
}

fn main() {
    let path = std::env::var("FAKE_HELPER_SCRIPT").expect("FAKE_HELPER_SCRIPT");
    let script: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("script")).expect("script json");
    let mut rules: Vec<(String, Vec<Value>, bool)> = script["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|r| {
            (
                r["on"].as_str().expect("on").to_string(),
                r["send"].as_array().cloned().unwrap_or_default(),
                false,
            )
        })
        .collect();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = parse_client(line.as_bytes()) else {
            let _ = out.write_all(encode(&HelperMsg::error("bad message")).as_bytes());
            break;
        };
        let kind = serde_json::to_value(&msg).expect("serialises")["type"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if kind == "hello" {
            let ready = HelperMsg::ready(format!("ignores_sigint={}", ignores_sigint()));
            let _ = out.write_all(encode(&ready).as_bytes());
        }
        if let Some(rule) = rules.iter_mut().find(|r| !r.2 && r.0 == kind) {
            rule.2 = true;
            for v in &rule.1 {
                let m = parse_helper(v.to_string().as_bytes()).expect("script message is a helper message");
                let _ = out.write_all(encode(&m).as_bytes());
            }
        }
        let _ = out.flush();
        if kind == "bye" {
            break;
        }
    }
}
