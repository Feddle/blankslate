# P1 helper protocol v1 and the helper's own gate (bead bs-54t, M1 convoy bs-896)

Feature: `blankslate-core::protocol` (JSON-lines, `"v": 1`), the helper session that re-runs discovery and the gate
itself, `spawn_helper` (pkexec; direct spawn in `test-devices` builds only), the polkit reference file, goldens, a
mutation fuzz test and session tests. Nothing opens `/dev/*` in a test.

The design is `plans/m1-safe-cli-wipes/implementation-plan.md`, "Cross-cutting rules" and "P1". It is not restated
here. This file holds what that design leaves open, the decisions, and the Progress checklist.

## State of the tree

- E1 has landed (25169d3): `RawDevice`, `raw::open_device`, `engine::run_job`, `testkit::{MemDevice, FileDevice}`.
  P1 wires the real engine; no local fake engine is needed.
- G1 has landed: `Fingerprint::matches -> FingerprintDiff`, `LinuxPlatform::with_helper_path`, `test-devices` in core
  and the CLI only. The helper manifest needs `test-devices = ["blankslate-core/test-devices"]` (bs-56o comment).
- G2 (bs-wa7) is in flight in `crates/core` and renames `Verdict::Candidate` to `Wipeable` and adds `Blocked`.
  This bead must rebase over it with one change.

## Decisions

- **One admit function.** `crates/helper/src/gate.rs` holds `admit(verdict, ack_large) -> Result<(), Refusal>` and
  nothing else decides whether a job may proceed. Today: `Candidate` passes, `Protected` is refused, `ack_large` is
  accepted and ignored (no `Blocked` yet). After G2 the rebase edits only this function: `Wipeable` passes,
  `Blocked` passes only when its blocks are exactly `[LargeNeedsAck]` and `ack_large` is true, `Protected` is refused.
  The `Plan` check and the `Start` re-check both call it, so there is no second rule to forget.
- **Refusals do not embed the verdict enum's variants that G2 renames.** `Refusal` on the wire is
  `NoSuchDevice`, `FingerprintDiffers { field }`, `NotWipeable { verdict }`, `Duplicate`, `Ambiguous`.
  `NotWipeable` carries the core `Verdict` (already serde); goldens use a `Protected { reason }` verdict only, which
  survives G2 unchanged, so the rebase does not touch the golden files.
- **Wire types are protocol-local.** `Method`, `Verify`, `Phase`, `JobOutcome` and `Report` are duplicated in
  `core::protocol` (core cannot depend on the helper); `crates/helper/src/wire.rs` converts to and from the engine
  types with exhaustive matches, so a new engine variant fails to compile.
- **The version lives in every variant** as a field `v: Version`, a unit type that serialises as `1` and rejects any
  other number. That keeps `deny_unknown_fields` and duplicate-field rejection from serde derive, and needs no
  flatten or pre-parse into `Value`. Constructors fill it in. `parse_line` first peeks for an integer `v` to
  turn an unknown version into a precise `Error { message: "unsupported protocol version" }`.
- **Framing** is in core, std only: `read_line(&mut impl BufRead) -> Result<Option<Vec<u8>>, FrameError>` reads at
  most `MAX_LINE = 64 * 1024` bytes plus the newline and returns `FrameError::TooLong` without buffering more. Messages
  are encoded without embedded newlines. A line over the limit, invalid UTF-8, unknown version or an
  out-of-order message ends the session with `Error`.
- **Hello/Ready.** Caller sends `Hello`, the helper answers `Ready`. Any other first message is out of order. The
  helper's `Ready` carries `helper_version` only; the helper's path is never sent.
- **State machine** (helper side): `AwaitHello -> Idle -> Planned -> Running -> Idle|Closed`. `Plan` is allowed in
  `Idle` only (one plan per session; a second `Plan` is out of order). `Start` only in `Planned`. `Cancel` only in
  `Running`. `Bye` anywhere after `Hello`; while jobs run it cancels them all and waits for their results.
  Out-of-order sends `Error` and closes.
- **Matching, never by path.** `plan_match(fresh_devices, fingerprint)`: exactly one device with
  `Fingerprint::matches == Ok` binds; none binds as `NoSuchDevice` unless a device shares `sysfs_path`, else `serial`,
  else `by_id`, in which case the refusal is `FingerprintDiffers` with the field `matches` names for that nearest
  device; two exact matches is `Ambiguous` (identical serial-less twins on one path cannot occur, but never guess).
  The same job id twice, or two jobs bound to one device, is `Duplicate`. At `Plan` the helper records, per accepted
  job, the `Fingerprint` and the kernel name it bound; at `Start` it takes a second snapshot, looks for the exact
  fingerprint again, and if absent reports the diff against the device now at the recorded kernel name (or
  `NoSuchDevice`). A job refused at `Start` gets `Refused` and does not stop its siblings.
