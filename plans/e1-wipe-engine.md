# E1 wipe engine (bead bs-skh, M1 convoy bs-896)

Feature: `RawDevice` trait and Linux impl, five wipe methods, full and sampled verify, bad ranges, cancel, progress,
fakes. Helper crate only; nothing is wired to a CLI (P1 and J1 do that). No test opens `/dev/*`.

The design is `plans/m1-safe-cli-wipes/implementation-plan.md`, "Cross-cutting rules" and "E1". It is not restated
here. This file holds what that design leaves open, the decisions, and the Progress checklist.

## Decisions

- **Library target.** `crates/helper` is a bin-only stub. Add `src/lib.rs` (`pub mod raw; pub mod engine;
  pub mod testkit;`) so tests and P1 can use the engine; `main.rs` stays a stub. The engine is generic over
  `&mut dyn RawDevice`, so the fakes are plain `testkit` code (not `#[cfg(test)]`-only) that P1's tests can reuse.
- **Types** live in `engine`: `JobSpec { method, verify, stall_timeout, seed override for tests }`, `Method`,
  `Verify`, `Phase`, `Event::Progress`, `JobResult` (`Done { bad_ranges, verified }`, `Cancelled { bytes_done }`,
  `Unresponsive`, `Removed`, `Failed`), `BadRange { off, len }`. No serde yet; P1 owns the wire format.
- **Unsafe.** Workspace lint is `unsafe_code = "deny"`, so `raw/linux.rs` uses `#![allow(unsafe_code)]` with a
  `// SAFETY:` per block. `cfg_guard.rs` gains: `crates/helper/src/raw/` is an allowed OS-code dir, and any
  `allow(unsafe_code)` outside `raw/linux.rs` fails (tested with a synthetic string, as the existing tests do).
- **Aligned buffer.** `AlignedBuf` (4 MiB, 4096-aligned) in `raw/linux.rs` via `std::alloc` with `Layout` (no
  `posix_memalign` needed); the engine takes buffers through a safe `raw::AlignedBuf` wrapper that the fakes also use,
  so the engine's 8 MiB budget (write + verify) is one code path. Test asserts `2 * BLOCK <= 16 MiB`.
- **Block loop.** Block = 4 MiB, tail block shortened to a multiple of `logical_sector` (device sizes are sector
  multiples). Short writes continue from the written offset; a zero-length write counts as a failed attempt.
- **Error ladder.** Per block: 3 attempts; then split into sectors, each sector 3 attempts; sectors that still fail
  become bad ranges, merged when adjacent. Errors `ENODEV`/`ENXIO` (and `EIO` plus a failed `size()`-style probe via
  `read_at(0)`) classify as `Removed`. Stall: each I/O runs on the job thread, so the stall is measured by the call's
  elapsed time exceeding `stall_timeout` after it returns, and by a watchdog flag for calls that never return
  (the watchdog thread only sets an atomic; the job thread reports `Unresponsive` when it can, and the supervisor
  in P1 owns abandoning a hung thread). MemDevice stall is a sleep longer than the timeout.
- **Random streams.** `ChaCha20Rng` seeded from `getrandom` per job (32 bytes), per-pass seeds A/B for multipass.
  Verify regenerates the stream from the seed and compares block by block; the first mismatch is reported as a
  verify failure with its offset, and verification continues to count them (capped list).
- **Sampled verify.** ~1% of the device as 1 MiB blocks at sector-aligned offsets drawn from a ChaCha20 stream
  seeded per job (de-duplicated), plus the first and last 64 MiB (clamped to device size). Devices smaller than the
  sample plan are verified in full. For zero passes sampled verify compares to zeros; for random, to the stream at that
  offset (ChaCha20 `set_word_pos` makes this seekable).
- **Quick** zeroes the first and last 64 MiB (clamped, no overlap double count); **discard** calls
  `discard(true)` then `discard(false)` on `Unsupported`, records `DiscardResult`, then runs quick; a discard
  failure other than Unsupported is a job failure, never silently skipped.
- **Progress.** Sent over `Sender<Event>` at phase change and at least every 250 ms (checked per block, and per
  retry/sector step so slow devices still report). Speed is a moving figure over the last ~2 s; eta from it.
- **Cancel.** `AtomicBool` checked before each block (and each sector in the split path); result is
  `Cancelled { bytes_done }`.
- **Parallelism.** `run_jobs` is not needed here; a test spawns one `std::thread` per job with its own device,
  buffers and seed. No shared lock in the I/O path; the `Sender` is the only shared item.
- **Dependencies** (approved): `libc`, `rand_chacha`, `rand_core`, `getrandom`, helper only. Checked for the
  versions that resolve with rust 1.99 and that `cargo deny`-style checks (none in verify) are not needed.

## Files

- `crates/helper/Cargo.toml`, `crates/helper/src/lib.rs`
- `crates/helper/src/raw/{mod.rs,linux.rs}`
- `crates/helper/src/engine/{mod.rs,bounds.rs,pass.rs,verify.rs,errors.rs}` (split by what the code does)
- `crates/helper/src/testkit.rs` (FileDevice, MemDevice)
- `crates/helper/tests/engine.rs` (and `tests/property.rs`, std xorshift)
- `crates/core/tests/cfg_guard.rs` (only that file in core)

## Risks

- `O_DIRECT` alignment of buffer, offset and length: the engine only issues sector-aligned I/O; `checked_range`
  also rejects unaligned ranges. Linux code is compiled and unit-tested without a device (ioctl wrappers are thin;
  R1's loop suite exercises them).
- Hung syscalls cannot be cancelled from the job thread; see Stall above. Documented, not hidden.
- Property test runtime: use small devices (a few MiB) and a reduced block size parameter for tests so verify
  stays fast; the 4 MiB constant is still asserted.

## Testing

As in the E1 section of the implementation plan, plus the acceptance criteria on bs-skh. Done is `scripts/verify`
green; report its result and wall time.

## Progress

- [ ] Cargo deps, `lib.rs`, module skeleton
- [ ] `RawDevice`, `AlignedBuf`, `checked_range`
- [ ] `raw/linux.rs` (open flags, ioctls, discard, flush, SAFETY comments)
- [ ] `cfg_guard.rs` update
- [ ] testkit: FileDevice, MemDevice (fail N times, short writes, stall, vanish, write log)
- [ ] engine: passes (quick, zero, random, multipass, discard)
- [ ] engine: full and sampled verify, flipped-byte detection
- [ ] engine: retry, split, bad-range merge; Unresponsive; Removed
- [ ] engine: progress and cancel
- [ ] tests: all methods x verify x both fakes, error cases, property test, 8 parallel jobs, buffer bound
- [ ] `scripts/verify` green; land
