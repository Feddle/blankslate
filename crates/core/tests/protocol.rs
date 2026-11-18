//! Wire protocol v1 (PRD §3.1, §4.2): one golden file per message, round trips, strictness, and a std-only mutation
//! fuzz test. Goldens live in `tests/protocol/`; run with `BLANKSLATE_BLESS=1` to rewrite them after a deliberate change.
//!
//! The fuzz test stands in for a `cargo-fuzz` target (nightly only). What it can promise is structural: a mutation is
//! never accepted as a different message *kind*, never when truncated, and never with an unknown field, a wrong or
//! missing `v` or a duplicate key. A flipped digit inside a field value is still a well-formed message, and no framing
//! can reject it without an integrity check, so that is not asserted; the helper's safety does not rest on it, since it
//! takes no path and re-checks every job against its own snapshot.

use std::io::{BufReader, Read};
use std::path::PathBuf;

use blankslate_core::protocol::{
    BadRange, CancelTarget, ClientMsg, FrameError, HelperMsg, JobOutcome, JobRequest, MAX_LINE, Method, ParseError,
    Phase, Refusal, Report, Verify, VerifyOutcome, encode, parse_client, parse_helper, read_line,
};
use blankslate_core::{Fingerprint, Reason, Transport, Verdict};

#[derive(Clone, Debug)]
enum Msg {
    Client(ClientMsg),
    Helper(HelperMsg),
}

impl Msg {
    fn line(&self) -> String {
        match self {
            Msg::Client(m) => encode(m),
            Msg::Helper(m) => encode(m),
        }
    }

    fn parse(&self, bytes: &[u8]) -> Result<Msg, ParseError> {
        match self {
            Msg::Client(_) => parse_client(bytes).map(Msg::Client),
            Msg::Helper(_) => parse_helper(bytes).map(Msg::Helper),
        }
    }
}

impl PartialEq for Msg {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Msg::Client(a), Msg::Client(b)) => a == b,
            (Msg::Helper(a), Msg::Helper(b)) => a == b,
            _ => false,
        }
    }
}

fn fingerprint() -> Fingerprint {
    Fingerprint {
        transport: Transport::Usb { speed_mbps: Some(480) },
        bus_path: Some("pci-0000:00:14.0-usb-0:2.1:1.0-scsi-0:0:0:0".into()),
        vendor: Some("SanDisk".into()),
        model: Some("Ultra".into()),
        serial: Some("4C530001230101112345".into()),
        capacity_bytes: 32_015_679_488,
        logical_sector: 512,
        physical_sector: 512,
        diskseq: 0,
        by_id: Some("usb-SanDisk_Ultra_4C530001230101112345-0:0".into()),
        sysfs_path: "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.1".into(),
    }
}

fn report() -> Report {
    Report {
        bytes_done: 32_015_679_488,
        phase: Some(Phase::Verify),
        bytes_written: 32_015_679_488,
        bad_ranges: vec![BadRange { off: 4096, len: 512 }],
        discard_secure: None,
        verify: VerifyOutcome::Passed,
        peak_bytes: 8_388_608,
    }
}

