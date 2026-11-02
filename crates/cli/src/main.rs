use std::path::PathBuf;
use std::process::ExitCode;

use std::io::IsTerminal;

use blankslate::cancel::CancelToken;
use blankslate::exit::{self, Exit};
use blankslate::link::{HelperLink, Threaded};
use blankslate::run::{CliError, Opts, run, show, unmount};
use blankslate::wipe::{self, Args as WipeArgs, Format, SystemClock};
use blankslate_core::history::history_path;
use blankslate_core::platform::spawn_helper;
use blankslate_core::platform::{self, Platform};
use blankslate_core::protocol::{Method, Verify};
use blankslate_core::run::texts::method_help;
use blankslate_core::scrub::scrub;
use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "blankslate", version, after_help = exit::HELP)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List removable devices with their safety status.
    #[command(after_help = exit::HELP)]
    List {
        /// Also show protected devices, with the reason each is protected.
        #[arg(long)]
        all: bool,
        /// Print JSON (schema 2) instead of text. With --watch, one JSON object per line.
        #[arg(long)]
        json: bool,
        /// Print again on every hotplug change, until interrupted.
        #[arg(long)]
        watch: bool,
    },
    /// Show one device in full: its verdict with every reason, block and warning.
    #[command(after_help = exit::HELP)]
    Show {
        /// A by-id path, a display-tag suffix, a serial or a kernel name (kernel names only look a device up).
        device: String,
        /// Print JSON (schema 2) instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Unmount every mounted partition of one device through `UDisks2`, as you, without root.
    #[command(after_help = exit::HELP)]
    Unmount {
        /// A by-id path, a display-tag suffix, a serial or a kernel name (kernel names only look a device up).
        device: String,
    },
    /// Erase one or more devices: confirm, count down 5 s, wipe in parallel, verify, record each job.
    #[command(after_help = format!("{}\n\n{}", method_help(), exit::HELP))]
    Wipe {
        /// One or more devices: a by-id path, a display-tag suffix, a serial or a kernel name.
        #[arg(required = true)]
        devices: Vec<String>,
        #[arg(long, value_enum, default_value = "zero")]
        method: MethodArg,
        /// Default: full for zero and random, sampled for the others.
        #[arg(long, value_enum)]
        verify: Option<VerifyArg>,
        /// Not available until M2.
        #[arg(long, value_enum, default_value = "none")]
        format: FormatArg,
        /// Not available until M2.
        #[arg(long)]
        label: Option<String>,
        /// Show the plan and the confirmation, then stop before opening any device.
        #[arg(long)]
        dry_run: bool,
        /// Do not ask: needs a --confirm for each device.
        #[arg(long)]
        yes: bool,
        /// The last four characters of a device's tag; once per device.
        #[arg(long = "confirm", value_name = "TAG_SUFFIX")]
        confirm: Vec<String>,
        /// Acknowledges a device over 512 GB; once per such device.
        #[arg(long = "ack-large", value_name = "TAG_SUFFIX")]
        ack_large: Vec<String>,
        /// Print one JSON event per line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// List past wipes from the history log.
    #[command(after_help = exit::HELP)]
    History {
        /// Print JSON (schema 1) instead of text.
        #[arg(long)]
        json: bool,
        /// Only this device: a display-tag suffix, a serial or a by-id path.
        #[arg(long)]
        device: Option<String>,
    },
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

#[derive(Clone, Copy, ValueEnum)]
enum MethodArg {
    Zero,
    Random,
    Quick,
    Multipass,
    Discard,
}

#[derive(Clone, Copy, ValueEnum)]
enum VerifyArg {
    Full,
    Sampled,
    None,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    None,
    Fat32,
    Exfat,
}

fn history_file() -> Option<PathBuf> {
    history_path(
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn wipe_command(args: &WipeArgs) -> ExitCode {
    let cancel = CancelToken::new();
    if let Err(e) = blankslate::cancel::install(&cancel) {
        eprintln!("blankslate: cannot handle Ctrl-C: {e}");
        return ExitCode::from(Exit::Discovery.code());
    }
    let platform = platform::current();
    let stdin = std::io::stdin();
    let mut env = wipe::Env {
        platform: &platform,
        spawn: &|| spawn_helper().map(|c| Box::new(Threaded::new(c)) as Box<dyn HelperLink>),
        cancel: &cancel,
        clock: &SystemClock::new(),
        interactive: stdin.is_terminal(),
        input: &mut stdin.lock(),
        out_tty: std::io::stdout().is_terminal(),
        out: &mut std::io::stdout().lock(),
        err: &mut std::io::stderr().lock(),
        history: history_file(),
        hostname: hostname(),
        grace_secs: 5,
    };
    ExitCode::from(wipe::run(&mut env, args).code())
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

fn finish(result: Result<(), CliError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if let Some(m) = e.message() {
                eprintln!("blankslate: {m}");
            }
            ExitCode::from(e.exit_code())
        }
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        None => {
            println!("blankslate {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(Command::List { all, json, watch }) => {
            let opts = Opts { all, json, watch };
            let result = run(
                &platform::current(),
                opts,
                &mut std::io::stdout().lock(),
                &mut std::io::stderr().lock(),
            );
            finish(result)
        }
        Some(Command::Show { device, json }) => {
            finish(show(&platform::current(), &device, json, &mut std::io::stdout().lock()))
        }
        Some(Command::Unmount { device }) => {
            finish(unmount(&platform::current(), &device, &mut std::io::stdout().lock()))
        }
        Some(Command::Wipe {
            devices,
            method,
            verify,
            format,
            label,
            dry_run,
            yes,
            confirm,
            ack_large,
            json,
        }) => wipe_command(&WipeArgs {
            devices,
            method: match method {
                MethodArg::Zero => Method::Zero,
                MethodArg::Random => Method::Random,
                MethodArg::Quick => Method::Quick,
                MethodArg::Multipass => Method::Multipass,
                MethodArg::Discard => Method::Discard,
            },
            verify: verify.map(|v| match v {
                VerifyArg::Full => Verify::Full,
                VerifyArg::Sampled => Verify::Sampled,
                VerifyArg::None => Verify::None,
            }),
            format: match format {
                FormatArg::None => Format::None,
                FormatArg::Fat32 => Format::Fat32,
                FormatArg::Exfat => Format::Exfat,
            },
            label,
            dry_run,
            yes,
            confirm,
            ack_large,
            json,
        }),
        Some(Command::History { json, device }) => ExitCode::from(
            blankslate::history_cmd::run(
                history_file().as_deref(),
                json,
                device.as_deref(),
                &mut std::io::stdout().lock(),
                &mut std::io::stderr().lock(),
            )
            .code(),
        ),
        Some(Command::CaptureSnapshot { out, raw, note }) => match capture_snapshot(out, raw, note) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("blankslate: {e}");
                ExitCode::from(Exit::Discovery.code())
            }
        },
    }
}
