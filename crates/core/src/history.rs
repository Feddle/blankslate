//! The history log (PRD §7, §5.4): `history.jsonl`, one schema-1 line per job, appended as each job ends.
//!
//! The file holds serials and the host name, so it is created 0600 in a 0700 directory. Each line is built in one
//! buffer and written with one `write_all` to a file opened `O_APPEND`.

use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::model::Fingerprint;
use crate::protocol::{BadRange, JobId, Method, Verify, VerifyOutcome};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    CompletedBadRanges,
    VerifyFailed,
    Failed,
    Cancelled,
    Removed,
    Unresponsive,
    RefusedByHelper,
    RefusedBeforeHelper,
}

impl Outcome {
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::CompletedBadRanges => "completed with bad ranges",
            Self::VerifyFailed => "verify failed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Removed => "removed",
            Self::Unresponsive => "unresponsive",
            Self::RefusedByHelper => "refused by the helper",
            Self::RefusedBeforeHelper => "refused before the helper",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Record {
    pub schema: u32,
    pub job_id: JobId,
    pub started: String,
    pub ended: String,
    pub display_tag: String,
    pub fingerprint: Fingerprint,
    pub method: Method,
    pub verify: Verify,
    pub verify_result: Option<VerifyOutcome>,
    pub outcome: Outcome,
    pub reason: Option<String>,
    #[specta(type = f64)]
    pub bytes_written: u64,
    pub bad_ranges: Vec<BadRange>,
    pub discard_secure: Option<bool>,
    pub app_version: String,
    pub hostname: String,
}

/// `$XDG_DATA_HOME/blankslate/history.jsonl`, else `$HOME/.local/share/blankslate/history.jsonl`. An empty or
/// relative `XDG_DATA_HOME` is ignored, as the XDG specification says.
#[must_use]
pub fn history_path(xdg_data_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let base = match xdg_data_home {
        Some(x) if x.starts_with('/') => PathBuf::from(x),
        _ => PathBuf::from(home.filter(|h| !h.is_empty())?).join(".local/share"),
    };
    Some(base.join("blankslate/history.jsonl"))
}

/// Appends one record.
///
/// # Errors
/// Any I/O error creating the directory or writing the line.
pub fn append(path: &Path, record: &Record) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let mut line = serde_json::to_string(record).map_err(io::Error::other)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(line.as_bytes())
}

/// What a read found: the records of schema 1 and how many lines were skipped (another schema, or not a record).
#[derive(Debug, Default)]
pub struct Loaded {
    pub records: Vec<Record>,
    pub skipped: usize,
}

/// Reads the log. A missing file is an empty history.
///
/// # Errors
/// Any I/O error other than the file not existing.
pub fn read(path: &Path) -> io::Result<Loaded> {
    let text = match std::fs::read(path) {
        Ok(t) => String::from_utf8_lossy(&t).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::default()),
        Err(e) => return Err(e),
    };
    let mut loaded = Loaded::default();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Record>(line) {
            Ok(r) if r.schema == SCHEMA => loaded.records.push(r),
            _ => loaded.skipped += 1,
        }
    }
    Ok(loaded)
}

/// Whether a record is for the device the user named: a display-tag suffix, a serial or a by-id path. Kernel names
/// are not matched: the device is usually gone and the name may belong to another one now.
#[must_use]
pub fn matches(record: &Record, query: &str) -> bool {
    let tag_suffix = query.trim_start_matches(['.', '…']);
    record.fingerprint.serial.as_deref() == Some(query)
        || record.fingerprint.by_id.as_deref() == Some(query)
        || (!tag_suffix.is_empty() && record.display_tag.to_lowercase().ends_with(&tag_suffix.to_lowercase()))
}

/// Seconds since the Unix epoch.
#[must_use]
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `2026-10-23T00:31:24Z` for a Unix time (UTC, proleptic Gregorian; days-to-civil after H. Hinnant).
#[must_use]
pub fn rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_known_instants() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z"); // a leap day, divisible by 400
        assert_eq!(rfc3339(1_709_164_800 + 86_399), "2024-02-29T23:59:59Z");
        assert_eq!(rfc3339(4_107_542_400), "2100-03-01T00:00:00Z"); // 2100 is not a leap year
        assert_eq!(rfc3339(1_798_761_599), "2026-12-31T23:59:59Z"); // the end of a year
        assert_eq!(rfc3339(1_798_761_600), "2027-01-01T00:00:00Z");
        assert_eq!(rfc3339(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn path_prefers_an_absolute_xdg_data_home() {
        let p = |x, h| history_path(x, h).map(|p| p.display().to_string());
        assert_eq!(p(Some("/x"), Some("/h")).unwrap(), "/x/blankslate/history.jsonl");
        assert_eq!(p(None, Some("/h")).unwrap(), "/h/.local/share/blankslate/history.jsonl");
        assert_eq!(
            p(Some(""), Some("/h")).unwrap(),
            "/h/.local/share/blankslate/history.jsonl"
        );
        assert_eq!(
            p(Some("rel"), Some("/h")).unwrap(),
            "/h/.local/share/blankslate/history.jsonl"
        );
        assert_eq!(p(None, None), None);
        assert_eq!(p(None, Some("")), None);
    }
}