- **Opening.** The session builds the node path from its own snapshot's `kernel_name` (`/dev/<name>`, name checked
  to be `[a-z0-9]+` by a function in `raw`, not by the session) and opens through a `DeviceOpener` trait whose
  production impl calls `raw::open_device`. Tests pass an opener that returns `MemDevice`s. No wire message contains a
  path (a test greps the golden files for `/dev`).
- **Concurrency.** One thread reads stdin lines into a channel; the session loop selects on that channel and an
  event channel from the job threads (`std::sync::mpsc::recv_timeout` polling, 20 ms, no extra dependency). One
  thread per job runs `engine::run_job` with its own cancel flag; progress is relayed as `Progress`, the result as
  `Finished`. stdout is written by the session loop only.
- **Logging.** Nothing is written to disk; the helper never writes stderr except one line before exit on a protocol
  `Error` it cannot send.
- **spawn_helper** lives in `core/src/platform/spawn.rs` (exit codes and `pkexec` are OS knowledge). Pure pieces are
  tested: `launch_plan() -> Launch` (`Pkexec { path }`, or in `test-devices` builds `Direct { path }` from
  `$BLANKSLATE_HELPER` else the sibling of `current_exe`), `map_exit(status, before_ready) -> Error`
  (126 and 127 -> `Error::NotAuthorised`). `HelperConn` has `send(&ClientMsg)` and `recv() -> Option<HelperMsg>`
  and kills and reaps the child on drop. `Error` gains `NotAuthorised` (CLI exit 4 is wired by L2/J1).
- **Release has no direct path.** `Launch::Direct`, the env var read and the sibling lookup are all under
  `#[cfg(feature = "test-devices")]`. Tests: a runtime test `launch_plan_is_pkexec_without_test_devices`; a
  source-scan test in `feature_guard.rs` that every occurrence of `BLANKSLATE_HELPER` in `crates/` sits in a
  `cfg(feature = "test-devices")` item or a test; and a `cargo test` that the default build's `Launch` has one variant.
- **Polkit file** `packaging/polkit/org.blankslate.wipe.policy`: action `org.blankslate.wipe`, `auth_admin_keep`
  for active, inactive and any, `org.freedesktop.policykit.exec.path` annotation
  `/usr/libexec/blankslate/blankslate-helper`. A reference file; nothing installs it. A core test checks the action id,
  the annotation path equal to the constant `HELPER_INSTALL_PATH`, and `auth_admin_keep`.
- **Fuzz test claim (revised, review 4).** A flipped digit inside a field value can be another valid message, so
  the bead's "never a different valid message" cannot hold for values. The test asserts what is checkable:
  (a) a truncated golden is never accepted; (b) a mutant is never accepted as a different message *kind* than its
  source golden (flips, splices with duplicate keys, inserted newlines), after checking that no two kind tags are
  one byte apart; (c) unknown fields, a wrong or missing `v` and duplicate keys never parse; (d) no panic and no
  read beyond `MAX_LINE`. The report says the value-level guarantee is out of reach and why.
- **Dependencies:** `serde_json` becomes a dependency of core (it is a dev-dependency) and of the helper;
  `blankslate-core` becomes a dependency of the helper.

## Plan review (bs-3x3) decisions

1. **Mounted devices.** Option (b): G2 owns the mount rule, so this bead has no mounted-refusal test and adds no
   mount rule. Until G2 lands the helper's only backstop for a mounted stick is `O_EXCL` on open (EBUSY while a
   partition is mounted). `admit()` is an exhaustive `match` on `Verdict` with no wildcard arm, so G2's rename and
   `Blocked` are compile errors in the rebase, not silent passes.
2. **Wrong disk behind a reused kernel name.** The snapshot is taken **per job** at `Start`, immediately before that
   job's open. After `open`, the helper compares `dev.size()` and `dev.logical_sector()` with the job's fingerprint
   and drops the device without writing on a mismatch (`Refused`, field `capacity_bytes` or `logical_sector`);
   `MemDevice` test. Residual window, stated in the report: a replacement of identical size and sector size
   between the per-job snapshot and the open.
3. **running_from.** `main.rs` builds `LinuxPlatform::default().with_helper_path(current_exe())`. Not covered: under
   pkexec the caller's executable (and `$APPIMAGE`) is not in the helper's snapshot, so a CLI run from the stick being
   wiped is caught only by the CLI's own classify. Recorded as a known gap and filed as a bead (core::platform could
   resolve the parent pid's `/proc/<ppid>/exe`). Session tests: a device holding the helper's filesystem
   (`running-from-stick.json`) is refused at Plan and at Start.
