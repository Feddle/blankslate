---
plan_slug: m1-safe-cli-wipes
phase: implementation-plan
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m1-safe-cli-wipes/requirements.md
status: draft
created_at: '2026-10-22T18:45:00Z'
updated_at: '2026-10-22T18:45:00Z'
---

# Implementation Plan: M1 Safe CLI wipes

## Summary

Nine beads in one convoy, in two tracks that meet at the CLI `wipe` command. Then come the real-device suite and the
exit review.

- **Gate track (core, then CLI and app):**
  - G1: hard refusals and the holder walk.
  - G2: verdict v2, with resolvable blocks and warnings.
  - L2: CLI `list`/`show` on schema 2, and the exit codes.
  - N1: unmount, in the CLI and the app.
- **Helper track:**
  - E1: the wipe engine over `RawDevice`, helper-only, which can start at once.
  - P1: the protocol and the helper's own gate.
- **Joining:**
  - J1: the `wipe` command, jobs and history.
  - R1: the loop-device suite in verify.
  - X: the exit review.

```
G1 gate: holder walk, hard refusals ─┬─► G2 verdict v2 ─► L2 list/show, schema 2, exit codes ─┬─► N1 unmount (CLI + app badge) ─┐
                                     │                                                         │                                 │
                                     └─► P1 protocol + helper gate ───────────────────────────┼─► J1 wipe, jobs, history ─► R1 loop suite ─┴─► X exit review
E1 wipe engine (helper, RawDevice) ───────────────────────────────────────────────────────────┘
```

G1 and E1 start in parallel. G2 follows G1, because both edit `classify.rs`. P1 needs G1's fingerprint match and gate.
J1 needs P1, E1 and L2.

## Current System

Main is `bb7a8e7` (M0 closed; PRD §13.4 amended 2026-10-22).

- **`crates/core`** (about 2,000 lines with tests):
  - `snapshot.rs`: `SystemSnapshot` v1 with `block_devices` (with `holders`, `slaves`, `loop_backing_file` and the
    udev allowlist), `mounts` and `swaps`. Every new field needs a serde default, so the fixtures stay valid.
  - `discover.rs`: whole disks to `Device`, plus `empty_slots`.
  - `classify.rs`: `classify(&SystemSnapshot, &Device) -> Verdict { Candidate | Protected { reason } }`, with
    `Reason { SystemDisk, NotRemovable, Virtual, ReadOnly, NoMedium }`. The module comment names the M1 gap.
  - `model.rs`: `Fingerprint` (PRD §4.2 fields), `display_tag` and `size_label`.
  - `platform/{mod,linux}.rs`: `Platform { snapshot, watch }`.
  - `scrub.rs`: fixture anonymiser.
- **Tests:**
  - `tests/fixtures.rs` reads 9 fixtures in `fixtures/snapshots/`. `luks_root_on_usb_is_a_candidate_until_m1` pins
    the gap.
  - `tests/property.rs` is a std-only xorshift generator with a fixed seed, 2,000 iterations.
  - `tests/cfg_guard.rs` enforces invariant 2.
- **`crates/cli`:** `list [--all] [--json] [--watch]` with JSON schema 1, the hidden `capture-snapshot`, and `insta`
  snapshots. Exit 4 means "discovery failed", which clashes with PRD §8 (bs-5nl).
- **`crates/helper`:** a stub `main` that prints its version, with no dependencies.
- **`app/`:** Tauri 2 adapter (`list.rs`, `lib.rs`) and a Svelte 5 UI.
  - Components: `DeviceCard`, `DeviceGrid`, `ProtectedGroup`, `EmptySlotCard`.
  - IPC: `ipc/bindings.ts` from tauri-specta, plus mock scenarios for Playwright.
- **`scripts/verify`:** bun install, check, lint and build, then cargo fmt, clippy, test and `check -p blankslate-app`,
  the target-dir guard, then Playwright.
