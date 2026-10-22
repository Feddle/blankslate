# Plan: loop-device suite in verify, and the release build check (bs-g81, M1 R1)

Spec: PRD §11, §12 (M1 exit), §13.4; requirements story 9. Design: `plans/m1-safe-cli-wipes/implementation-plan.md`
section R1 (approved 2026-10-22). This file only records what that design leaves open. Do not edit `scripts/host/`.

## Decisions

- **Helper binary.** The suite drives the real `blankslate-helper` as the user through `Launch::Direct` (test-devices).
  The helper is not a dependency of `blankslate`, so `cargo test -p blankslate --features test-devices` does not build
  it. verify runs `cargo build -p blankslate-helper --features test-devices` first; the suite finds
  `<target>/<profile>/blankslate-helper` from `current_exe()` at run time (as `tests/spawn.rs` does for `fake-helper`)
  and fails with the build hint if it is missing. A wrong helper (built without the feature) would see loops as
  `Virtual` and refuse everything, so the suite also checks that the helper binary holds the marker below.
- **Marker.** `BLANKSLATE_TEST_DEVICES_BUILD` is a `&str` const in core defined only under `cfg(feature =
  "test-devices")` and read through `std::hint::black_box` inside the existing `transport_of` test-devices branch
  (compiled into both the CLI and the helper, so the string survives linking). `feature_guard.rs` is checked for the new
  mention and extended if its allowlist needs it.
- **Release check.** verify builds `cargo build --release -p blankslate -p blankslate-helper` (no features), then a
  test `crates/cli/tests/release_build.rs` (default features, so it runs in `cargo test --workspace`; it skips with a
  clear message only when no release binaries exist, and verify always builds them first, so in verify it never skips)
  reads both binaries and asserts the marker is absent, and runs `cargo tree -e features` to assert `test-devices` is
  off for the default build. The release build uses the per-checkout target dir verify exports.
- **Gating.** `loop_devices.rs` is `#![cfg(feature = "test-devices")]`; each test returns early with a printed note
  unless `BLANKSLATE_LOOP_TESTS=1` (so the plain `cargo test -p blankslate --features test-devices` step stays
  loop-free). The verify step sets the variable and passes `--test loop_devices`, and first runs
  `sudo -n /usr/local/sbin/blankslate-loop list`; if it fails, verify fails with the hint to install `scripts/host/`
  (README Setup / `scripts/host/README.md`). Never a skip.
- **Driving a wipe.** In-process `blankslate::wipe::run` with `LinuxPlatform` (real discovery), a spawn closure making
  `HelperConn::spawn(&Launch::Direct{..})` boxed in `Threaded`, a temp history file, `--yes --confirm <suffix>` and
  `grace_secs: 0`. Jobs run in one `run` call with several devices so parallelism is the engine's. Devices are named by
  the kernel name of each wrapper loop; the test asserts each resolves to `Wipeable` first.
- **LoopDev guard.** `attach(mb)` parses the `/dev/loopN` line, `Drop` runs `detach` and ignores an already-gone device.
  `cleanup_leftovers()` runs once at suite start (a `Once`), detaching everything `list` shows. Tests share the
  suite-wide lock so cases that attach loops do not see each other's devices as leftovers; the cases run serially via a
  static mutex (parallelism under test is inside one wipe, not across tests).
- **Read-back as the user.** The wrapper chowns the loop to the user, so the test reads `/dev/loopN` with plain
  `File::open` (a read, not a write: invariant 1 concerns writes, and plan R1 states the read-back). Entropy check for
  `random`: no 4 KiB block all zero and a byte histogram over the 64 MiB with every value present.
- **Case 5 (detach mid-wipe).** Three 64 MiB loops, `multipass`; a thread waits for the first progress line from the
  victim (or a short sleep), then runs `sudo -n blankslate-loop detach` on it. Accept only `removed` or `completed` for
  the victim's history line; the other two must be `completed`. The victim's guard `Drop` tolerates the refused/absent
  detach.
- **Case 6 (snap loop).** Needs a loop not backed under `/var/lib/blankslate-loop/`. Agents have no sudo for plain
  `losetup`, so the test uses the live system's snap loops if any exist (`/dev/loopN` with a `/var/lib/snapd` backing
  file) and otherwise runs the same check against a fixture snapshot built with a non-wrapper backing path (core's
  builders). Which one ran is printed. If neither is possible it is a hard failure, not a skip.
- **Throughput.** Per job MB/s from the finished report and wall time, printed with `eprintln!`; one `dd bs=4M
  oflag=direct` of the same size to a fresh loop (via `std::process::Command`, as the user) printed beside it. Neither
  is asserted. Both go into the bead notes.

## Files

