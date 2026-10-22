# J1 (bs-9fa): `blankslate wipe`, jobs and history

Design: `plans/m1-safe-cli-wipes/implementation-plan.md` section "J1" (not restated). Spec: PRD §5.3, §5.4, §6.1, §6.3,
§7, §8; requirements stories 4, 7, 8. This file records only what the design leaves open, the decisions, and progress.
Runs beside bs-6ef: do not touch `crates/core/src/platform/`, `crates/helper/src/gate.rs` or `session.rs`.

## Decisions

1. **SIGINT: try std first, `ctrlc` only if needed.** std has no handler API and `unsafe` is denied outside
   `helper/src/raw/linux.rs`, so a signal handler is not possible in the CLI without a dependency. Decision: add `ctrlc`
   (approved 2026-10-22) behind one `cancel.rs` module: a `CancelToken` (an `Arc<AtomicBool>` plus a channel wake-up).
   Tests never raise a signal; they inject a `CancelToken` through a hook (`Wipe::cancel_after(Stage)`), so the signal
   glue is the only untested line. The report names `ctrlc`.
2. **Discard support is not in the snapshot.** `jobs::plan` takes a `discard_ok: impl Fn(&Device) -> bool`. Add a
   serde-default `discard: bool` to `Device` in `model.rs` (default false) so the check is pure over the snapshot;
   reading it from sysfs (`queue/discard_max_bytes`) lives in `platform/linux.rs`, which bs-6ef owns, so that is a new
   bead after bs-6ef. Until then `--method discard` is a usage error (exit 2) "not supported by <tag>". Say so in
   the report.
3. **Seams for testing.** `wipe::run` is generic over `Platform` plus a `HelperLink` trait (`send`, `recv`, backed by
   `HelperConn` in production and by a script in tests), a `Clock` (grace countdown, 4 Hz redraw), a `Prompt` (stdin
   lines), the sinks, a `CancelToken`, and a history path. The fake helper for the CLI integration tests is a real
   test binary (`crates/cli/tests/fake_helper.rs` as a `[[bin]]`-free helper using `BLANKSLATE_HELPER` under
   `test-devices`, reading a script file of lines to emit per received message). Both layers are used: in-process
   `HelperLink` for the matrix, the binary for one end-to-end spawn test.
4. **History record (schema 1)**, one line per job: `schema, job_id, started, ended, fingerprint, display_tag, method,
   verify, verify_result, outcome (completed | completed_bad_ranges | failed | cancelled | removed | unresponsive |
   refused_by_helper | refused_before_helper), reason?, bytes_written, bad_ranges, discard_secure?, app_version,
   hostname`. Timestamps RFC 3339 UTC, written by a small std-only formatter (no chrono). Hostname from
   `/proc/sys/kernel/hostname` read inside core `history` is OS code, so it is passed in by the CLI (the CLI reads
   `$HOSTNAME`/`gethostname` equivalent through `std::fs` of that file, which is not `/dev/*`). If `cfg_guard` objects, it
   moves to `platform`.
   - "Refused before the helper" (gate exit 3) is recorded for each blocked device; a usage error (exit 2) records
     nothing, because nothing was attempted.
   - Directory is created with `create_dir_all`; the file is opened `append(true)` and each line is one `write_all`.
     A history write failure is a warning on stderr and never changes the exit code of a finished wipe.
5. **`history` reading** skips unparseable lines with a count on stderr; `--device` matches display-tag suffix or
   serial, same rules as the resolver (reuse `resolve::matches` made `pub(crate)`). Human output: newest last, one
   line per job.
6. **Exit codes.** Refused by gate or all jobs refused: 3. Helper not authorised: 4. Snapshot failure or helper
   protocol failure: 5. Bad flags, confirmation mismatch, unknown or ambiguous device: 2. Any job not completed
   (failed, cancelled, removed, bad ranges, verify failed) or Ctrl-C: 1. Mixed outcomes with at least one non-complete: 1.
7. **`--format` / `--label`** are in the PRD §8 line but belong to M2 (post-wipe format). Parse them, reject with
   exit 2 "not available yet" unless `--format none`. Not wired to the protocol.
