//! `blankslate list` as a function of a [`Platform`] and two sinks, so every path (including `--watch` and the exit
//! codes) is tested with a fake platform and no udev.

use std::io::{self, ErrorKind, Write};
use std::sync::mpsc;

use blankslate_core::platform::Platform;

use crate::exit::Exit;
use crate::list::{DeviceList, build, render_human, render_json, render_show, render_show_json};
use crate::resolve::resolve;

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
    /// An unknown device, or a name that matches several.
    Usage(String),
}

impl CliError {
    /// The process exit code. A closed pipe (`... --watch | head -1`) is the reader's choice, not a failure.
    #[must_use]
    pub fn exit(&self) -> Exit {
        match self {
            CliError::Discovery(_) => Exit::Discovery,
            CliError::Usage(_) => Exit::Usage,
            CliError::Io(e) if e.kind() == ErrorKind::BrokenPipe => Exit::Ok,
            CliError::Io(_) => Exit::Failed,
        }
    }

    #[must_use]
    pub fn exit_code(&self) -> u8 {
        self.exit().code()
    }

    /// What to print on stderr, if anything.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        match self {
            CliError::Discovery(m) | CliError::Usage(m) => Some(m.clone()),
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

/// Prints one device: full details, the verdict and every reason, block and warning.
pub fn show<P: Platform>(platform: &P, query: &str, json: bool, out: &mut impl Write) -> Result<(), CliError> {
    let snapshot = discovery(platform.snapshot())?;
    let list = build(&snapshot);
    let entry = resolve(&list, query).map_err(|e| CliError::Usage(e.to_string()))?;
    if json {
        writeln!(out, "{}", render_show_json(entry))?;
    } else {
        write!(out, "{}", render_show(entry))?;
    }
    out.flush()?;
    Ok(())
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
