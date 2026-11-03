# Host setup for the loop-device tests

Reference copies of what the operator installs on the test machine (PRD §11, §13.4). Agents never install these; editing
them here changes nothing until the operator reinstalls.

```
sudo install -o root -g root -m 0755 scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop
sudo install -o root -g root -m 0440 scripts/host/sudoers-blankslate-loop /etc/sudoers.d/blankslate-loop
sudo visudo -c
```

The installed copy is the one that runs; `cmp scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop` shows whether
they match. The user name in both files is this machine's (`noble-four`).

## Real-device run

The real helper and its polkit action are installed by hand with sudo (no sudoers rule). Reference copy:
`scripts/host/install-helper`. Agents never run `install` or `uninstall`.

Build from a clean checkout, in this order (the app embeds `app/dist`):

```
(cd app && bun install --frozen-lockfile && bun run build)
cargo build --release -p blankslate -p blankslate-helper
cargo build --release -p blankslate-app --features custom-protocol
```

The binaries are in the checkout's own target dir:

```
T=$(scripts/target-dir resolve)
ls "$T/release/blankslate" "$T/release/blankslate-helper" "$T/release/blankslate-app"
```

Check the helper (no root; refuses a `test-devices` build), then install it:

```
scripts/host/install-helper check "$T/release/blankslate-helper"
sudo scripts/host/install-helper install "$T/release/blankslate-helper"
```

`install` refuses a `test-devices` binary and refuses without root, both before copying anything. It puts the helper at
`/usr/libexec/blankslate/blankslate-helper` (0755 root:root) and `packaging/polkit/org.blankslate.wipe.policy` at
`/usr/share/polkit-1/actions/` (0644), then prints both paths and the helper's sha256; compare it with
`sha256sum "$T/release/blankslate-helper"`. `sudo scripts/host/install-helper uninstall` removes both.

### Timing log (PRD §3.4 figures)

The two §3.4 figures that were to come from a screen recording come from a text log instead. They are recorded, not
asserted. `BLANKSLATE_TIMING=1` makes the app write one line per event on stderr; unset, it writes and measures
nothing. Run the release binary **directly** (not through pkexec or an AppImage launcher: `process_start` is the exec
time of the process that reads the variable), with `udevadm` beside it, both to files:

```
T=$(scripts/target-dir resolve)
udevadm monitor --kernel --udev --subsystem-match=block >udev.log 2>&1 &
BLANKSLATE_TIMING=1 "$T/release/blankslate-app" 2>timing.log
```

Look for the `process_start` line in `timing.log` first: if it is missing, timing is off in that process. Lines are
`blankslate-timing <secs> <event> [key=value]`, with `<secs>` in seconds since boot, 10 ms resolution:

| event | meaning |
| --- | --- |
| `process_start` | the process's exec time (`/proc/self/stat`) |
| `list_drawn count=N` | the first device list's first painted frame (N cards, 0 for the empty state) |
| `uevent name=sdb action=add` | a block uevent the app's monitor received, every block device (loop, dm, partitions too) |
| `card_drawn name=sdb` / `card_removed name=sdb` | the first painted frame after the card entered or left the grid |

**App start to device list** is `list_drawn` minus `process_start` (budget 1 s).

**Hotplug to card** is the `card_drawn` line for the disk minus `KERNEL[t0]` in `udev.log`, where `t0` is the disk's
first `add` (for a card swapped into a reader that stays, its first `change`). Filter by the disk's name (`sdb`, not
`sdb1`): the `uevent` lines cover every block device. The app listens to the udev group, so the time splits at the lines
you can read: `KERNEL[t0]`, then `UDEV[t1]` (udevd's rules ran), then the app's `uevent` line (up to 50 ms after
`UDEV`, its poll), then 150 ms of quiet (the debouncer) and a fresh snapshot, then `card_drawn`. A miss of the 500 ms
budget is read off those steps.

Keep the app window visible, in front, on the workspace you are watching and on the **Devices** screen for the whole
measurement. The stamp waits for two painted frames, and the webview does not run frame callbacks while the window is
hidden, minimised or on another workspace: a hotplug then gets its `card_drawn` line only when the window is next
shown, which reads as a bogus latency. A change that happens while History or Settings is open is not logged at all.

Two things to know when reading it:

- `card_drawn` is the first painted frame, where the card is still at opacity 0. Its 260 ms intro (180 ms for the
  outro of `card_removed`) runs after it, so the figure is a lower bound by up to that much. With reduce motion in
  Settings there is no intro. Record the figure with and without reduce motion.
- `udevadm` stamps with the monotonic clock and the log with the boot-time clock. They agree unless the machine has
  suspended since boot; if it has, reboot before a measurement. Print `uptime` (load average) beside the figures.

