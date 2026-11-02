# bs-980h — M2 H1: helper identity gaps (diskseq on the opened device, AppImage caller, helper Discard gate)

Spec: PRD §4.2, §5.1 rules 4 and 7; requirements story 7. Design: `plans/m2-desktop-app/implementation-plan.md`,
section "H1" (approved 2026-11-02). That design is not restated here. This file records only what it leaves open,
the decisions made, and the Progress checklist. Supersedes bs-3yph, bs-jbsa, bs-gntl. No new dependencies.

## Decisions the design leaves open

1. **`diskseq` on the device.**
   - `RawDevice::diskseq(&self) -> io::Result<Option<u64>>` has a default body returning `Ok(None)`.
   - `LinuxDevice` overrides it: for a block device it calls `ioctl_u64(&file, BLKGETSIZE64-style BLKGETDISKSEQ)`.
     `ENOTTY` maps to `Ok(None)` (kernels before 5.15). Any other error is returned.
     A regular file (`block == false`) returns `Ok(None)`.
   - The new `unsafe` is nothing new: it reuses `ioctl_u64`, which already carries a SAFETY comment. The
     comment on `ioctl_u64` is widened from "size query" to "read-only `u64` query" and names `BLKGETDISKSEQ`
     (`_IOR(0x12, 128, __u64)`, `0x8008_1280`). No unsafe appears outside `raw/linux.rs`.
2. **Where the check goes in `open_job`.** In the existing `match field` chain, after `logical_sector`:
   `dev.diskseq()` is `Ok(Some(n))`, `fp.diskseq != 0`, and `n != fp.diskseq` gives `field = "diskseq"`.
   - A device error from `diskseq()` (not ENOTTY) is a refusal `OpenFailed { message }`: a device that cannot
     answer a read-only identity query is not written. `dev` is dropped on every refusal path, which closes the fd.
   - The stale comment above the check (the "window left ... bs-3yph" sentence) is rewritten, since the window is closed.
3. **Test doubles.** `Script` gets `diskseq: Option<u64>`, default `None`. `MemDevice` returns it from `diskseq()`.
   `FileDevice` gets a `with_diskseq(u64)` builder. No existing test changes behaviour: the default is `None`.
4. **AppImage.** `caller_exe` is split so the environ read is its own helper, `caller_appimage(proc, ppid)`,
   returning `Option<(u64, PathBuf)>` the same way. `running_from_at` pushes its `locate(...)` result next to the
   exe entry, under the same `self.caller` guard and the same `ppid <= 1` rule.
   - Parsing: read `<proc>/<ppid>/environ` as bytes, split on NUL, take the first entry starting with `APPIMAGE=`,
     and `stat` the value as a path. Not UTF-8 safe by assumption: use `OsStr` bytes (`std::os::unix::ffi::OsStrExt`).
   - An empty value, an unreadable environ, or a missing or unstat-able file is skipped silently.
   - Trust note: the environ is the caller's own and the caller is untrusted, but this only *adds* a device to
     `running_from`, which can only make more devices Protected. It cannot make anything wipeable.
5. **Discard gate.** In `open_job`, after `admit(...)` and before `opener.open(...)`:
   `if job.spec.method == Method::Discard && !devices[i].discard_supported { return Err(Refusal::DiscardUnsupported) }`.
   The value comes from the helper's own fresh snapshot, never from the message. Only `Method::Discard` is gated,
   other methods that use a discard step are untouched. The check is in `open_job` only, as the design says: Plan
   is unchanged, so a Discard job on an unsupported device is accepted at Plan and refused at Start (as other
   Start-time refusals are).
6. **Wire and CLI.** `Refusal::DiscardUnsupported` (unit variant, wire `{"refusal":"discard_unsupported"}`, `v` stays 1,
   additive). Golden `refused_discard_unsupported.json`, wired in `crates/core/tests/protocol.rs` after
   `refused_open_failed`. In `crates/cli/src/wipe.rs` `final_of_refusal`: `RefusedByHelper`, `Exit::Refused`, text
   "the device does not support discard". Any other exhaustive `match` on `Refusal` that the compiler flags is
   updated the same way. The CLI's scripted-helper test gets one case beside the other refusals.

## Tests

- `crates/helper/tests/session.rs`, on `MemDevice` (each also asserts what was opened and written):
  - diskseq match goes ahead and wipes;
  - diskseq mismatch is `FingerprintDiffers { field: "diskseq" }`, with no write recorded;
  - device reports `None`: today's behaviour; fingerprint diskseq 0: today's behaviour;
  - Discard on a device with `discard_max_bytes == 0` in the snapshot: refused `DiscardUnsupported`, opener
    call count 0, nothing written; Discard on a supporting device proceeds; another method on the
    non-supporting device proceeds.
- `crates/core/src/platform/linux.rs` unit tests, using `running_from_at` with a temp proc root:
  `APPIMAGE` on a stick's partition gives that stick `RunningFrom` after classification; an environ without
  `APPIMAGE`, an unreadable environ and a missing file change nothing.
- `raw/linux.rs`: a unit test that a regular file reports `Ok(None)` for `diskseq`. No test touches `/dev/*`.
- Protocol golden round-trip through the existing table. CLI wipe test for the new text.

## Risks

- `Refusal` is matched exhaustively in the CLI and possibly the app adapter or test harnesses: the compiler finds them.
- The fake-proc test needs the stick's partition to be the `st_dev` of a real file. The existing `running_from_at`
  tests already do this with a temp dir and `mounts`; reuse that setup rather than inventing a new one.
- Verify must be run detached and read from its log (decision 0010), with the load average printed beside its wall time.

## Progress

- [x] raw: `BLKGETDISKSEQ`, `RawDevice::diskseq` default, `LinuxDevice` override, SAFETY comment widened
- [x] testkit: `Script.diskseq`, `MemDevice` and `FileDevice` values
- [x] session.rs: diskseq re-check on the opened device, stale comment rewritten
- [x] session tests for diskseq (match, mismatch with no write, None, 0)
- [x] core platform: `caller_appimage` and `running_from_at` wiring
- [x] fake-proc tests for APPIMAGE
- [x] protocol: `Refusal::DiscardUnsupported`, golden, `protocol.rs` wiring
- [x] session.rs: Discard gate before open; session tests
- [x] CLI text for the new refusal, and its test
- [x] `scripts/verify` green (detached, from its log); rebase onto origin/main; push to main (rebase and push belong to the land step)
