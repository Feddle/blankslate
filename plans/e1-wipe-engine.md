# E1 wipe engine (bead bs-skh, M1 convoy bs-896)

Feature: `RawDevice` trait and Linux impl, five wipe methods, full and sampled verify, bad ranges, cancel, progress,
fakes. Helper crate only; nothing is wired to a CLI (P1 and J1 do that). No test opens `/dev/*`.

The design is `plans/m1-safe-cli-wipes/implementation-plan.md`, "Cross-cutting rules" and "E1". It is not restated
here. This file holds what that design leaves open, the decisions, and the Progress checklist.

## Decisions

Revised after the plan review (bs-789); the numbers refer to its 17 points.

- **Library target.** `crates/helper` gains `src/lib.rs` (`raw`, `engine`, and `testkit` behind the `testkit`
  cargo feature, enabled for this crate's own tests by a self dev-dependency, so the production helper does not
  ship the fakes). `main.rs` stays a stub. (11)
- **Trait deviates from the design** in two ways: `discard(off, len, secure)` takes a range and goes through the
  same bounds guard as writes (1); `classify(&Error) -> IoFault {Gone, Transient, Bad}` and `is_gone()` keep
  errno knowledge in `raw` and are scripted in the fakes (4).
- **Bounds.** One `raw::check_range(off, len, size, sector)` (non-empty, sector-aligned, in `[0, size)`, overflow
  safe). The I/O guard calls it before every write, read and discard chunk; a violation is a `debug_assert!` and a
  `Failed` job in release. `MemDevice` also counts out-of-range calls itself, so the property test does not trust
  the engine's own guard. Discard is scripted in the property test. (1)
- **Hung calls (2).** Each job owns one I/O worker thread that holds the device; the job thread sends a request and
  waits `recv_timeout(stall_timeout)`. A call that never returns ends the job as `Unresponsive` and the worker and its
  fd are abandoned (the helper process outlives them harmlessly). "One thread per job" is therefore one job thread
  plus one I/O worker. The stall rule is per call: discard runs in chunks (`discard_chunk`, default 256 MiB) and
  flush/drop_cache are single calls with their own window. A call that returns but took longer than the timeout on
  the injected clock is also `Unresponsive`. Tests: a fake clock stall and a fake that never returns. (2, 16)
- **Error ladder (3).** Per block: 3 attempts; `Transient` errors (EINTR/EAGAIN) retry without spending one (capped at
  100). After 3 failures, `is_gone()` is probed before splitting; `Gone` becomes `Removed`. Then sector by sector, 3
  attempts each; failing sectors become merged bad ranges. Caps: 1024 ranges or 16384 bad sectors ends the job as
  `Failed("too many bad sectors")` with the ranges so far; this also bounds memory.
- **Verify rule (5).** Verify covers exactly the ranges the last pass wrote: zero/random: the whole device;
  multipass: the final zero pass; quick and discard: the head and tail regions only (a discard leaves
  device-defined content elsewhere). Sampled verify = those edge regions plus about 1% of the device in
  `min(1 MiB, block)` blocks at offsets drawn lazily from a seeded ChaCha20 stream (no list of offsets; 16 MiB
  budget safe); when the plan is already only the edges, sampled equals full.
- **Verify and bad ranges (6).** Sectors recorded as unwritable are skipped. A read that fails 3 times is split by
  sector and unreadable sectors are recorded as `unreadable` (not as mismatches); gone/stall are classified like
  writes; the device cache is dropped (`BLKFLSBUF`) first, and a failure to do so is a failed job.
- **Result contract (7).** `JobResult::{Done, Cancelled, Failed{reason}, Removed, Unresponsive}`, each carrying a
  `Report { bytes_done, phase, bad_ranges, discard: Option<DiscardResult{secure}>, verify: VerifyOutcome, peak_bytes }`.
  `VerifyOutcome::{Skipped, Passed, Failed{mismatched_bytes, first_offsets (cap 16), unreadable}}`.
  `Report::is_clean()` is false for any bad range or failed verify; J1 must not show "wiped" otherwise. A plain
  discard (`secure: false`) is recorded as such because it is not a secure erase.
- **Buffers and unsafe (8, 9).** `AlignedBuf` is safe code (a `Vec` over-allocated by 4096, aligned subslice) in
  `raw/mod.rs`, so the fakes use it too. `raw/linux.rs` uses `FileExt::{read_at, write_at}`,
  `OpenOptionsExt::custom_flags`, `File::sync_data`; `unsafe` is only the six `ioctl` calls. `LinuxDevice::from_file`
  takes an open `File` (regular file: its length and 512-byte sectors; block device: ioctls), so the pread/pwrite/sync
  path and errno classification are unit-tested on a temp file, and the open flags are asserted. Untested until R1:
  the real `BLK*` ioctls, `EBUSY` from `O_EXCL`, and `O_DIRECT` alignment on a real device.
