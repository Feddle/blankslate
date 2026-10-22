# N1: Unmount through UDisks2 (bs-shn)

Feature: `Platform::unmount`, `blankslate unmount <device>` and the app's *Unmount* button on the amber badge.
Spec: PRD §3.2, §5.2, §8, §9.1, requirements story 3. Design: `plans/m1-safe-cli-wipes/implementation-plan.md`, section
"N1". This file records only what that design leaves open. Dependency `zbus` (core only, blocking API) is approved.

## Decisions

1. **Trait.** `Platform::unmount(&self, device: &Device) -> Result<Vec<String>>` is a required method (no default), so a
   fake that forgets it fails to compile. It returns the mount points it released, taken from the device's partitions.
   Fakes in `crates/cli`, `app/src-tauri` and core tests gain a method.
2. **Errors.** `core::Error` gains `Unmount(String)` for UDisks failures other than authorisation. The existing
   `NotAuthorised` stays and its message becomes generic ("not authorised"), since it now also covers polkit.
   UDisks error names map as follows:
   - `org.freedesktop.UDisks2.Error.NotAuthorized`, `NotAuthorizedCanObtain` and `NotAuthorizedDismissed` map to
     `NotAuthorised`.
   - `org.freedesktop.UDisks2.Error.NotMounted` counts as success, because a race with a file manager is not a failure.
   - Anything else, including `DeviceBusy` and a missing session bus, maps to `Unmount(msg)`.
3. **Only mounted partitions, nothing else.** For each partition with a non-empty `mount_points`, call
   `Filesystem.Unmount(a{sv} {})` on `/org/freedesktop/UDisks2/block_devices/<name>`. No `force`, no
   `Eject`, no `PowerOff`, no lock, no other method. The `<name>` is the partition's kernel name (`sdb1`); the
   implementer confirms `Partition.name` holds that and escapes per the UDisks2 object-path rule (a pure function
   `block_object_path(&str)`, unit-tested).
4. **Testable seam without a daemon.** `LinuxPlatform::unmount` opens the session bus and calls
   `unmount_over(conn: &zbus::blocking::Connection, device)`. Tests connect a peer-to-peer zbus connection pair over a
   `UnixStream::pair()` (no `dbus-daemon`, no UDisks), with a server object at the right paths exposing only
   `Filesystem.Unmount`. This is the "private bus" of the bead, and it needs no external process. The fake records the
   calls and can be told to answer with each error name.
5. **No unmounting of protected devices.** `Platform::unmount` knows no verdicts, so the check lives in one core function,
   `core::unmount::unmount_device(platform, snapshot, by_id_or_device)`: classify, and refuse a `Protected` verdict with
   `UnmountError::Refused(reason)`. It never touches the system disk's `/home` or a swap device. The CLI and the Tauri
   command both call it, so the rule exists once (invariant 3). `Wipeable` with nothing mounted returns an empty list.
6. **CLI.** `blankslate unmount <device>` resolves with the existing `resolve` (by-id, tag suffix, serial, kernel name;
   ambiguity is exit 2), then calls `unmount_device`. Exit 0 when all are unmounted (prints each mount point released, or
   "nothing mounted"), 3 on a protected device, 4 on `NotAuthorised`, 5 on any other error, 2 for an unknown or
   ambiguous device. `CliError` gains `Refused` and `NotAuthorised` variants.
   PRD §8 gets the exit-code line for `unmount`.
7. **Tauri command.** `unmount(by_id: String) -> Result<Vec<String>, String>`, `async`, registered in
   `bindings_builder`, and `app/src/ipc/bindings.ts` regenerated. It resolves `by_id` in a fresh snapshot (a by-id the
   snapshot no longer has is an error, never a guess). Capabilities: the app defines no command manifest today
   (`build.rs` is plain `tauri_build::build()`), so app commands are open to the window by default. To satisfy "capabilities
   gain only the unmount command" the implementer checks whether adding `AppManifest::commands(&[...])` with
   `list_devices` and `unmount` is needed; if so, both commands are listed and `default.json` gains
   `allow-list-devices` and `allow-unmount`. If it is not needed, the capability file stays unchanged and the report
   says why.
8. **UI.**
   - `Backend` gains `unmount(byId: string): Promise<void>`; the Tauri backend wraps the command, and the mock backend
     removes the `mounted` block from the scenario's entry and pushes `devices_changed` (standing in for the udev event).
   - `DeviceCard` shows an *Unmount* button inside the expanded amber details when a `mounted` block is present and
     `by_id` is set. It is disabled while running, and a failure shows in the existing `Notice`. The card
     only renders blocks; the button is keyed on the block variant, not on a device field (invariant 3).
   - After the call, the list updates from `devices_changed` (real udev event); no manual refresh logic.
   - `display.ts` comment about "no verdict in M0" is updated; `blockFixText` for `mounted` stays.
9. **Tests.**
   - Core: object path per partition (two partitions, one unmounted ignored); only `Unmount` is called; empty
     options; each UDisks error name maps as in decision 2; `unmount_device` refuses each `Protected` reason class
     (system disk, swap, running-from); no real UDisks, no `/dev/*`.
   - CLI: exit codes 0, 3, 4, 5 and 2 through a fake `Platform`; text output golden via insta if the crate already uses it
     for such output.
   - App: bindings test stays green; Playwright scenario on the `blocked` mock (mounted card): open the amber details,
     click *Unmount*, the mounted block disappears; screenshots saved and viewed (light and dark).
   - `cfg_guard` and `feature_guard` stay green: the zbus code is under `core::platform`.

## Risks

- zbus pulls an async runtime transitively (`async-io`); the blocking API hides it, and `cargo deny`-style checks do not
  exist in `scripts/verify`. Check the lock diff is only zbus's tree.
- Session-bus peer-to-peer in tests needs the server to answer on another thread; use zbus's `blocking::connection::Builder`
  with `.p2p()` on both ends and `serve_at`.
- The `bindings.ts` regeneration touches a file J1/classify beads may also change; rebase and regenerate rather than
  merge by hand.
- Beside J1 (bs-9fa) and bs-dyz: stay out of `classify.rs`, `crates/core/src/jobs*`, and the CLI's `wipe`/`history` code.
  Only `main.rs` and `run.rs` in the CLI are shared; keep edits there small.

## Progress

- [x] `zbus` 5 dependency in `crates/core/Cargo.toml` (6.0 has no blocking API; p2p feature as dev-dependency); lock diff checked
- [x] `Error::Unmount`, generic `NotAuthorised` text, `block_object_path`
- [x] `Platform::unmount` on the trait, `LinuxPlatform` over the session bus, `unmount_over` seam, fakes updated
- [x] `core::unmount::unmount_device` with the Protected refusal
- [x] core tests on the p2p fake bus (paths, only `Unmount`, error mapping, refusal)
- [x] `blankslate unmount` and exit codes 0/2/3/4/5, tests, PRD §8 line
- [x] Tauri command `unmount`, bindings regenerated, capability decision recorded
- [x] `Backend.unmount`, mock and Tauri backends, *Unmount* button, `display.ts` comment
- [x] Playwright scenario and screenshots viewed
- [x] `scripts/verify` green (2m50s), rebased on origin/main (rebased over 4 new main commits, verify re-run)

## Review findings (bs-tchl) applied

Whole-disk filesystems (`Device.mount_points`), a refresh emitted by the command, already-unmounted note on partial failure, `reason_text` in the CLI refusal, doc comment order in `backend.ts`.
