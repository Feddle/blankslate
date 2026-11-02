#![allow(dead_code, unused_imports)]
//! Runs `wipe::run` in-process against a fixture snapshot and a scripted helper: no terminal, no signal, no `/dev`.

use std::cell::{Cell, RefCell};
use std::io::Cursor;

use blankslate::cancel::CancelToken;
use blankslate::exit::Exit;
use blankslate::link::HelperLink;
use blankslate::list::{Entry, build};
use blankslate::wipe::{self, Args, Env, Format};
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::protocol::{ClientMsg, Method, Verify};
use blankslate_core::{Error, SystemSnapshot};

// The scripted helper and the fake clock are the core's test kit too; one copy serves both crates.
#[path = "../../../core/tests/common/script.rs"]
mod script;
pub use script::{B, FakeClock, Recv2, ScriptLink, report};

pub struct FixturePlatform(pub SystemSnapshot);

impl Platform for FixturePlatform {
    fn snapshot(&self) -> blankslate_core::Result<SystemSnapshot> {
        Ok(self.0.clone())
    }
    fn watch(&self, _tx: std::sync::mpsc::Sender<PlatformEvent>) -> blankslate_core::Result<WatchHandle> {
        Err(Error::Monitor("fixture".into()))
    }
    fn unmount(&self, _: &blankslate_core::Device) -> blankslate_core::Result<Vec<String>> {
        Err(Error::Io("wipe tests unmount nothing".into()))
    }
}

pub struct Out {
    pub exit: Exit,
    pub stdout: String,
    pub stderr: String,
    pub sent: Vec<ClientMsg>,
    pub spawned: usize,
    pub history: Vec<serde_json::Value>,
}

pub struct Case {
    pub snapshot: SystemSnapshot,
    pub args: Args,
    pub link: Option<ScriptLink>,
    pub interactive: bool,
    pub out_tty: bool,
    pub input: String,
    pub cancel: CancelToken,
    pub clock: FakeClock,
    pub grace: u64,
    /// Trip the cancel token as the helper is spawned: a Ctrl-C while waiting for `Ready`.
    pub trip_on_spawn: bool,
}

pub fn args(devices: &[String]) -> Args {
    Args {
        devices: devices.to_vec(),
        method: Method::Zero,
        verify: Some(Verify::Full),
        format: Format::None,
        label: None,
        dry_run: false,
        yes: true,
        confirm: vec![],
        ack_large: vec![],
        json: false,
    }
}

impl Case {
    pub fn new(snapshot: SystemSnapshot, args: Args, link: ScriptLink) -> Self {
        Self {
            snapshot,
            args,
            link: Some(link),
            interactive: false,
            out_tty: false,
            input: String::new(),
            cancel: CancelToken::new(),
            clock: FakeClock::new(),
            grace: 5,
            trip_on_spawn: false,
        }
    }

    pub fn run(mut self) -> Out {
        let dir = std::env::temp_dir().join(format!(
            "bs-wipe-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let history = dir.join("blankslate/history.jsonl");
        let sent = self.link.as_ref().map(|l| l.sent.clone()).unwrap_or_default();
        let link = RefCell::new(self.link.take());
        let spawned = Cell::new(0usize);
        let platform = FixturePlatform(self.snapshot.clone());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut input = Cursor::new(self.input.clone().into_bytes());
        let spawn = || {
            spawned.set(spawned.get() + 1);
            if self.trip_on_spawn {
                self.cancel.trip();
            }
            let l = link.borrow_mut().take().expect("spawned once");
            Ok(Box::new(l) as Box<dyn HelperLink>)
        };
        let exit = {
            let mut env = Env {
                platform: &platform,
                spawn: &spawn,
                cancel: &self.cancel,
                clock: &self.clock,
                input: &mut input,
                out: &mut out,
                err: &mut err,
                interactive: self.interactive,
                out_tty: self.out_tty,
                history: Some(history.clone()),
                hostname: "testhost".into(),
                grace_secs: self.grace,
            };
            wipe::run(&mut env, &self.args)
        };
        let lines = std::fs::read_to_string(&history).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        Out {
            exit,
            stdout: String::from_utf8(out).unwrap(),
            stderr: String::from_utf8(err).unwrap(),
            sent: sent.borrow().clone(),
            spawned: spawned.get(),
            history: lines.lines().map(|l| serde_json::from_str(l).unwrap()).collect(),
        }
    }
}

static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The entries of a fixture, as the CLI lists them (removable first).
pub fn entries(snapshot: &SystemSnapshot) -> Vec<Entry> {
    let l = build(snapshot);
    l.removable.into_iter().chain(l.protected).collect()
}

pub fn suffix(tag: &str) -> String {
    blankslate::confirm::suffix(tag)
}