4. **Fuzz** revised above.
5. **Caller disappearance.** EOF on stdin without `Bye`, or a failed stdout write, sets every cancel flag, waits for
   all job results, then exits (non-zero). Rust ignores SIGPIPE, so a write to a closed stdout surfaces as
   `io::Error`, which the session handles this way. Session test: reader closes mid-job, every cancel flag set, the
   session returns.
6. **Which verify step runs which test.** `cargo test --workspace` (default features) runs
   `launch_plan_is_pkexec_without_test_devices` and the `BLANKSLATE_HELPER` source scan in `feature_guard.rs`;
   `cargo test -p blankslate-core --features test-devices` runs the direct-path test. The helper's `test-devices`
   is a plain feature forwarding core's, with no dev-dependency enabling it, and the helper has no code under it, so
   `scripts/verify` is not changed.
7. **Binary test.** `crates/helper/tests/binary.rs` spawns `CARGO_BIN_EXE_blankslate-helper`: Hello -> Ready -> Bye
   exits 0; an over-64 KiB line -> `Error` and a non-zero exit; `Start` before `Plan` -> `Error`. No snapshot is
   taken on those paths and nothing under `/dev` is read.

## Files

- `crates/core/src/protocol.rs` (messages, `Version`, `parse_line`/`encode`, `read_line`, `MAX_LINE`),
  `crates/core/src/lib.rs`, `crates/core/src/error.rs`, `crates/core/Cargo.toml`
- `crates/core/src/platform/{mod.rs,spawn.rs}`
- `crates/core/tests/protocol.rs`, `crates/core/tests/protocol/*.json` (one golden per message), fuzz in the same file
- `crates/core/tests/feature_guard.rs` (helper manifest, `BLANKSLATE_HELPER` scan); `cfg_guard.rs` only if the
  new files need an allow-list entry
- `crates/helper/Cargo.toml` (deps, `test-devices`), `crates/helper/src/{gate.rs,session.rs,wire.rs,lib.rs,main.rs}`
- `crates/helper/tests/binary.rs`, `crates/helper/tests/session.rs` (fake platform, `MemDevice` opener), fixtures read from `fixtures/snapshots/` at
  run time through `CARGO_MANIFEST_DIR`
- `packaging/polkit/org.blankslate.wipe.policy`
- `docs/invariants.md` (one line: the helper re-derives every verdict from its own snapshot)

## Risks

- **G2 rebase.** Isolated by `admit` and by goldens that use `Protected` only. Tests that build a `Verdict::Candidate`
  fixture inline go through one helper in `tests/session.rs`.
- **Fingerprint twins.** Two serial-less sticks on one bus path: `Ambiguous` refuses rather than guess.
- **Hung job thread** at `Bye`: the session waits for results with the engine's stall timeout already bounding each
  call; the helper process exiting ends the thread. Documented, as in E1.
- **Test snapshot realism.** Session tests mutate fixture snapshots (swap appears, device vanishes and returns
  changed) with serde edits rather than new hand-written JSON.

## Testing

- Goldens for all 11 messages plus a refused-with-verdict and a finished-with-report variant; round trips for each.
- Fuzz: 20,000 cases, fixed seed, std xorshift (as `tests/property.rs`): byte flip, truncation, splice of two goldens,
  repeated and oversized lengths, inserted newlines.
- Session tests (fake `Platform` returning a scripted sequence of snapshots, `MemDevice` opener): happy path of two
  jobs in parallel; stale fingerprint after a replug (names the field, nothing opened); size mismatch after open; helper-filesystem
  device refused at Plan and Start; a swap that appears at `Start`; caller EOF mid-job; out-of-order `Start` and double `Plan`; `Cancel` of one of two jobs; oversize line;
  unknown version; a path-shaped field is rejected as unknown.
- Spawn: `launch_plan` in both feature configurations, `map_exit` table, the polkit file checks.
- `cargo test -p blankslate-core -p blankslate-helper`, then `scripts/verify` (reported with wall time).

## Progress

- [x] `protocol.rs`: messages, `Version`, parse/encode, bounded `read_line`, unit tests
- [x] goldens under `crates/core/tests/protocol/`, round trips, mutation fuzz test
- [x] `Error::NotAuthorised`, `platform/spawn.rs` (`launch_plan`, `map_exit`, `HelperConn`), release-has-no-direct-path tests
- [x] `packaging/polkit/org.blankslate.wipe.policy` and its test
- [x] helper manifest (core dep, serde_json, `test-devices`), `gate.rs` (`admit`), `wire.rs`
- [x] helper `session.rs` and `main.rs` (Plan, Start with second snapshot, Cancel, Bye, no paths)
- [x] `tests/session.rs` cases listed above, plus review 2, 3 and 5 cases; `tests/binary.rs` (review 7)
- [x] `docs/invariants.md` line; [x] `scripts/verify` green (51.8 s); rebase, push and report belong to the land step