- **Dependencies today:** core has `serde`, `specta` and `udev`; the CLI has `clap`, `serde_json` and `insta`.
- **Lints:** `unsafe_code = "deny"` workspace-wide.
- **Machine:** 6 cores, 15 GB, 77 GB free. `pkexec`, `mkfs.exfat` and `mkfs.fat` are present. The loop wrapper is
  installed. No USB storage is attached.

## Proposed Implementation

### Cross-cutting rules (every bead)

- **Invariants 1-5 hold:**
  - Only the helper opens `/dev/*`, for writing and, from M1, for reading back.
  - OS code only in `core::platform` and `helper::raw`. Extend `cfg_guard.rs` to allow `crates/helper/src/raw/`.
  - The gate is pure over a snapshot. The CLI and app render verdicts and never decide.
- **`unsafe` is allowed only in `crates/helper/src/raw/linux.rs`,** for `ioctl`, `posix_memalign`/aligned buffers and
  `O_DIRECT` I/O. That file has an `#![allow(unsafe_code)]` with a `// SAFETY:` comment on every block. A test in
  `cfg_guard.rs` fails if `allow(unsafe_code)` appears anywhere else.
- **Snapshot changes** bump `SNAPSHOT_VERSION` to 2. Every field has a serde default, so the existing fixtures parse
  unchanged. New fixtures are generated through `tests/common` builders or captured and scrubbed, never hand-edited
  JSON from a real machine.
- **No test opens a real `/dev/*`,** except R1's suite under `BLANKSLATE_LOOP_TESTS=1` against wrapper-made loops.
- Commit messages cite the bead id and the PRD section (CLAUDE.md).

### G1. Gate: holder walk and hard refusals (PRD §5.1; bs-702, part of bs-6nq)

- **Snapshot v2 fields:**
  - `running_from: Vec<String>`: major:minor of the filesystems holding `/proc/self/exe`, the helper path and
    `$APPIMAGE`.
  - `dm`: device-mapper name, uuid and kind (crypt, LVM, other), read from `/sys/block/dm-*/dm/{name,uuid}`.
  - md level and members from `/sys/block/md*/md/`.
  - Swap entries resolved to major:minor.
  - The scrub rules extended for the new identifying values.
- **`classify` walks the stack.** It follows each essential mount's source down through `slaves` (dm, LVM, LUKS, md,
  partitions) to the whole disks, which are `SystemDisk { mounts }`. That replaces today's direct-mount and
  anonymous-device logic, which becomes a special case. Then the other refusals:
  - A device or partition with active swap: `Swap`.
  - Any partition or the disk itself with a holder: `InUse { holders }`, naming the holder kind (LVM VG, md array,
    LUKS mapping).
  - Running from it: `RunningFrom`.
  - Virtual kinds, as today.
- **`test-devices` feature** (core, CLI, helper; off by default): a loop device whose `loop_backing_file` starts with
  `/var/lib/blankslate-loop/` is classed as `Transport::Usb { speed: None }`, `Media::UsbStick`. Every other loop stays
  `Virtual`. A unit test checks that a non-wrapper loop is refused with the feature on.
- **`Fingerprint::matches(&self, other) -> Result<(), FingerprintDiff>`** compares every field and returns the first
  difference by name. The helper (P1) and J1 use it, never the tag (bs-6nq part 2).
- **Fixtures**, each with a near miss:
  - md member stick
  - swap on stick
  - LVM PV on stick, VG active
  - an open LUKS mapping, not essential
  - running-from stick
  - a soldered eMMC exists already
  - the `luks-root-on-usb` flip
  - two serial-less sticks on one hub port path, with the matches diff test
- **Property test.** Extend the generator with dm, LVM and md layers between `/` and its disks, so it checks that no
  device whose chain reaches an essential mount is ever wipeable.
- **Dependencies:** none.

### G2. Verdict v2: resolvable blocks, warnings, optical (PRD §4.1, §5.2; bs-ae7 core, bs-ynz, part of bs-6nq)

