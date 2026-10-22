//! `blankslate history [--json] [--device <tag|serial>]` (PRD §7, §8): the log, oldest first.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use blankslate_core::history::{self, Record};
use serde::Serialize;

use crate::exit::Exit;
use crate::list::bytes_label;

/// JSON schema version of `history --json`.
pub const SCHEMA: u32 = 1;

#[derive(Serialize)]
struct Jobs<'a> {
    schema: u32,
    jobs: &'a [Record],
}

fn line(r: &Record) -> String {
    let method = serde_json::to_value(r.method)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let mut s = format!(
        "{}  {}  {}, {method} {}",
        r.started,
        r.display_tag,
        r.outcome.text(),
        bytes_label(r.bytes_written)
    );
    if !r.bad_ranges.is_empty() {
        let _ = write!(s, ", {} bad range(s)", r.bad_ranges.len());
    }
    if let Some(reason) = &r.reason {
        let _ = write!(s, " ({reason})");
    }
    s
}

/// Prints the history. A missing log is an empty history; lines of another schema are skipped and counted on `err`.
pub fn run(path: Option<&Path>, json: bool, device: Option<&str>, out: &mut impl Write, err: &mut impl Write) -> Exit {
    let Some(path) = path else {
        let _ = writeln!(
            err,
            "blankslate: cannot find the history file: neither XDG_DATA_HOME nor HOME is set"
        );
        return Exit::Discovery;
    };
    let loaded = match history::read(path) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "blankslate: {}: {e}", path.display());
            return Exit::Discovery;
        }
    };
    if loaded.skipped > 0 {
        let _ = writeln!(
            err,
            "blankslate: skipped {} history line(s) of an unknown schema or not valid",
            loaded.skipped
        );
    }
    let records: Vec<Record> = loaded
        .records
        .into_iter()
        .filter(|r| device.is_none_or(|q| history::matches(r, q)))
        .collect();
    let written = if json {
        let text = serde_json::to_string_pretty(&Jobs {
            schema: SCHEMA,
            jobs: &records,
        })
        .expect("records serialise");
        writeln!(out, "{text}")
    } else if records.is_empty() {
        writeln!(out, "No wipes recorded.")
    } else {
        records.iter().try_for_each(|r| writeln!(out, "{}", line(r)))
    };
    match written {
        Ok(()) => Exit::Ok,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Exit::Ok,
        Err(_) => Exit::Failed,
    }
}
