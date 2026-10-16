//! `blankslate list` as a function of a [`Platform`] and two sinks, so every path (including `--watch` and the exit
//! codes) is tested with a fake platform and no udev.

use std::io::{self, ErrorKind, Write};
use std::sync::mpsc;

use blankslate_core::platform::Platform;

use crate::list::{DeviceList, build, render_human, render_json};

/// Exit code for "discovery failed". PRD §8 assigns 4 to "not authorised" for the wipe commands; the two clash and M1
/// settles it when it adds the full exit-code list.
pub const EXIT_DISCOVERY: u8 = 4;
/// Exit code for any other failure (an unwritable stdout).
pub const EXIT_FAILED: u8 = 1;

#[derive(Debug, Clone, Copy, Default)]
pub struct Opts {
    pub all: bool,
    pub json: bool,
    pub watch: bool,
}

#[derive(Debug)]
pub enum CliError {
    /// A snapshot or the hotplug monitor could not be had, or the monitor stopped.
    Discovery(String),
    /// Writing the output failed.
    Io(io::Error),
}

impl CliError {
    /// The process exit code. A closed pipe (`... --watch | head -1`) is the reader's choice, not a failure.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            CliError::Discovery(_) => EXIT_DISCOVERY,
            CliError::Io(e) if e.kind() == ErrorKind::BrokenPipe => 0,
            CliError::Io(_) => EXIT_FAILED,
        }
    }

    /// What to print on stderr, if anything.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        match self {
            CliError::Discovery(m) => Some(m.clone()),
            CliError::Io(e) if e.kind() == ErrorKind::BrokenPipe => None,
            CliError::Io(e) => Some(format!("write failed: {e}")),
        }
    }
}

impl From<io::Error> for CliError {
    fn from(e: io::Error) -> Self {
        CliError::Io(e)
    }
}

fn discovery<T, E: std::fmt::Display>(r: Result<T, E>) -> Result<T, CliError> {
    r.map_err(|e| CliError::Discovery(e.to_string()))
}

fn print(list: &DeviceList, opts: Opts, out: &mut impl Write) -> io::Result<()> {
    if opts.json {
        // Streamed output is one JSON object per line.
        writeln!(out, "{}", render_json(list, opts.watch))?;
    } else {
        write!(out, "{}", render_human(list, opts.all))?;
    }
    out.flush()
}

/// Lists once, or with `--watch` lists again on every hotplug change until the process is interrupted.
pub fn run<P: Platform>(platform: &P, opts: Opts, out: &mut impl Write, err: &mut impl Write) -> Result<(), CliError> {
    if !opts.watch {
        let snapshot = discovery(platform.snapshot())?;
        print(&build(&snapshot), opts, out)?;
        return Ok(());
    }
    // Watch first, then take the first snapshot: a device plugged in between is then a queued event, not a miss.
    let (tx, rx) = mpsc::channel();
    let _watch = discovery(platform.watch(tx))?;
    let snapshot = discovery(platform.snapshot())?;
    print(&build(&snapshot), opts, out)?;
    loop {
        if rx.recv().is_err() {
            return Err(CliError::Discovery("the hotplug monitor stopped".into()));
        }
        while rx.try_recv().is_ok() {}
        match platform.snapshot() {
            Ok(snapshot) => {
                if !opts.json {
                    writeln!(out)?;
                }
                print(&build(&snapshot), opts, out)?;
            }
            Err(e) => writeln!(err, "blankslate: {e}")?,
        }
    }
}