- **The verdict:**
  ```rust
  enum Verdict {
      Wipeable { warnings: Vec<Warning> },
      Blocked { blocks: Vec<Block>, warnings: Vec<Warning> },
      Protected { reason: Reason },
  }
  ```
  `Candidate` becomes `Wipeable`, and the CLI's schema 2 and the app's bindings rename it with it.
  - `Block`: `Mounted { mount_points }`, `OpenBy { processes }` and `LargeNeedsAck { capacity }` (over 512 GB).
  - `Reason` gains `Swap`, `InUse`, `RunningFrom`, `TooLarge` (over 4 TB) and `Optical` (bs-ynz).
  - `Warning`: `EfiSystemPartition`, `IsoHybrid` and `LinuxRoot { fs }`.
- **Snapshot v2 fields:**
  - `open_by: Vec<{ major_minor, process }>`, read from `/proc/*/fd` symlinks the user can read. Not visible means
    not listed. `O_EXCL` in the helper is the backstop.
  - Udev allowlist plus `ID_PART_ENTRY_TYPE` and `ID_PART_TABLE_TYPE`, for the warnings.
- **Rule order:**
  1. Protected rules first. Protected always wins.
  2. Then blocks.
  3. Then warnings.
  Mounted on a non-essential mount moves from wherever it is today to `Blocked`.
- **Display tag** (bs-6nq part 1): `size_label` reads MB below 1 GB, and the tag uses it. Snapshot tests cover it.
- **Tests:** a table test per new reason, block and warning over fixtures and builders. The property test still holds:
  it now counts `Blocked` as not wipeable.
- **Dependencies:** none.

### L2. CLI `list` and `show` on schema 2, and the exit codes (PRD §4.1, §8; bs-eeb, bs-5nl, bs-ynz)

- **`list`:**
  - The default view shows wipeable and blocked removable devices.
  - It also shows removable-transport devices that are `Protected` only for `ReadOnly` or `NoMedium`, greyed, with
    their reason (bs-eeb).
  - `--all` adds the rest.
  - `--json` prints schema 2:
    ```
    { "schema": 2, "removable": [...], "protected": [...] }
    ```
    Each device carries its verdict, blocks and warnings.
- **`show <device>`:** full details and the verdict with every reason, block and warning; `--json`. `<device>` is
  resolved by by-id path, tag suffix, serial or kernel name (PRD §8), in `cli/src/resolve.rs`, which J1 reuses.
  Ambiguity is a usage error listing the matches.
- **Exit codes:**

  | Code | Meaning |
  | :--- | :--- |
  | 0 | ok |
  | 1 | failed or cancelled |
  | 2 | usage |
  | 3 | refused |
  | 4 | not authorised |
  | 5 | discovery or system error |

  The table lives in one `cli/src/exit.rs` enum, `--help` prints it for every command, and each code has a test.
  `list` moves from 4 to 5 for "discovery failed" (bs-5nl).
- **App:** the Tauri bindings are regenerated. `DeviceCard` renders `Blocked` as the amber badge, with each block's
  text and no action yet. `DeviceGrid` shows read-only and no-medium removable devices greyed in the main grid
  (bs-eeb). Optical gets its reason text. The mock scenarios and Playwright screenshots are updated in both themes and
  viewed.
- **Tests:** `insta` snapshots of human and JSON output for `list` and `show` over the fixtures, the schema version
  asserted, and the resolver's match and ambiguity cases.
- **Dependencies:** none.

### N1. Unmount through UDisks2 (PRD §5.2, §8; bs-ae7 UI action)

- `Platform::unmount(&Device) -> Result<Vec<String>>` unmounts every mounted partition through UDisks2
  (`org.freedesktop.UDisks2.Filesystem.Unmount`) as the user.
- `blankslate unmount <device>`, with exit 0 when everything is unmounted. A polkit or UDisks refusal is 4, and other
  errors are 5.
- App: an *Unmount* button on the amber badge's popover, through a Tauri command `unmount(by_id)`. The list refreshes
  on the udev event. There's a Playwright scenario with a mounted stick, unmount and a refresh, screenshots viewed.
- **Tests:**
  - Against a session-bus fake: a `zbus` object server in the test exposing the one method.
  - A test that the platform resolves the right object path for each partition.
  - No real UDisks in `cargo test`.