8. **Confirmation parser** is a pure function `confirm::check(devices, answer) -> Result<(), Mismatch>`:
   count for any N, last 4 characters of the tag (case-insensitive, `…` prefix stripped) only for N = 1; large devices
   need `large` typed (interactive) or `--ack-large <suffix>` matched to a large device (non-interactive). Every
   `--confirm` and `--ack-large` must match exactly one selected device, and every selected device must be matched
   exactly once; extras, duplicates and ambiguity are exit 2.
9. **Live output.** TTY: redraw with `\r` and clear-line at 4 Hz, one line per device, finalised with a newline.
   Non-TTY: one line per phase change plus the final line. `--json`: `{"schema":1,"event":"plan"|"refused"|"countdown"|
   "start"|"progress"|"finished"|"summary"}` lines. Progress events are throttled to 4 Hz per job in `--json` too.
10. **Dry run** prints the plan (including method and verify per device) and exits 0 before the helper is spawned;
    nothing is recorded.

## Plan review answers (bs-g053), decisions that supersede the above

1. **Process group.** `spawn.rs` gets `.process_group(0)` on the helper command (one line, safe std) plus a split of
   `HelperConn` into `HelperTx`/`HelperRx` so the CLI can poll Ctrl-C while a reader thread blocks. bs-6ef edits
   `platform/linux.rs`, not `spawn.rs`; the change is small and rebased first. Test: the CLI runs in its own group, the
   test sends SIGINT to the group (via `kill`), the fake helper survives and the job is recorded cancelled.
2. **Verdicts.** `Wipeable` passes. `Blocked` whose blocks are all `LargeNeedsAck` goes to the acknowledgement step
   (`ack_large` set only then). Any other `Blocked` or `Protected` is exit 3. "Large" comes from `Block::LargeNeedsAck`,
   never from a size comparison. Tests: `Blocked{Mounted}` and `Blocked{LargeNeedsAck, Mounted}` both exit 3.
3. **No `Device.discard`.** `jobs::plan` returns `PlanError::DiscardUnsupported` for `Method::Discard` (exit 2).
   A follow-up bead for the sysfs read is created now and made a dependency of bs-g81 (named in the report).
4. **Hostname.** A std read of `/proc/sys/kernel/hostname` in the CLI, `unknown` on failure, noted in
   `docs/invariants.md`.
5. **Outcome table** (protocol to history outcome, exit, summary):
   - Done, no bad ranges, verify Passed or Skipped: `completed`, 0.
   - Done with bad ranges: `completed_bad_ranges`, 1. Done with `VerifyOutcome::Failed`: `verify_failed`, 1.
   - Cancelled: `cancelled`, 1 (a job cancelled before `Start` has 0 bytes). Failed: `failed`, 1. Removed: `removed`, 1.
     Unresponsive: `unresponsive`, 1.
   - Refusal `NoSuchDevice`, `FingerprintDiffers`, `NotWipeable`, `Duplicate`, `Ambiguous`: `refused_by_helper`, 3.
     `SnapshotFailed`: `refused_by_helper`, 5. `OpenFailed`: `failed`, 1 (nothing was written).
   - The run exits with the highest-priority code among jobs: 5, then 3 only if every job was refused for gate reasons,
     else 1; all clean is 0. Mixed refusal and completion: 1.
6. **`--json` and prompts.** Prompts and the countdown go to stderr; with `--json` and a TTY stdin the prompt still works
   (on stderr). `--yes` on a TTY skips the prompt but still needs `--confirm`. Human warnings go to stderr. A test
   asserts stdout in `--json` is only JSON lines.
7. **Confirm rules.** A `--confirm` under 4 characters is exit 2. `--confirm` and `--ack-large` match the display tag only
   (own function, not `resolve::matches`). Two arguments resolving to one device, or two devices sharing a 4-character
   suffix, are exit 2 naming them. All in the table test.
