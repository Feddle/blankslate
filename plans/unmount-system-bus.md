# Plan: unmount over the system bus (bs-yo63; PRD §3.2, §5.2, §8)

Feature: `crates/core/src/platform/udisks.rs` connects to the session bus, but `org.freedesktop.UDisks2` lives on the
system bus, so every real `blankslate unmount` / app Unmount fails. The N1 tests pass because they use a p2p zbus pair.
Design: `plans/m1-safe-cli-wipes/implementation-plan.md` N1 (unchanged). Scope: `udisks.rs` and its tests only
(J1 and bs-z5ey run beside this); `linux.rs:189` is the one caller and changes only the function name.

## Decisions

- Add `enum Bus { Session, System }` (private) and `const UNMOUNT_BUS: Bus = Bus::System`, and `fn connect(bus: Bus)
  -> Result<Connection>` that matches exhaustively on `Bus` (`Connection::session()` / `Connection::system()`), mapping
  errors to `Error::Unmount("<bus> bus: ...")`. Production code connects only through `connect(UNMOUNT_BUS)`.
- Rename `unmount_on_session_bus` to `unmount_on_system_bus`; update the caller in `linux.rs`. Keep the early return
  when nothing is mounted (no connection attempt).
- Regression test: `assert_eq!(UNMOUNT_BUS, Bus::System)` plus a test that `Bus::System`'s error label is "system"
  (derive `Debug, PartialEq, Eq, Clone, Copy`). Flipping the constant, the one place the bus is chosen, fails the test.
  The p2p fake keeps covering the call logic.
- Module doc: "the user's own session asks the system service" is already right in spirit; reword to name the system bus.
- Live check (bead notes, not cargo test): `sudo -n /usr/local/sbin/blankslate-loop attach 64`, `mkfs.vfat`, mount as the
  user with `udisksctl mount -b /dev/loopN` (if polkit refuses a non-removable loop, record the exact message), then
  `blankslate unmount <tag suffix or /dev/loopN>` from a `--features test-devices` build, `blankslate list` shows it
  Wipeable, detach the loop. Needs no new dependency and no edit to `scripts/host/`.

## Risks

- Polkit may refuse a loop device for the user (non-removable system device): record, do not work around.
- `Connection::system()` needs `/run/dbus/system_bus_socket`; absence is an `Error::Unmount`, same as before.

## Progress

- [ ] `Bus`, `UNMOUNT_BUS`, `connect`; rename to `unmount_on_system_bus`; update `linux.rs` caller; doc wording
- [ ] Regression tests (`UNMOUNT_BUS` is System, bus labels); nothing-mounted test uses the new name
- [ ] Live loop check recorded in bead notes (bs-yo63)
- [ ] `scripts/verify` green; commit citing bs-yo63 and PRD §3.2, §5.2, §8; rebase, push to main