- **Dependencies:** `zbus` (PRD §3.2), core only, blocking API. Tauri permissions gain only the new command.

### E1. Wipe engine (PRD §6.1, §6.2, §5.4; helper only)

- **`crates/helper/src/raw/mod.rs`:** the trait
  ```rust
  trait RawDevice: Send {
      fn size(&self) -> u64;
      fn logical_sector(&self) -> u32;
      fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize>;
      fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize>;
      fn flush(&mut self) -> io::Result<()>;          // fdatasync
      fn drop_cache(&mut self) -> io::Result<()>;     // BLKFLSBUF
      fn discard(&mut self, secure: bool) -> io::Result<DiscardResult>;
  }
  ```
  - **`raw/linux.rs`:** `open(path)` with `O_RDWR | O_EXCL | O_DIRECT | O_CLOEXEC`; size from `BLKGETSIZE64`, sector
    sizes from `BLKSSZGET`/`BLKPBSZGET`. Discard tries `BLKSECDISCARD` first, then `BLKDISCARD`.
  - **Aligned buffers:** one 4 MiB `AlignedBuf` per device for writes and one for verify. That's 8 MiB, under the 16 MiB
    per-device budget.
- **`crates/helper/src/engine/`:** `run_job(dev: &mut dyn RawDevice, job: &JobSpec, cancel: &AtomicBool,
  progress: &Sender<Event>) -> JobResult`.
  - **Methods:**
    - quick: zero the first and last 64 MiB
    - zero
    - random: ChaCha20 keystream from a per-job 32-byte seed from the OS
    - multipass: random with seed A, random with seed B, then zero
    - discard: discard, then the quick pass
  - **Verify:**
    - full: compare against the regenerated stream
    - sampled: 1% of the device in 1 MiB blocks at offsets from a ChaCha20 stream seeded per job, plus the first and
      last 64 MiB
    - none
  - **Bounds:** every write and read goes through one `checked_range(off, len, size)`, which panics in debug and
    returns an error in release before any I/O outside `[0, size)`.
  - **Errors:** a failed write is retried 3 times at that block, then split into sectors to find the bad ones. Bad
    ranges are merged and recorded, and the pass continues. A call that blocks longer than `stall_timeout` (default
    30 s, set per job) fails the job as `Unresponsive`. `ENODEV`, `ENXIO` or `EIO` on every retry with the device gone
    becomes `Removed`.
  - **Progress:** a `Progress { bytes_done, total, phase, speed_bps, eta_s }` event at least every 250 ms, and one at
    each phase change.
  - **Cancel:** checked between blocks. The result is `Cancelled { bytes_done }`, and the device is marked partially
    erased.
- **Parallel:** one OS thread per job. No shared buffer or lock in the I/O path; the only shared thing is the event
  channel.
- **Fakes** (in `#[cfg(test)]` and a `testkit` module):
  - `FileDevice`: a regular file, no `O_DIRECT`.
  - `MemDevice`: a script that can fail at an offset N times, return short writes, stall for a duration, or vanish
    after N bytes, and that records every write range.
- **Tests:** every method with full and sampled verify on `MemDevice` and `FileDevice`, plus:
  - bad-range recording and merging
  - retries
  - stall timeout
  - vanish becomes `Removed`
  - short writes
  - cancel mid-pass
  - no write outside the device under any script (property, std xorshift)
  - 8 parallel jobs where one fails, one is cancelled and the rest complete with identical results to running alone
  - random verify detecting a single flipped byte
  - the 16 MiB bound on buffers
- **Dependencies:** `libc` (ioctls, `O_DIRECT`, alignment) and `rand_chacha` + `rand_core` (PRD §3.2), seeded through
  `rand_core::OsRng` / `getrandom`.

### P1. Helper protocol and the helper's own gate (PRD §3.1, §4.2, §5.1.7, §11)