8. **History `--device`.** `history::matches(record, query)` over `display_tag` suffix and `fingerprint.serial`/`by_id`
   (no kernel names: the device is gone). `history --json` is `{"schema":1,"jobs":[...]}` with a golden. Lines of another
   schema are skipped and counted on stderr.
9. **Fake helper.** A `[[bin]] fake-helper` in `crates/cli` with `required-features = ["test-devices"]`, found through
   `CARGO_BIN_EXE_fake-helper`; the spawn test is gated on the feature (verify runs with it). Not in release builds.
10. **Ctrl-C.** A second Ctrl-C while waiting is ignored with a stderr message (the helper must close devices). The wait
    relies on the helper's stall timeout. `ctrlc` with the `termination` feature (SIGINT, SIGTERM, SIGHUP all cancel).
    `set_handler` is called in `main` only.
11. **History durability.** Each job is recorded when its `Finished`/`Refused` arrives, or when the helper dies; one
    `write_all` of line plus newline; file 0600, directory 0700. RFC 3339 tests: leap day, 1970-01-01, 2100-03-01, year end.
12. **Structure.** One `wipe::Env` struct of trait objects replaces the generic parameters. `--format` and `--label` are
    in PRD §8, so they stay as parsed flags; anything but `--format none` is exit 2 until M2. PRD §8 and requirements
    story 4's exit table are updated to match the outcome table.

## Files

- `crates/core/src/jobs.rs` (plan, `JobPlan`, method check, large flags), `history.rs` (record, append, read, filter),
  `model.rs` (`Device.discard`), `lib.rs` exports.
- `crates/cli/src/`: `wipe.rs` (orchestration), `confirm.rs`, `cancel.rs`, `output.rs` (live and JSON renderers),
  `history.rs` (the subcommand), `main.rs` (two subcommands), `exit.rs` unchanged.
- `crates/cli/tests/`: `confirm.rs`, `wipe.rs` (outcome matrix), `wipe_json.rs` (golden), `history.rs`, snapshots.
- PRD §8 line for `--format`/`--label` status and `docs/` untouched except a short note if exit semantics change.

## Risks

- Ctrl-C ordering: SIGINT during `Plan` replies must still reach `Bye`; the token is polled between every message and
  in the grace loop at 50 ms. Test each stage.
- The helper dying mid-wipe (pipe closed): every unfinished job is recorded `failed` with reason "helper exited", exit 5
  if before `Start`, else 1.
- Two jobs finishing in one read burst with the redraw timer: renderer is driven by messages and a tick, never blocks.
- Cargo target dir is shared: stale test binaries, see CLAUDE.md.

## Tests (no `/dev/*`)

Confirmation parser table; outcome matrix over the in-process fake helper (completed, bad ranges, failed, cancelled,
removed, refused, all-refused, not authorised, helper gone) asserting output, exit code and history lines; Ctrl-C in
grace (no `Start` sent) and mid-wipe (`Cancel all` then wait for every `Finished`); `--json` golden stream; history
lines in a temp `XDG_DATA_HOME`; `history` filters; insta snapshots of the human output; one spawn test with the
fake helper binary under `test-devices`.

## Progress

- [x] core: `jobs::admission`/`plan` (no `Device.discard`, see review answer 3) and tests; `HelperConn` split + process group
- [x] core: `history` (record, RFC 3339, append, read, filter), tests
- [x] cli: `confirm` parser and tests
- [x] cli: `cancel` token (`ctrlc`) and test hook
- [x] cli: `wipe` steps 1-3 (resolve, gate exit 3, confirmation, dry run)
- [x] cli: helper session (Hello, Plan, refusals recorded, grace, Start, Cancel all, Finished)
- [x] cli: live, non-TTY and `--json` output, summary with the §6.3 note
- [x] cli: `history` subcommand
- [x] tests: outcome matrix, Ctrl-C, golden JSON, history lines, insta snapshots, spawn test
- [x] file follow-up bead: sysfs discard support in `platform/linux.rs`: bs-a2g7, a dependency of bs-g81
- [x] `scripts/verify` green (2m49s); ctrlc 3.x with the termination feature
