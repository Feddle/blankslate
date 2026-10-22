//! The helper process (PRD §3.1): JSON lines on stdin and stdout, nothing on disk, nothing on stderr.
//! Started by the caller through `pkexec`; it trusts nothing the caller says (see `session`).

use std::io::{self, BufReader};
use std::process::ExitCode;

use blankslate_core::platform;
use blankslate_helper::session::{End, Session, SystemOpener, spawn_reader};

fn main() -> ExitCode {
    // The helper's own path feeds the `running_from` rule: a device holding this binary is refused.
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::from(2);
    };
    let platform = platform::current_with_helper(exe);
    let session = Session {
        platform: &platform,
        opener: &SystemOpener,
        helper_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    let input = spawn_reader(BufReader::new(io::stdin()));
    let mut out = io::stdout().lock();
    match session.run(&input, &mut out) {
        End::Bye => ExitCode::SUCCESS,
        End::CallerGone | End::OutputClosed => ExitCode::from(3),
        End::ProtocolError => ExitCode::from(4),
        End::SystemError => ExitCode::from(5),
    }
}