- **`blankslate-core::protocol`,** shared by the CLI and helper, serde types only, JSON-lines, `"v": 1` on every
  message.
  - Caller → helper:
    - `Hello { v, client }`
    - `Plan { jobs: [{ job_id, fingerprint, method, verify, ack_large }] }`
    - `Start`
    - `Cancel { job_id | all }`
    - `Bye`
  - Helper → caller:
    - `Ready { v, helper_version }`
    - `Accepted { job_id }`
    - `Refused { job_id, verdict | fingerprint_diff | reason }`
    - `Progress { job_id, ... }`
    - `Finished { job_id, result }`
    - `Error { message }`
  - Unknown fields are rejected (`deny_unknown_fields`). A message over 64 KiB, an unknown version or an out-of-order
    message ends the session with `Error`.
- **The helper** (`crates/helper/src/main.rs`, `session.rs`):
  1. Reads stdin and writes stdout.
  2. On `Plan`, takes its own `Platform::snapshot()` (it links the core), runs `discover` and `classify`, and finds
     each job's device by `Fingerprint::matches` against the fresh discovery. It never takes a path from the caller.
  3. Refuses a job that is not `Wipeable` (or `Blocked` only by `LargeNeedsAck` with `ack_large: true`), or whose
     fingerprint matches no device or differs.
  4. On `Start`, takes a **second** fresh snapshot and repeats the match and gate per job immediately before
     `RawDevice::open`, so a replug between `Plan` and `Start` is caught.
  5. Runs E1's engine per job.
  6. Logs nothing to disk; the caller writes history.
- **Starting the helper (core, `platform`):** `spawn_helper() -> HelperConn`.
  - **Release:** `pkexec /usr/libexec/blankslate/blankslate-helper` (a fixed path; the polkit action
    `org.blankslate.wipe` is in `packaging/polkit/org.blankslate.wipe.policy` as a reference file for the operator,
    `auth_admin_keep`). A pkexec exit 126 or 127 is mapped to "not authorised" (CLI exit 4).
  - **`test-devices` builds only:** spawn the helper binary next to the CLI directly as the user, or at
    `$BLANKSLATE_HELPER`. The release build has no such path, and a test checks it.
- **Tests:**
  - Golden JSON files for every message, in `crates/core/tests/protocol/`.
  - Round trips.
  - A std-only mutation fuzz test in `cargo test`: 20,000 cases of byte flips, truncation, splicing and huge lengths
    over the golden messages. The parser never panics and never accepts a mutated message as a different valid one,
    with a fixed seed. This stands in for a `cargo-fuzz` target, which needs nightly (Open Question 2).
  - Session tests with a fake platform and `MemDevice`s:
    - stale fingerprint, from a replug between Plan and Start: refused
    - a mounted device: refused
    - an out-of-order `Start`: error
    - `Cancel` of one job
    - the gate re-run seeing a new swap: refused
- **Dependencies:** `serde_json` in core (already a dev-dependency) and in the helper.

### J1. `wipe`, jobs and history (PRD §5.3, §5.4, §7, §8)

- **`blankslate-core::jobs`:** `plan(devices, method, verify) -> Plan` with the per-device method check (discard only
  where the snapshot says the device supports it) and the large-device acknowledgements.
- **`blankslate-core::history`:**
  - Appends one JSON line per job to `$XDG_DATA_HOME/blankslate/history.jsonl` (default
    `~/.local/share/blankslate/`), schema 1, fields as in requirements story 7.
  - Covers every outcome: completed, completed with bad ranges, failed, cancelled, removed, refused by the helper,
    refused before the helper. A dry run is not recorded.
  - Writes with `O_APPEND` and one `write` per line.