#[allow(clippy::too_many_lines)]
fn goldens() -> Vec<(&'static str, Msg)> {
    let job = |id, method, verify, ack_large| JobRequest {
        job_id: id,
        fingerprint: fingerprint(),
        method,
        verify,
        ack_large,
    };
    vec![
        ("hello", Msg::Client(ClientMsg::hello("blankslate 0.0.0"))),
        (
            "plan",
            Msg::Client(ClientMsg::plan(vec![
                job(1, Method::Quick, Verify::Sampled, false),
                job(2, Method::Multipass, Verify::Full, true),
            ])),
        ),
        ("start", Msg::Client(ClientMsg::start())),
        ("cancel_all", Msg::Client(ClientMsg::cancel(CancelTarget::All))),
        ("cancel_job", Msg::Client(ClientMsg::cancel(CancelTarget::Job(2)))),
        ("bye", Msg::Client(ClientMsg::bye())),
        ("ready", Msg::Helper(HelperMsg::ready("0.0.0"))),
        ("accepted", Msg::Helper(HelperMsg::accepted(1))),
        (
            "refused_not_wipeable",
            Msg::Helper(HelperMsg::refused(
                1,
                Refusal::NotWipeable {
                    verdict: Verdict::Protected {
                        reason: Reason::ReadOnly,
                    },
                },
            )),
        ),
        (
            "refused_fingerprint",
            Msg::Helper(HelperMsg::refused(
                2,
                Refusal::FingerprintDiffers {
                    field: "capacity_bytes".into(),
                },
            )),
        ),
        (
            "refused_no_such_device",
            Msg::Helper(HelperMsg::refused(3, Refusal::NoSuchDevice)),
        ),
        (
            "refused_duplicate",
            Msg::Helper(HelperMsg::refused(4, Refusal::Duplicate)),
        ),
        (
            "refused_ambiguous",
            Msg::Helper(HelperMsg::refused(5, Refusal::Ambiguous)),
        ),
        (
            "refused_snapshot_failed",
            Msg::Helper(HelperMsg::refused(
                6,
                Refusal::SnapshotFailed {
                    message: "no mount table".into(),
                },
            )),
        ),
        (
            "refused_open_failed",
            Msg::Helper(HelperMsg::refused(
                7,
                Refusal::OpenFailed {
                    message: "Device or resource busy".into(),
                },
            )),
        ),
        (
            "refused_discard_unsupported",
            Msg::Helper(HelperMsg::refused(8, Refusal::DiscardUnsupported)),
        ),
        (
            "progress",
            Msg::Helper(HelperMsg::Progress {
                v: blankslate_core::protocol::Version,
                job_id: 1,
                phase: Phase::Pass { n: 1, of: 3 },
                bytes_done: 1_000_000,
                total: 32_015_679_488,
                speed_bps: 25_000_000,
                eta_s: Some(1280),
            }),
        ),
        (
            "finished_done",
            Msg::Helper(HelperMsg::finished(1, JobOutcome::Done { report: report() })),
        ),
        (
            "finished_failed",
            Msg::Helper(HelperMsg::finished(
                2,
                JobOutcome::Failed {
                    reason: "write failed".into(),
                    report: Report {
                        verify: VerifyOutcome::Failed {
                            mismatched_bytes: 512,
                            first_offsets: vec![0, 4096],
                            unreadable: vec![BadRange { off: 8192, len: 512 }],
                        },
                        discard_secure: Some(false),
                        ..report()
                    },
                },
            )),
        ),
        (
            "finished_cancelled",
            Msg::Helper(HelperMsg::finished(3, JobOutcome::Cancelled { report: report() })),
        ),
        ("error", Msg::Helper(HelperMsg::error("out-of-order message"))),
    ]
}

fn dir() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR")).join("tests/protocol")
}

