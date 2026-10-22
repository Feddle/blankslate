# bs-6ef: helper gate, the caller's executable in `running_from` under pkexec

Feature: M1 P1 plan review point 3 (PRD §5.1 running-from rule). Design: `plans/m1-safe-cli-wipes/implementation-plan.md`
sections G1 (`running_from`) and P1 (helper gate). Revised after the plan review (bs-t30q); points are answered in
the bead comment.

## Approach

- `LinuxPlatform::with_caller()` (next to `with_helper_path`) turns on one more `running_from` entry: the file
  `/proc/<ppid>/exe`, located like the helper path. `platform::current_with_helper`, used only by the helper's
  `main.rs`, enables it. The CLI's own snapshot, `capture-snapshot` and the app never carry it: there the parent is a
  shell or launcher, and list/show verdicts and captured fixtures are unchanged.
- **The premise:** pkexec ends in `execv` of the program (no fork), so the helper's parent is the process that spawned
  pkexec. `spawn_helper` runs `pkexec <fixed path>` directly with no shell
  (`launch_plan_is_pkexec_without_test_devices` pins program and args; `feature_guard.rs` confines the direct spawn
  to `test-devices`). Under `test-devices` the helper is a direct child of the test or CLI process; its parent's
  filesystem (the shared cargo target dir under ~/.cache, on the root filesystem) is the same one the helper's own
  binary is on, so it adds no entry that is not already there. The loop tests are checked by the full verify run.
- **Seam:** `running_from_at(proc, ppid, mounts, blocks)` is the whole composition (`caller_exe` plus `locate`);
  `running_from` calls it with `/proc` and `parent_id()`. The FakePlatform session tests stub `snapshot()`, so they say
  nothing about this wiring; only the unit test on `running_from_at` does.
- Pid 0 and 1 are skipped (a reparented caller no longer names the original). An unreadable exe is skipped, like the
  helper path; `/proc/self/exe` stays the only fatal one.
- No snapshot change, no fixture, nothing in `crates/cli` or `app/`: a snapshot stores only `running_from: ["8:17"]`,
  and `running-from-stick` plus its session test already pin the verdict for that value.

## Failure modes of the caller's filesystem

A caller whose filesystem has no block source goes through `chain_of_major_minor`:
- tmpfs, overlay (a CLI copied to /tmp): the mount is in mountinfo, so `chain_of_mount(.., failsafe)` merges the
  loop media's chains (live USB) or nothing. No new refuse-everything; tested in `fixtures.rs`
  (`a_caller_on_tmpfs_adds_no_refusal`).
- FUSE with a `/dev/fuse` source: unresolved, so refuses everything. Stated by a test and filed as bs-4x7e.
- btrfs nested subvolume (bs-1v7): unresolved if the mount has no btrfs entry, which refuses every device. This change
  can newly cause that only when the caller is on such a subvolume and the helper is not; it does not change the
  bs-1v7 cases themselves, which it leaves to that bead.

## Risks / follow-ups

- AppImage: the app's `/proc/<ppid>/exe` is inside the FUSE mount (`/tmp/.mount_*`), not the image on the stick, so a
  stick holding the AppImage is still missed. The reliable value is `APPIMAGE` from `/proc/<ppid>/environ`. M2 work:
  bs-jbsa.

## Progress

- [x] `with_caller`, `caller_exe`, `running_from_at` and the helper's `current_with_helper`, with the seam unit test
- [x] tmpfs caller adds no refusal (core fixtures test)
- [ ] `scripts/verify` green; commit; the land step rebases and pushes