- **cfg_guard (10).** `OS_DIRS` = exactly `crates/core/src/platform` and `crates/helper/src/raw`. A second scan
  reports the `unsafe` token anywhere except `crates/helper/src/raw/linux.rs`, plus `allow`/`expect`/`warn` of
  `unsafe_code` (including inside `cfg_attr` and multi-line attributes); a manifest scan requires `[lints]
  workspace = true` in every member, forbids `[lints.*]` tables and `unsafe_code` in member manifests, and requires
  the root to deny it. Red tests for each spelling. `cfg(target_os)` in `raw/mod.rs` is only `open_device`.
- **FileDevice (11).** `std::io` Seek/Read/Write only, refuses anything that is not a regular file before opening
  (`metadata().is_file()`); tests assert `/dev/null`, `/dev/zero` and `/` are refused (stat only, never opened).
- **Clock (12).** `engine::Clock` (system by default, `testkit::FakeClock`); stall, speed/ETA and cadence read it, and
  `MemDevice` stalls by advancing it. One real-time test (the never-returning call, 200 ms) remains.
- **Budget (13).** `BufBudget` counts live and peak bytes of every `AlignedBuf`; a test at the real 4 MiB block asserts
  the peak is two buffers and `Report::peak_bytes` (peak plus the bound of the capped lists) is at most 16 MiB.
- **Parallel (14).** One test per failure kind (Failed via a failing flush, Removed via vanish, Unresponsive via a hang)
  and one cancelled job; the other six equal the alone-run in result and final device bytes (fixed seed).
- **Tails (15).** Runs at the real block size on 9 MiB + 512 (sector 512) and 9 MiB + 4096 (sector 4096); a size that
  is not a sector multiple (or 0) fails before any I/O.
- **Ordering (16).** `MemDevice` logs ops in order; tests assert write, flush, drop_cache, read, and a flush after every
  pass of multipass.
- **Progress (17).** `bytes_done`/`total` are per phase (`Discard`, `Pass{n,of}`, `Flush`, `Verify`); an event at each
  phase start and end and at least every 250 ms between; speed and ETA over a ~2 s window; a dropped receiver is
  ignored.
- **Random streams.** ChaCha20 seeded from `getrandom` per job (or `JobSpec::seed` in tests); pass A, pass B and the
  sample offsets are derived sub-seeds. The keystream is seekable (`set_word_pos`), so verify regenerates any offset.
- **Dependencies** (approved): `libc`, `rand_chacha`, `rand_core`, `getrandom`, helper only. `Cargo.lock` changes
  accordingly (libc stays at 0.2.190).

## Files

- `crates/helper/Cargo.toml`, `Cargo.lock`, `crates/helper/src/lib.rs`
- `crates/helper/src/raw/{mod.rs,linux.rs}`
- `crates/helper/src/engine/{mod.rs,io.rs,pass.rs,verify.rs,source.rs,ranges.rs,progress.rs,clock.rs}`
- `crates/helper/src/testkit.rs`
- `crates/helper/tests/{engine.rs,property.rs,common/mod.rs}`
- `crates/core/tests/cfg_guard.rs`, `docs/invariants.md` (wording for invariant 2)

## Risks

- A hung syscall abandons its worker thread and fd; fine for a process that ends with the job, and P1's helper must
  not reuse the device in that process.
- `O_DIRECT`, the real ioctls and `EBUSY` are exercised only by R1's loop suite.

## Testing

As in the E1 section of the implementation plan and the acceptance criteria on bs-skh. Done is `scripts/verify` green.

## Progress

- [x] Cargo deps, `lib.rs`, module skeleton
- [x] `RawDevice`, `AlignedBuf`, `check_range`
- [x] `raw/linux.rs` (open flags, ioctls, discard, flush, SAFETY comments)
- [x] `cfg_guard.rs` update
- [x] testkit: FileDevice, MemDevice (fail N times, short writes, stall, vanish, write log)
- [x] engine: passes (quick, zero, random, multipass, discard)
- [x] engine: full and sampled verify, flipped-byte detection
- [x] engine: retry, split, bad-range merge; Unresponsive; Removed
- [x] engine: progress and cancel
- [x] tests: all methods x verify x both fakes, error cases, property test, 8 parallel jobs, buffer bound
- [x] `scripts/verify` green (41.9 s wall); landing is the land step
