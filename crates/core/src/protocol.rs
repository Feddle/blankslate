//! The wire protocol between the caller (CLI or app) and the helper (PRD §3.1, §4.2): JSON lines, one message per line,
//! `"v": 1` on every message, unknown fields rejected, at most [`MAX_LINE`] bytes per line.
//!
//! No message carries a device path. A job names its device by [`Fingerprint`] and the helper finds it in its own
//! snapshot; nothing the caller sends is ever opened.
//!
//! These are plain serde types. The helper converts them to and from its engine types (`helper/src/wire.rs`), so the
//! core does not depend on the helper.

use std::io::{self, BufRead};

use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::model::{Fingerprint, Verdict};

pub const PROTOCOL_VERSION: u8 = 1;

/// The longest line, without its newline. A longer one ends the session.
pub const MAX_LINE: usize = 64 * 1024;

/// Identifies a job within one session; chosen by the caller.
pub type JobId = u32;

/// The `v` field: serialises as `1` and accepts nothing else, so a wrong or missing version fails to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Version;

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(PROTOCOL_VERSION)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let n = u64::deserialize(d)?;
        if n == u64::from(PROTOCOL_VERSION) {
            Ok(Version)
        } else {
            Err(de::Error::custom(format!("unsupported protocol version {n}")))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Quick,
    Zero,
    Random,
    Multipass,
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Verify {
    None,
    Sampled,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    pub job_id: JobId,
    pub fingerprint: Fingerprint,
    pub method: Method,
    pub verify: Verify,
    /// The caller confirmed a device over 512 GB (PRD §5.2). Ignored for anything else.
    #[serde(default)]
    pub ack_large: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelTarget {
    All,
    Job(JobId),
}

/// Caller to helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMsg {
    Hello { v: Version, client: String },
    Plan { v: Version, jobs: Vec<JobRequest> },
    Start { v: Version },
    Cancel { v: Version, target: CancelTarget },
    Bye { v: Version },
}

impl ClientMsg {
    #[must_use]
    pub fn hello(client: impl Into<String>) -> Self {
        Self::Hello {
            v: Version,
            client: client.into(),
        }
    }

    #[must_use]
    pub fn plan(jobs: Vec<JobRequest>) -> Self {
        Self::Plan { v: Version, jobs }
    }

    #[must_use]
    pub fn start() -> Self {
        Self::Start { v: Version }
    }

    #[must_use]
    pub fn cancel(target: CancelTarget) -> Self {
        Self::Cancel { v: Version, target }
    }

    #[must_use]
    pub fn bye() -> Self {
        Self::Bye { v: Version }
    }
}

/// Why the helper will not run a job. Never carries a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "refusal", rename_all = "snake_case", deny_unknown_fields)]
pub enum Refusal {
    /// No device in the helper's own snapshot looks like the fingerprint.
    NoSuchDevice,
    /// A device looks like it but differs; `field` is the first field of the fingerprint that does.
    FingerprintDiffers { field: String },
    /// The helper's own gate says no.
    NotWipeable { verdict: Verdict },
    /// The job id is used twice, or two jobs name one device.
    Duplicate,
    /// More than one device matches the fingerprint exactly.
    Ambiguous,
    /// The helper could not read the system to re-check this job.
    SnapshotFailed { message: String },
    /// The device could not be opened (busy, gone, not permitted).
    OpenFailed { message: String },
    /// A discard job on a device that, in the helper's own snapshot, cannot discard.
    DiscardUnsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Phase {
    Discard,
    Pass { n: u8, of: u8 },
    Flush,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct BadRange {
    #[specta(type = f64)]
    pub off: u64,
    #[specta(type = f64)]
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerifyOutcome {
    Skipped,
    Passed,
    Failed {
        #[specta(type = f64)]
        mismatched_bytes: u64,
        #[specta(type = Vec<f64>)]
        first_offsets: Vec<u64>,
        unreadable: Vec<BadRange>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub bytes_done: u64,
    pub phase: Option<Phase>,
    pub bytes_written: u64,
    pub bad_ranges: Vec<BadRange>,
    /// For the discard method: whether the discard was a secure erase. `None` for the other methods.
    pub discard_secure: Option<bool>,
    pub verify: VerifyOutcome,
    pub peak_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobOutcome {
    Done { report: Report },
    Cancelled { report: Report },
    Failed { reason: String, report: Report },
    Removed { report: Report },
    Unresponsive { report: Report },
}

/// Helper to caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HelperMsg {
    Ready {
        v: Version,
        helper_version: String,
    },
    Accepted {
        v: Version,
        job_id: JobId,
    },
    Refused {
        v: Version,
        job_id: JobId,
        refusal: Refusal,
    },
    Progress {
        v: Version,
        job_id: JobId,
        phase: Phase,
        bytes_done: u64,
        total: u64,
        speed_bps: u64,
        eta_s: Option<u64>,
    },
    Finished {
        v: Version,
        job_id: JobId,
        result: JobOutcome,
    },
    Error {
        v: Version,
        message: String,
    },
}

impl HelperMsg {
    #[must_use]
    pub fn ready(helper_version: impl Into<String>) -> Self {
        Self::Ready {
            v: Version,
            helper_version: helper_version.into(),
        }
    }

    #[must_use]
    pub fn accepted(job_id: JobId) -> Self {
        Self::Accepted { v: Version, job_id }
    }

    #[must_use]
    pub fn refused(job_id: JobId, refusal: Refusal) -> Self {
        Self::Refused {
            v: Version,
            job_id,
            refusal,
        }
    }

    #[must_use]
    pub fn finished(job_id: JobId, result: JobOutcome) -> Self {
        Self::Finished {
            v: Version,
            job_id,
            result,
        }
    }

    #[must_use]
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            v: Version,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The line is longer than [`MAX_LINE`].
    TooLong,
    /// A well-formed message of a version this build does not speak.
    UnsupportedVersion(String),
    /// Anything else: not JSON, not UTF-8, an unknown type or field, a duplicate key, a missing field.
    Invalid(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong => write!(f, "message longer than {MAX_LINE} bytes"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported protocol version {v}"),
            Self::Invalid(m) => write!(f, "invalid message: {m}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Encodes one message as a line, newline included.
///
/// # Panics
/// Never for the message types of this module: they contain no maps with non-string keys and no non-finite floats.
#[must_use]
pub fn encode<T: Serialize>(msg: &T) -> String {
    let mut line = serde_json::to_string(msg).expect("protocol messages serialise");
    line.push('\n');
    line
}

fn parse<T: for<'de> Deserialize<'de>>(line: &[u8]) -> Result<T, ParseError> {
    if line.len() > MAX_LINE {
        return Err(ParseError::TooLong);
    }
    // A line is one message: a newline inside it is JSON whitespace to serde, but never valid framing.
    if line.iter().any(|b| matches!(b, b'\n' | b'\r')) {
        return Err(ParseError::Invalid("line break inside a message".into()));
    }
    match serde_json::from_slice::<T>(line) {
        Ok(msg) => Ok(msg),
        Err(e) => {
            // Name an unknown version precisely: a newer peer should read "unsupported", not "unknown field".
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(line)
                && let Some(v) = map.get("v")
                && v != &serde_json::Value::from(PROTOCOL_VERSION)
            {
                return Err(ParseError::UnsupportedVersion(v.to_string()));
            }
            Err(ParseError::Invalid(e.to_string()))
        }
    }
}

/// # Errors
/// [`ParseError`]: too long, a different version, or not a valid caller message.
pub fn parse_client(line: &[u8]) -> Result<ClientMsg, ParseError> {
    parse(line)
}

/// # Errors
/// [`ParseError`]: too long, a different version, or not a valid helper message.
pub fn parse_helper(line: &[u8]) -> Result<HelperMsg, ParseError> {
    parse(line)
}

#[derive(Debug)]
pub enum FrameError {
    /// More than [`MAX_LINE`] bytes without a newline. Nothing past the limit was buffered.
    TooLong,
    /// The stream ended in the middle of a line.
    Truncated,
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong => write!(f, "message longer than {MAX_LINE} bytes"),
            Self::Truncated => write!(f, "stream ended inside a message"),
            Self::Io(e) => write!(f, "read failed: {e}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Reads one line without its newline. `Ok(None)` is a clean end of stream. Never buffers more than
/// `MAX_LINE + 1` bytes of a line, however long the sender keeps going.
///
/// # Errors
/// [`FrameError`] for an over-long line, a stream that ends mid-line, or a failed read.
pub fn read_line(r: &mut impl BufRead) -> Result<Option<Vec<u8>>, FrameError> {
    let mut line = Vec::new();
    loop {
        let chunk = match r.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(FrameError::Io(e)),
        };
        if chunk.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(FrameError::Truncated)
            };
        }
        let newline = chunk.iter().position(|&b| b == b'\n');
        let take = newline.unwrap_or(chunk.len());
        if line.len() + take > MAX_LINE {
            return Err(FrameError::TooLong);
        }
        line.extend_from_slice(&chunk[..take]);
        let used = take + usize::from(newline.is_some());
        r.consume(used);
        if newline.is_some() {
            return Ok(Some(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Endless(u64);
    impl io::Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0 += buf.len() as u64;
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    #[test]
    fn reads_lines_and_reports_a_clean_end() {
        let mut r = Cursor::new(b"a\nbc\n".to_vec());
        assert_eq!(read_line(&mut r).unwrap(), Some(b"a".to_vec()));
        assert_eq!(read_line(&mut r).unwrap(), Some(b"bc".to_vec()));
        assert_eq!(read_line(&mut r).unwrap(), None);
    }

    #[test]
    fn a_line_without_a_newline_at_the_end_is_truncated_not_accepted() {
        let mut r = Cursor::new(b"{\"v\":1".to_vec());
        assert!(matches!(read_line(&mut r), Err(FrameError::Truncated)));
    }

    #[test]
    fn the_limit_is_exact_and_nothing_beyond_it_is_buffered() {
        let mut ok = vec![b'x'; MAX_LINE];
        ok.push(b'\n');
        assert_eq!(read_line(&mut Cursor::new(ok)).unwrap().unwrap().len(), MAX_LINE);

        let mut over = vec![b'x'; MAX_LINE + 1];
        over.push(b'\n');
        assert!(matches!(read_line(&mut Cursor::new(over)), Err(FrameError::TooLong)));

        // Endless input with no newline: the reader gives up at the limit rather than reading on.
        let mut r = io::BufReader::with_capacity(4096, Endless(0));
        assert!(matches!(read_line(&mut r), Err(FrameError::TooLong)));
        assert!(r.get_ref().0 <= (MAX_LINE as u64) + 2 * 4096);
    }

    #[test]
    fn a_wrong_version_is_named_not_reported_as_a_field_error() {
        assert_eq!(
            parse_client(br#"{"type":"bye","v":2}"#),
            Err(ParseError::UnsupportedVersion("2".into()))
        );
        assert!(matches!(
            parse_client(br#"{"type":"bye"}"#),
            Err(ParseError::Invalid(_))
        ));
        assert!(matches!(
            parse_client(br#"{"type":"bye","v":1,"extra":1}"#),
            Err(ParseError::Invalid(_))
        ));
        assert!(matches!(
            parse_client(br#"{"type":"bye","v":1,"v":1}"#),
            Err(ParseError::Invalid(_))
        ));
    }

    #[test]
    fn a_line_break_inside_a_message_is_invalid() {
        assert!(matches!(
            parse_client(b"{\"type\":\"bye\",\n\"v\":1}"),
            Err(ParseError::Invalid(_))
        ));
    }

    #[test]
    fn encode_ends_with_one_newline_and_parses_back() {
        let line = encode(&ClientMsg::bye());
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
        assert_eq!(parse_client(line.trim_end().as_bytes()).unwrap(), ClientMsg::bye());
    }
}