- **`blankslate wipe`** (`crates/cli/src/wipe.rs`):
  1. Resolve the devices (L2's resolver), snapshot, classify. Refuse with exit 3 and the reasons if any is not
     wipeable, before any confirmation.
  2. Print the confirmation list: tag, capacity, partitions and labels.
     - **Interactive** (stdin is a TTY): type the count, or the last 4 characters of the tag for one device. Each
       device over 512 GB is acknowledged by typing `large`.
     - **Non-interactive:** `--yes` plus a `--confirm <suffix>` per device, matched one to one, and
       `--ack-large <suffix>` per large device. Any mismatch is exit 2 before anything starts.
  3. `--dry-run` stops here, printing the plan; exit 0.
  4. Spawn the helper, `Hello`, then `Plan`. Every `Refused` is reported and recorded, and the rest go on. If all are
     refused, exit 3.
  5. 5 s grace: a countdown line. Ctrl-C (SIGINT) during it cancels everything; exit 1, recorded as cancelled with 0
     bytes.
  6. `Start`. Human output is one live line per device, redrawn at 4 Hz on a TTY: tag, phase, percent, speed, ETA.
     On a non-TTY, one line per phase change. `--json` writes `{"schema":1,"event":...}` lines.
  7. Ctrl-C during the wipe sends `Cancel all` and waits for the `Finished` messages.
  8. The summary per device: outcome, verify result, bad ranges, time. The §6.3 flash note follows a completed wipe.
  9. Exit 0 if all completed and verified (or `--verify none` completed), else 1.
- **`blankslate history [--json] [--device <tag|serial>]`.**
- **Tests:**
  - The confirmation parser: count, suffix, mismatches, large ack.
  - The CLI over a fake helper (a test binary speaking the protocol from a script):
    - all outcomes and exit codes
    - Ctrl-C in the grace period and mid-wipe, via a test hook in place of a signal
    - `--json` stream golden
    - history lines per outcome, in a temp `XDG_DATA_HOME`
  - `insta` snapshots of the human output.
- **Dependencies:** none beyond the above. TTY detection uses `std::io::IsTerminal`. SIGINT uses `ctrlc`, if the bead
  shows that std cannot do it cleanly; that would be the one dependency added here, and is named in Open Question 4.

### R1. Real-device suite on loop devices (PRD §11, §13.4)

- **`crates/cli/tests/loop_devices.rs`:**
  - `#[cfg(feature = "test-devices")]`, and it runs only when `BLANKSLATE_LOOP_TESTS=1`.
  - A `LoopDev` guard calls `sudo -n /usr/local/sbin/blankslate-loop attach N` and detaches on drop, even on panic.
  - Suite start detaches leftovers listed by `blankslate-loop list`.
- **Cases:**
  1. 4 loops of 64 MiB wipe in parallel with `zero`, `random` and `multipass`, each with full verify. Read back by the
     test as the user to confirm the content: zeros, or nonzero high entropy for random.
  2. `quick` on a loop with a GPT and FAT written first: the signatures are gone and the middle is untouched.
  3. `discard`, where the loop supports `BLKDISCARD` (it punches holes in the file), and a `sampled` verify.
  4. A stale fingerprint: confirm on a loop, then detach it and attach a fresh one, which gets the same `/dev/loopN`
     but a different backing file and sysfs data, before `Start`. The helper refuses.
  5. Removal mid-wipe: detach one of 3 loops during the pass, via the wrapper (`losetup -d` on an open device
     auto-clears on close). That job fails as `Removed`, or completes if the kernel kept it open. The test accepts
     only those two, and the other two complete.
  6. A snap loop (non-wrapper) is refused even in the test build.
  7. History has one line per job.
- **`scripts/verify`** gains a step after `cargo test`:
  ```
  BLANKSLATE_LOOP_TESTS=1 cargo test -p blankslate --features test-devices --test loop_devices
  ```
  If `sudo -n /usr/local/sbin/blankslate-loop list` fails, verify **fails** with the hint to install
  `scripts/host/`. It never skips.
- **Release check:** `cargo build --release -p blankslate -p blankslate-helper` in verify, then a test that the
  binaries contain no `test-devices` marker string (`BLANKSLATE_TEST_DEVICES_BUILD`, defined only under the feature),
  and that `cargo tree -e features` shows the feature off.
- **Throughput sanity, reported and not asserted:** the suite prints MB/s per job, and a `dd bs=4M oflag=direct` to
  the same loop for comparison.

### X. Exit review (PRD §12 M1)

- **No real sticks and no operator steps in M1** (operator, 2026-10-22). The real-stick run and the `pkexec` run of the
  installed helper move to M2's exit (PRD §12).
- **Run on this machine, test build, loop devices from the wrapper:**
  1. `blankslate list --all`, `show` and `--json` (vda protected as the system disk; snap loops refused; wrapper loops
     wipeable).
  2. A dry run.
  3. A `wipe` of 4 loops in parallel with `zero` and full verify, then `random` with sampled verify on one.
  4. A stale fingerprint: detach and re-attach between confirmation and the end of the grace period. It must be
     refused.
  5. A detach mid-wipe; the others finish.
  6. `history`.
  7. The release build's `blankslate wipe` against a wrapper loop is refused (no `test-devices` code), and its helper
     spawn goes through `pkexec`. Run it with `--dry-run` only.
- **Measure and record:** throughput per loop against `dd bs=4M oflag=direct` (loops are page-cache backed, so it is
  a sanity figure, not the §3.4 target), and helper RSS per active device (≤ 16 MiB).
- **Review in the bead notes:** requirements stories 1-9 item by item, pass or miss with evidence, and the list of
  every §5.1 refusal with its fixture. Anything found is filed for M2 with the `m2` label.

## Testing

- `scripts/verify` is green after every bead. From R1 on, it includes the loop suite and the release check.
- **Core gate:** a table test per rule over fixtures, a near miss per hard refusal, and the extended property test.
- **Engine:** `MemDevice` and `FileDevice` fakes for every failure mode, plus the bounds property.
- **Protocol:** goldens, round trips, mutation fuzz, and session tests with a fake platform.
- **CLI:** `insta` snapshots, the fake-helper outcome matrix, and exit-code tests.
- **App:** Playwright scenarios for blocked, greyed and unmount, with screenshots in both themes viewed by the bead.
- **Real devices:** R1 in every verify, and X on real sticks once.

## Rollout

1. G1 and E1 in parallel.
2. Then G2, then P1, after G1.
3. Then L2, after G2.
4. Then N1 and J1. J1 needs P1, E1 and L2.
5. Then R1, then X.

Each bead goes through feddle-flow, one at a time per conflicting area. G1 with E1, and N1 with J1, can run in parallel
because they touch disjoint crates. Plan review is on for G1, E1, P1 and J1, the safety-critical ones.

## Open Questions

1. ~~Real sticks for the exit.~~ **Settled 2026-10-22: dropped from M1.** The PRD §12 M1 exit criterion is loop devices
   only, and the real-stick parallel wipe through `pkexec` and the installed helper is added to M2's exit criteria.
2. **Fuzzing.** PRD §11 asks for "a fuzz target for the parser". `cargo-fuzz` needs a nightly toolchain, and the repo
   pins stable. **Proposed: a std-only mutation fuzz test inside `cargo test`, in the style of the property tests;**
   a `cargo-fuzz` target can come later if wanted.
3. **`unsafe` in the helper.** O_DIRECT, ioctls and aligned buffers need `unsafe` (through `libc`). **Proposed: allowed
   only in `crates/helper/src/raw/linux.rs`, with a SAFETY comment per block, enforced by a test.** The alternative,
   `rustix`, still needs `unsafe` for the block ioctls.
4. **Dependencies.**
   - **Proposed:** `libc`, `rand_chacha`, `rand_core` and `getrandom` (helper), and `zbus` (core, for unmount).
   - **Only if J1 shows that std can't handle Ctrl-C cleanly:** `ctrlc` (CLI).
   - **Dev-only:** none new.
5. **CLI flags beyond PRD §8.**
   - **Proposed:** `--ack-large <suffix>` for devices over 512 GB in non-interactive runs.
   - Exit code 5 for discovery or system errors.
   - A PRD §8 update in L2.
6. **The M1 app scope.** **Proposed: render the new verdicts (amber blocked badge, greyed read-only and no-medium
   devices, the optical reason) and the Unmount action in M1;** the erase flow stays M2.
