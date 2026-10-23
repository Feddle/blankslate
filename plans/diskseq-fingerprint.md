# Plan: diskseq in the fingerprint (bs-hxww; PRD §4.2, §5.1.7)

Feature: `Fingerprint` gains `diskseq`, so a same-size replacement of a serial-less device (a card in the same reader, a
wrapper loop re-attached) is refused by the helper's bind. Loop suite case 4 uses a same-size replacement.
Design context: plans/m1-safe-cli-wipes/implementation-plan.md, P1 (bind) and R1 (case 4). Only the decisions that design
leaves open are written here.

## Decisions

- **Source.** `/sys/block/<disk>/diskseq` (kernel 5.15+), read from the whole disk's directory like `removable` and
  `discard_max_bytes`. Partitions do not need it (the fingerprint is a disk's). Missing or unparsable file: 0.
- **Snapshot.** `SnapBlock.diskseq: u64`, `#[serde(default, skip_serializing_if = "is_zero")]`, so every existing fixture
  parses and re-serialises byte for byte. `SNAPSHOT_VERSION` 4 -> 5 with a doc paragraph ("5 adds `diskseq`; 0 means the
  kernel did not say, and the fingerprint then falls back to its other fields").
- **Fingerprint.** `Fingerprint.diskseq: u64` (specta `f64`, like `capacity_bytes`), `#[serde(default,
  skip_serializing_if = "is_zero")]`. It has `deny_unknown_fields`, so default/skip keeps old protocol goldens, history
  lines and CLI JSON insta snapshots unchanged for devices that report none; a device that reports one gains the key
  (additive; JSON schema stays 2). Placed after `physical_sector`, before `by_id`, so `matches` order stays declaration
  order and `FingerprintDiff.field` is `"diskseq"`.
- **Comparison.** Strict equality, including 0 vs non-zero (fail closed): a fingerprint taken on a kernel with diskseq
  and a helper that cannot read it do not match. Both 0 (old kernel) = today's behaviour, as the bead says.
- **Scrub.** `scrub_block` sets `diskseq: 0`: it is a boot-lifetime counter, volatile and of no use in a committed
  fixture (the bead: "scrub it in fixtures like other volatile ids"). `Placeholders` is not involved.
- **Not in scope (filed as a new bead at the end of the run, P3):** the helper's post-open re-check
  (`session.rs` checks size and logical sector on the opened device) cannot see diskseq without a `BLKGETDISKSEQ` ioctl
  in `raw/linux.rs` and a `RawDevice` method; `O_EXCL` stays the backstop for the snapshot-to-open window. The bead asks
  only for the bind comparison, which closes the confirmation-to-Plan window case 4 exercises.

## Files

- `crates/core/src/snapshot.rs`: field, version bump and doc.
- `crates/core/src/platform/linux.rs`: `read_diskseq(disk_dir)` next to `read_discard_max_bytes`, filled in `read_block`;
  test with a temp sysfs (present, missing, garbage -> 0), alongside the discard test.
- `crates/core/src/model.rs`: field, `matches` entry, `is_zero` helper (move or share with snapshot.rs's), unit tests: the
  `("diskseq", ...)` edit joins the per-field difference table; 0 vs non-zero differs; equal diskseq matches.
- `crates/core/src/discover.rs`: `diskseq: b.diskseq` in `device()`; test that two snapshots differing only in diskseq
  give fingerprints that do not match, and that fixtures without it give 0.
- `crates/core/src/scrub.rs`: zero it; extend `scrubbed_output_contains_no_original_values` or add a small test.
- Other `Fingerprint { .. }` literals (platform/udisks.rs test, tests/protocol.rs, helper/tests/session.rs): add
  `diskseq: 0` (or the discovered value). `crates/core/tests/protocol.rs`: add one round-trip with a non-zero diskseq and
  check an old golden without the key still parses.
- `crates/helper/src/gate.rs` tests (and `crates/helper/tests/session.rs`): a snapshot where a serial-less device is
  replaced by one of the same size, model and bus path differing only in diskseq -> `bind` returns
  `FingerprintDiffers { field: "diskseq" }`; a session `Plan` with the old fingerprint is refused and nothing is opened.
  `gate.rs` itself needs no change (it uses `matches`); its doc comment on what makes a fingerprint plainly the same device
  stays accurate.
- `app/src/ipc/bindings.ts`: regenerate (the stale-bindings test names the command, see `app/src-tauri/src/lib.rs`);
  `app/src/ipc/scenarioKit.ts` mock fingerprint: optional field, so no change unless the type check asks.
- `crates/cli/tests/loop_devices.rs` case 4: replacement `LoopDev::attach(64)` (the same size as the victim), doc comment
  updated (the fingerprint differs only in diskseq now), assertion `reason.contains("diskseq")`. The loop wrapper reuses the
  lowest free loop, which the existing assert already requires. Run it once by hand with `BLANKSLATE_LOOP_TESTS=1` (the
  wrapper is installed on this machine) and report the figure with the 1-minute load average.
- `docs/invariants.md` and PRD §4.2: one line in §4.2's list ("the kernel's disk sequence number, where it reports one, so a
  same-size replacement of a serial-less device is a different device"). No invariant changes.

## Risks

- Existing insta snapshots must stay byte-identical (skip-zero); a changed snapshot means the default or skip is wrong.
- diskseq of a real device is non-zero, so fingerprints saved by an earlier build (history lines) never get compared to a
  live device; the field is only compared in a wipe's confirm -> Plan window, so no migration.
- Loaded machine: case 4 timing is not the point; only its outcome (refused_by_helper, reason diskseq, bytes_written 0).

## Testing

`scripts/verify` (fmt, clippy, tests with test-devices, e2e, loop suite) is the bar. Targeted while working:
`cargo test -p blankslate-core`, `-p blankslate-helper`, then the loop suite case 4 alone.

## Progress

- [x] snapshot: `SnapBlock.diskseq`, `SNAPSHOT_VERSION` 5, doc
- [x] linux platform: `read_diskseq` + test
- [x] model: `Fingerprint.diskseq`, `matches`, unit tests
- [x] discover + scrub: fill and zero, tests
- [x] fix the other `Fingerprint` literals; protocol round-trip and old-golden tests
- [x] helper: bind and session tests for a same-size replacement
- [x] regenerate `app/src/ipc/bindings.ts`
- [x] loop suite case 4 with a same-size replacement; run it by hand
- [x] PRD §4.2 line
- [ ] `scripts/verify` green; follow-up bead bs-3yph filed

## Decisions after the plan review (bs-olyx)

1. Negative control: run case 4 and the new session test with the `diskseq` line removed from `matches`; both must go red.
2. Wire skew: flag day. A helper built before the field rejects a Plan carrying `diskseq` (`deny_unknown_fields`), ends on
   a protocol error (exit 4 of the helper), nothing is opened; the CLI reports the helper exiting early (exit 5). Documented on
   `Fingerprint`. Old goldens, history lines and fixtures without the key parse (tests).
3. PRD §4.2 and docs say "where it reports one ... re-attached loop device or a replug", not a card swap; real-card check is
   bs-szur (M2 exit).
4. specta splits `Fingerprint` into `_Serialize`/`_Deserialize` (default + skip-zero); `bindings.ts` regenerated, `bun run
   check` is clean, so no mock change. No other `Fingerprint {` literals exist beyond udisks.rs, protocol.rs, model.rs.
5. `is_zero` is shared (`pub(crate)` in snapshot.rs); a scrub test zeroes a live value; docs/invariants.md untouched.
6. Follow-up bs-3yph filed; `session.rs` comment cites it.