#[test]
fn every_message_has_a_golden_that_parses_to_it_and_encodes_to_it() {
    let bless = std::env::var_os("BLANKSLATE_BLESS").is_some();
    let all = goldens();
    for (name, msg) in &all {
        let path = dir().join(format!("{name}.json"));
        if bless {
            std::fs::write(&path, msg.line()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(text, msg.line(), "{name}: encoding differs from the golden");
        let parsed = msg
            .parse(text.trim_end().as_bytes())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(&parsed == msg, "{name}: golden parses to a different value");
        assert!(text.contains(r#""v":1"#), "{name}: no version");
        assert!(!text.contains("/dev/"), "{name}: a golden carries a device path");
    }
    // No stray golden files: every file in the directory belongs to a message above.
    let mut on_disk: Vec<String> = std::fs::read_dir(dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut expected: Vec<String> = all.iter().map(|(n, _)| format!("{n}.json")).collect();
    expected.sort();
    assert_eq!(on_disk, expected);
}

fn tag_of(line: &str) -> String {
    let start = line.find(r#""type":""#).expect("a tag") + 8;
    let rest = &line[start..];
    rest[..rest.find('"').unwrap()].to_string()
}

#[test]
fn unknown_fields_wrong_or_missing_versions_and_duplicate_keys_never_parse() {
    for (name, msg) in goldens() {
        let line = msg.line();
        let line = line.trim_end();
        let closing = line.len() - 1;
        let bad: Vec<(&str, String)> = vec![
            ("unknown field", format!("{},\"path\":\"/dev/sda\"}}", &line[..closing])),
            ("v 2", line.replacen(r#""v":1"#, r#""v":2"#, 1)),
            ("v 0", line.replacen(r#""v":1"#, r#""v":0"#, 1)),
            ("v string", line.replacen(r#""v":1"#, r#""v":"1""#, 1)),
            (
                "v missing",
                line.replacen(r#""v":1,"#, "", 1).replacen(r#","v":1"#, "", 1),
            ),
            ("duplicate v", format!("{},\"v\":1}}", &line[..closing])),
            (
                "duplicate type",
                format!("{},\"type\":\"{}\"}}", &line[..closing], tag_of(line)),
            ),
            ("trailing garbage", format!("{line} x")),
            ("two messages", format!("{line}{line}")),
        ];
        for (why, text) in bad {
            assert!(
                msg.parse(text.as_bytes()).is_err(),
                "{name} accepted with {why}: {text}"
            );
        }
    }
}

#[test]
fn a_path_inside_a_fingerprint_is_rejected_too() {
    let (_, plan) = goldens().into_iter().find(|(n, _)| *n == "plan").unwrap();
    let text = plan
        .line()
        .replacen(r#""sysfs_path""#, r#""path":"/dev/sdb","sysfs_path""#, 1);
    assert!(plan.parse(text.trim_end().as_bytes()).is_err());
}

#[test]
fn an_over_long_line_is_rejected_by_both_the_framer_and_the_parser() {
    let long = vec![b'x'; MAX_LINE + 1];
    assert_eq!(parse_client(&long), Err(ParseError::TooLong));
    let mut stream = long;
    stream.push(b'\n');
    assert!(matches!(
        read_line(&mut std::io::Cursor::new(stream)),
        Err(FrameError::TooLong)
    ));
}

#[test]
fn no_two_message_tags_are_one_byte_apart() {
    let tags: Vec<String> = goldens().iter().map(|(_, m)| tag_of(&m.line())).collect();
    for a in &tags {
        for b in &tags {
            if a != b && a.len() == b.len() {
                let diff = a.bytes().zip(b.bytes()).filter(|(x, y)| x != y).count();
                assert!(
                    diff > 1,
                    "{a} and {b} differ by one byte, so a flip is a legitimate other kind"
                );
            }
        }
    }
}

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n as u64)).unwrap()
    }
}

/// A reader that counts the bytes the framer pulls from it.
struct Counting<R>(R, usize);

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1 += n;
        Ok(n)
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn mutation_fuzz_never_panics_and_never_changes_a_messages_kind() {
    const CASES: usize = 20_000;
    let all = goldens();
    let lines: Vec<(usize, Vec<u8>)> = all
        .iter()
        .enumerate()
        .map(|(i, (_, m))| (i, m.line().trim_end().into()))
        .collect();
    let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
    let mut accepted = 0usize;

    for case in 0..CASES {
        let (src, original) = &lines[rng.below(lines.len())];
        let (_, source_msg) = &all[*src];
        let mut m = original.clone();
        let mut donor = None;
        let kind = rng.below(7);
        match kind {
            // 1 to 3 byte flips
            0 => {
                for _ in 0..=rng.below(3) {
                    let i = rng.below(m.len());
                    m[i] ^= 1 << rng.below(8);
                }
            }
            // truncation: a strict prefix is never a whole message
            1 => {
                m.truncate(rng.below(m.len()));
                assert!(
                    source_msg.parse(&m).is_err(),
                    "case {case}: a truncated message parsed: {}",
                    String::from_utf8_lossy(&m)
                );
                continue;
            }
            // splice: a prefix of this message and a suffix of another
            2 => {
                let (other_src, other) = &lines[rng.below(lines.len())];
                donor = Some(*other_src);
                m.truncate(rng.below(m.len()));
                m.extend_from_slice(&other[rng.below(other.len())..]);
            }
            // a line break somewhere
            3 => {
                let i = rng.below(m.len());
                m.insert(i, if rng.below(2) == 0 { b'\n' } else { b'\r' });
                assert!(
                    source_msg.parse(&m).is_err(),
                    "case {case}: a line break inside a message parsed"
                );
                continue;
            }
            // a repeated chunk (duplicate keys and values)
            4 => {
                let a = rng.below(m.len());
                let b = a + rng.below(m.len() - a);
                let chunk = m[a..b].to_vec();
                m.splice(b..b, chunk);
            }
            // byte replacement with an arbitrary byte
            5 => {
                let i = rng.below(m.len());
                m[i] = u8::try_from(rng.next() & 0xff).unwrap();
            }
            // huge: pad past the limit
            _ => {
                let pad = MAX_LINE - m.len() + 1 + rng.below(64);
                m.extend(std::iter::repeat_n(b' ', pad));
                assert_eq!(source_msg.parse(&m).unwrap_err(), ParseError::TooLong);
                let mut stream = m.clone();
                stream.push(b'\n');
                let mut counting = Counting(std::io::Cursor::new(stream), 0);
                let mut reader = BufReader::with_capacity(8192, &mut counting);
                assert!(matches!(read_line(&mut reader), Err(FrameError::TooLong)));
                drop(reader);
                assert!(
                    counting.1 <= MAX_LINE + 2 * 8192,
                    "case {case}: read {} bytes",
                    counting.1
                );
                continue;
            }
        }

        if let Ok(parsed) = source_msg.parse(&m) {
            accepted += 1;
            // The kind never changes: a mutant is either rejected or the same kind as its source (a splice may be
            // either of the two messages it joins).
            let kind_of = |a: &Msg, b: &Msg| match (a, b) {
                (Msg::Client(a), Msg::Client(b)) => std::mem::discriminant(a) == std::mem::discriminant(b),
                (Msg::Helper(a), Msg::Helper(b)) => std::mem::discriminant(a) == std::mem::discriminant(b),
                _ => false,
            };
            let same_kind = kind_of(&parsed, source_msg) || donor.is_some_and(|d| kind_of(&parsed, &all[d].1));
            assert!(
                same_kind,
                "case {case}: a mutation became another kind: {}",
                String::from_utf8_lossy(&m)
            );
            // What is accepted re-encodes to something that parses back to itself.
            assert!(
                source_msg.parse(parsed.line().trim_end().as_bytes()).unwrap() == parsed,
                "case {case}: unstable"
            );
        }
    }
    // The mutations are not all trivially rejected: some value-only changes are accepted (see the module comment).
    assert!(accepted > 0, "the fuzz test never exercised the accept path");
}

/// `diskseq` is additive: the goldens above carry none (0 is not written) and still parse; a non-zero one survives
/// the wire. A helper that predates the field would reject the line (`deny_unknown_fields`): the two ship together.
#[test]
fn a_plan_carries_a_non_zero_diskseq_and_a_golden_without_one_parses_to_zero() {
    let mut fp = fingerprint();
    fp.diskseq = 301;
    let plan = ClientMsg::plan(vec![JobRequest {
        job_id: 1,
        fingerprint: fp.clone(),
        method: Method::Quick,
        verify: Verify::Sampled,
        ack_large: false,
    }]);
    let line = encode(&plan);
    assert!(line.contains(r#""diskseq":301"#), "{line}");
    assert_eq!(parse_client(line.trim_end().as_bytes()).unwrap(), plan);

    let old = std::fs::read_to_string(dir().join("plan.json")).unwrap();
    assert!(!old.contains("diskseq"));
    let ClientMsg::Plan { jobs, .. } = parse_client(old.trim_end().as_bytes()).unwrap() else {
        panic!("not a plan")
    };
    assert!(jobs.iter().all(|j| j.fingerprint.diskseq == 0));
}