- `crates/cli/tests/loop_devices.rs` (new), `crates/cli/tests/release_build.rs` (new).
- `crates/core/src/discover.rs` (marker const and its use), `crates/core/tests/feature_guard.rs` (only if needed).
- `scripts/verify` (helper build, wrapper check, loop step, release build and check), `README.md` (Setup and verify
  description). `crates/cli/Cargo.toml` only if a `[[test]]` entry is needed; no new dependencies.

## Risks

- Parallel full verify on 4 x 64 MiB with O_DIRECT could be slow on a busy machine; sizes stay 64 MiB.
- Removing a loop mid-wipe may auto-clear and complete rather than fail: the accepted outcomes cover both.
- The helper binary in the shared per-checkout target dir is rebuilt with different features across verify steps; the
  loop step builds it immediately before the suite, and the release build uses the `release` profile dir.
- A host without the wrapper makes verify fail by design (acceptance criterion).

## Testing

`scripts/verify` is the bar. Manually also: rename the wrapper path check (point verify at a missing path via a temp
copy) to confirm the hint, run the suite twice to confirm no loop is left (`blankslate-loop list` empty), and add a
`--features test-devices` release build to see the release test fail.

## Plan review changes (bs-99yt), as built

1. Stale case: the replacement has another size (64 -> 32 MiB) on the same `/dev/loopN` (else the test fails); the hook
   is the spawn closure in `wipe::Env`; expect `Exit::Refused`, the reason names `capacity_bytes`, the new loop keeps
   the 0xAA the test wrote. History gets one `refused_by_helper` line (the review said none; `Run::settle` writes it).
2. A flock on `$XDG_RUNTIME_DIR` or the temp dir is held for the whole test process; leftovers are cleared under it;
   `zz_no_loop_is_left_attached` and `LoopDev::drop` poll `list`.
3. `loop_devices.rs` is the one test file that opens loops (docs/invariants.md 1); `feature_guard.rs` fails if another
   test line opens a `/dev/` path. Test fds are `sync_all`ed and closed before the helper's `O_EXCL` open.
4. Case 5 uses a 512 MiB victim and a channel-fed event writer: the detach happens at the victim's first progress
   event, and the test fails if the victim had already finished. Which of removed or completed was seen is printed
   (`Removed` stays covered by the helper's MemDevice tests).
5. verify builds the release binaries before `cargo test --workspace`, with `BLANKSLATE_RELEASE_CHECK=1` so missing
   binaries fail.
6. Positive control: a unit test of the scan, the marker check on the CLI test build and the helper, and the release
   scan also asserts `BLANKSLATE_HELPER` is absent; `cargo tree -p blankslate -p blankslate-helper -e features
   --offline --locked` shows no `test-devices` line. `feature_guard.rs` needed no change for discover.rs (it scans manifests).
7. Preflight (wrapper `list` and `cmp` with `scripts/host/`) at the top of verify; the suite runs under `timeout 1200`
   with `--nocapture --test-threads=1`, so the MB/s lines are in verify's output.
8. Case 6 requires a live non-wrapper loop and fails without one; it asserts exit 3, no helper spawn and one
   `refused_before_helper` line.
9. (a) Discard: asserts `discard_max_bytes` > 0, zeros after, verify passed, `discard_secure` recorded (false on a
   loop). (b) Poison-tolerant mutex; it and the flock are the in-process and cross-process locks. (c) MB/s = bytes
   written / wall time of the whole run (all four jobs in parallel, verify included); dd is a 64 MiB write with
   `oflag=direct` plus a buffered read back (this machine's uutils dd rejects `iflag=direct` on a loop). (d) Refused
   cases assert their one refusal line.

Found while building: the wrapper's loops of one size share a display tag (no serial), so `--confirm` cannot tell them
apart; cases that wipe several use different sizes. `BLKFLSBUF` needs CAP_SYS_ADMIN, which the user-run helper lacks,
so `LinuxDevice::drop_cache` tolerates permission denied in a test-devices build only (reads are `O_DIRECT`).

## Progress

- [x] Marker const in core and its use in `transport_of`; feature_guard still green
- [x] `loop_devices.rs`: LoopDev guard, leftovers cleanup, helper locator, gating
- [x] Case 1: 4 parallel loops, zero/random/multipass, full verify, read-back
- [x] Case 2: quick with GPT and FAT signatures
- [x] Case 3: discard and sampled verify
- [x] Case 4: stale fingerprint refused
- [x] Case 5: detach mid-wipe
- [x] Case 6: snap loop refused
- [x] Case 7: one history line per job
- [x] Throughput report with dd comparison
- [x] `release_build.rs`
- [x] `scripts/verify` steps and README
- [x] scripts/verify green (9m36s); notes on the bead (throughput, dd)
