use std::path::PathBuf;
use std::process::ExitCode;

use blankslate_core::platform::{self, Platform};
use blankslate_core::scrub::scrub;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "blankslate", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Dev only: write this machine's system snapshot as a test fixture.
    #[command(hide = true)]
    CaptureSnapshot {
        /// Write to this file instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Keep serials, UUIDs, labels, user mount points and swap paths. By default they are replaced.
        #[arg(long)]
        raw: bool,
        /// Free-text description stored in the snapshot's `note` field.
        #[arg(long)]
        note: Option<String>,
    },
}

fn capture_snapshot(out: Option<PathBuf>, raw: bool, note: Option<String>) -> Result<(), String> {
    let mut snapshot = platform::current().snapshot().map_err(|e| e.to_string())?;
    if !raw {
        snapshot = scrub(&snapshot);
    }
    snapshot.note = note;
    let json = serde_json::to_string_pretty(&snapshot).map_err(|e| e.to_string())?;
    if let Some(path) = out {
        return std::fs::write(&path, json + "\n").map_err(|e| format!("{}: {e}", path.display()));
    }
    println!("{json}");
    Ok(())
}

fn main() -> ExitCode {
    match Cli::parse().command {
        None => {
            println!("blankslate {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(Command::CaptureSnapshot { out, raw, note }) => match capture_snapshot(out, raw, note) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("blankslate: {e}");
                ExitCode::from(4)
            }
        },
    }
}
