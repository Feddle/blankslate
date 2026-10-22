# bs-6ef: helper gate, the caller's executable in `running_from` under pkexec

Feature: M1 P1 plan review point 3 (PRD §5.1 running-from rule). Design: `plans/m1-safe-cli-wipes/implementation-plan.md`
sections G1 (`running_from`) and P1 (helper gate). This file records only what those leave open.

## Problem

Under pkexec `$APPIMAGE` is scrubbed and the CLI binary is not the helper's `/proc/self/exe`, so a CLI run from the
stick being wiped is refused only by the CLI's own classify. The helper's fresh snapshot must carry it too.

## Decisions

- **Caller = parent pid.** pkexec `execv`s the helper without forking, so the helper's parent is the process that
  spawned pkexec, i.e. the CLI. `std::os::unix::process::parent_id()` gives it (no unsafe, no new dependency).
- **Where:** `LinuxPlatform::running_from` in `crates/core/src/platform/linux.rs` (OS code stays in `core::platform`).
  Add `/proc/<ppid>/exe` the same way as the helper path: `fs::metadata` (follows the link, `st_dev` of the file) and
  `read_link` for the nested-subvolume fallback in `locate`, then sort and dedup as today.
- **Unreadable is skipped, not fatal**, like the helper path and `$APPIMAGE`: the caller may have exited, or be a
  process whose `exe` the user cannot read (as root under pkexec it is always readable). `/proc/self/exe` stays the
  only fatal one. Recorded in the doc comment.
- **Testable seam:** a private `caller_exe(proc: &Path, ppid: u32) -> Option<(u64, PathBuf)>` taking the proc root, so
  a unit test points it at a temp dir with a symlinked `<ppid>/exe`. `running_from` calls it with `/proc`.
- **No snapshot change:** `running_from` already exists in SNAPSHOT_VERSION 2, so no version bump and no scrub change.
- **Fixture** `running-from-caller-on-stick` (built through `tests/common` builders): helper on the root filesystem,
  only the caller's filesystem (CLI at `/media/ana/APP/blankslate`) is on the stick; `running_from` holds the stick's
  partition. Core `fixtures.rs` test: Protected RunningFrom, near miss (caller on root) is Blocked Mounted. The CLI
  insta snapshot is added if `tests/fixtures` enumerates every fixture there (L2 owns the CLI crate: only the
  auto-generated snapshot file, nothing else).
- **Session test** in `crates/helper/tests/session.rs`: with the caller-on-stick fixture, the plan is refused
  `NotWipeable { Protected RunningFrom }` and nothing is opened, at Plan and at Start.

## Risks

- ppid 1 (caller died, reparented to init): `/sbin/init` is on the root filesystem; harmless extra entry.
- Caller exe deleted (`(deleted)` link): metadata fails, skipped; the helper's own gate re-checks at Start.
- Stay out of `crates/cli` and `app/` except the generated insta snapshot (L2 bs-1c6 runs beside this).

## Progress

- [ ] `caller_exe` plus its use in `LinuxPlatform::running_from`, with unit tests (temp proc dir; real parent readable)
- [ ] Fixture `running-from-caller-on-stick` and the core fixtures test with its near miss
- [ ] Helper session test (Plan and Start)
- [ ] `scripts/verify` green, rebase, push
