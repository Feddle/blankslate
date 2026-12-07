# blankslate

**Erase a drawer full of USB sticks and SD cards at once, without ever erasing the wrong disk.**

blankslate is a Linux desktop app and command-line tool for wiping removable storage. Plug in a handful of sticks, see
each one as a card with its make, size and state, pick the ones to erase, confirm, and watch them wipe side by side.
Safety is the product: the system disk, anything mounted or in use, and anything that is not removable storage cannot be
selected at all.

Rust core, CLI and privileged helper; Tauri 2 + Svelte 5 desktop app. GPL-3.0-or-later.

> **Status: work in progress.** The CLI wipes safely and in parallel (tested on loop devices), and the desktop app has
> the full flow from device list to history. The test on real sticks and the packaging (`.deb`, AppImage) are still
> ahead. There is no release yet.

<p align="center">
  <img src="docs/images/devices-light.png" alt="The Devices screen: removable devices ready to erase, a write-protected SD card, and the system disk in the Protected group" width="49%">
  <img src="docs/images/erase-sheet-light.png" alt="The erase sheet for three devices: each device listed, the method choice, and a hold-to-erase button" width="49%">
</p>
<p align="center">
  <img src="docs/images/progress-light.png" alt="Four sticks wiping in parallel, each with its own progress ring, speed and ETA" width="49%">
  <img src="docs/images/done-light.png" alt="Done states: completed, bad ranges, verify failed, removed mid-wipe, refused by the helper, cancelled" width="49%">
</p>
<p align="center"><sub>Screens from the Playwright test scenarios (mock devices).</sub></p>

## Why it is hard to erase the wrong thing

- **One gate, enforced twice.** A pure function in the core decides whether a device may be wiped, from a snapshot of
  sysfs, udev, mounts, swap and device holders. The app and the CLI only show its verdict, and the helper that does
  the writing runs the same gate again on a fresh snapshot just before it opens each device.
- **Hard refusals, no override:** the disk the system runs from (through partitions, LVM, LUKS and md stacks), active
  swap or open LUKS/LVM/md members, the device blankslate itself runs from, virtual devices, write-protected media, and
  a device whose identity changed between confirming and opening.
- **Nothing is pre-selected.** The confirmation lists every device by name and serial suffix, and you hold the *Erase*
  button for 1.5 s. The CLI needs a `--confirm <tag suffix>` per device. Every job then waits 5 s with a countdown and
  *Cancel*, and `--dry-run` (or *Simulate* in the app) stops before anything is opened.
- **One small writer.** Only `blankslate-helper`, started through polkit, ever opens a block device for writing. It
  opens with `O_EXCL`, takes no paths from the caller and never writes outside the device.
- **Honest about flash.** Overwriting reaches everything the stick lets the computer address, not the controller's spare
  blocks. blankslate says so where you pick a method.

## Features

- Parallel wipes: each device wipes on its own thread at its own speed; one failing or unplugged stick never stops the
  others.
- Methods: quick (partition tables and signatures only), zero (default, NIST SP 800-88 *Clear* for flash), random,
  multi-pass, and hardware discard where the device supports it, each with a full or sampled read-back verify.
- Live device list: sticks and cards appear and leave as you plug them in; mounted devices can be unmounted from the
  app (through UDisks2, as you).
- History of every wipe, completed, cancelled, failed or refused.
- A complete CLI with JSON output, so everything the window does, a script can do too.
- No network access, anywhere.

## CLI

```
blankslate list [--all] [--json] [--watch]   # removable devices and their safety status
blankslate show <device>                     # one device's verdict with every reason
blankslate unmount <device>                  # unmount its partitions through UDisks2, without root
blankslate wipe <device>... [--method zero|random|quick|multipass|discard] [--verify full|sampled|none] [--dry-run]
blankslate history [--json]
```

A device is named by a by-id path, a serial, or the last characters of its display tag.

## Setup (Ubuntu)

System packages:

```
sudo apt install build-essential pkg-config libssl-dev libudev-dev libwebkit2gtk-4.1-dev libgtk-3-dev \
  librsvg2-dev libayatana-appindicator3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev xvfb
```

Toolchains (no root):

```
curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal -c rustfmt -c clippy --no-modify-path
export PATH="$HOME/.cargo/bin:$PATH"
cd app && bun install && bunx playwright install chromium
```

Bun and Node are required. Allow about 20 GB of free disk for builds.

Loop-device tests need a small root-owned wrapper and a sudoers rule for it, installed once by hand (see
`scripts/host/README.md`; the files there name this machine's user, so adjust `OWNER` and the sudoers line for yours):

```
sudo install -o root -g root -m 0755 scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop
sudo install -o root -g root -m 0440 scripts/host/sudoers-blankslate-loop /etc/sudoers.d/blankslate-loop
```

`scripts/verify` stops at the start, with this hint, if the wrapper is missing or differs from `scripts/host/`.

## Run (Linux)

The device list, from the repository root (read-only and unprivileged; it never opens `/dev/*`):

```
cargo run -p blankslate -- list --all
```

The app window (needs a desktop session; cargo embeds `app/dist`, so build the frontend first):

```
cd app && bun run build && cd ..
export CARGO_TARGET_DIR="$(scripts/target-dir resolve)"
cargo build -p blankslate-app --features custom-protocol
"$CARGO_TARGET_DIR"/debug/blankslate-app
```

Without `custom-protocol` the window loads `http://localhost:1420` instead, so it stays blank unless
`cd app && bun run dev` is running. Without a desktop, `xvfb-run` gives it a virtual display (Mesa's EGL/ZINK warnings
there are harmless).

## Check

`scripts/verify` runs formatting, lints, type checks, builds, the Playwright suite and the Rust tests, and stops at the
first failure. After the unit tests it runs the loop-device suite: real loop devices wiped in parallel through the
helper, a stale device and a detach mid-wipe refused or survived, with MB/s per job beside a `dd` figure (about three
minutes). Release builds are checked to hold no test-only code.

Each checkout builds into its own cargo target dir, `~/.cache/blankslate-targets/<checkout>-<hash>` (verify prints it;
about 9 GB after a full run), so parallel worktrees never share test binaries. Verify prunes dirs whose checkout is
gone; `scripts/prune-targets --dry-run` lists them.

## Layout

| Path | What |
| :--- | :--- |
| `crates/core` | Device model, discovery, the safety gate, history. OS code only in `src/platform/`. |
| `crates/helper` | The privileged helper: the only process that writes to block devices. |
| `crates/cli` | The `blankslate` command line. |
| `app/` | Tauri 2 shell (`src-tauri/`) and the Svelte 5 + TypeScript + Tailwind frontend, with Playwright tests. |
| `fixtures/snapshots/` | System snapshots (LUKS, LVM, md, btrfs, live USBs, card readers...) that every safety rule is tested on. |
| `docs/invariants.md` | The rules the code keeps, and why. |
| `blankslate_prd.md`, `plans/` | The product spec and the milestone plans. |

## How it was built

blankslate is written by AI coding agents (Claude) working from the spec in `blankslate_prd.md` and the milestone plans
in `plans/`, one reviewed task at a time; `AGENTS.md` holds their working rules. The design, the decisions and the
sign-off are mine.

## License

GPL-3.0-or-later. See `LICENSE`.
