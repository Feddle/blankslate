# Product Requirements Document (PRD): blankslate

**Version:** 0.2 (open questions settled 2026-10-15)
**Author:** Mayor, from the operator's brief of 2026-10-15
**Target Tech Stack:** Rust (stable, edition 2024) for the core, the CLI and the privileged helper; Tauri 2 with Svelte 5,
TypeScript, Vite and Tailwind CSS for the desktop UI; Bun for the frontend tooling; `cargo test`, `clippy`, `rustfmt`,
Playwright
**Platform:** Linux desktop (v1). Windows is a planned port (section 3.3).
**Status:** new project, standalone.

---

## 1. Executive Summary & Core Philosophy

**blankslate** erases removable storage — USB sticks and SD cards — completely, several at once, and makes it nearly
impossible to erase the wrong thing. You plug in a handful of sticks, see each one as a card with its make, size and
health, pick the ones you want gone, confirm, and watch them all wipe side by side. When it finishes, each card says what
was done, whether it verified, and offers a record you can keep.

It is a desktop app and a complete command-line tool built on one Rust core, so everything the window can do, a script
can do too.

### 1.1 Design Pillars

1. **Never the wrong disk.** Safety is the product, not a feature. The app refuses the system disk, anything mounted or in
   use, and anything that is not removable storage, and it proves to the user *which* device they are about to erase
   before a single byte is written. Every guard is enforced twice: in the app and again in the privileged helper that does
   the writing (section 5).
2. **Beautiful and calm.** Erasing is stressful. The UI is quiet, clear and good-looking: devices appear and leave with
   motion, progress is smooth, colour means something (destructive red only on destructive actions), and nothing on
   screen is ambiguous.
3. **Parallel by default.** Ten sticks take as long as the slowest one, not the sum. Each device wipes independently at
   its own full speed; one failing or unplugged device never disturbs the others.
4. **Honest.** blankslate says exactly what it did and what that guarantees. It verifies what it wrote, reports bad
   sectors and errors, and is plain about the limits of overwriting flash memory (section 6.3).

### 1.2 Who it is for

- People clearing out a drawer of old USB sticks and SD cards before giving them away, selling or recycling them.
- Small IT and makerspace work: re-imaging or retiring batches of media.
- Anyone who has ever been afraid of `dd of=/dev/sdX`.

---

## 2. Scope

### 2.1 In scope (v1)

- **Devices:** USB mass storage (sticks, USB card readers, USB SD adapters) and SD/microSD/MMC cards in built-in readers
  (`mmcblk*`). The whole device is erased, never a single partition.
- **Wipe methods** (section 6): quick erase, one-pass zero, one-pass random, multi-pass, and hardware discard where the
  device supports it; each with an optional read-back verify.
- **After the wipe:** leave the device blank, or create a fresh partition table and an exFAT or FAT32 filesystem so it is
  usable straight away.
- **Parallel wipes** of up to 16 devices at once, with per-device progress, speed and ETA.
- **Desktop app** (Tauri 2 + Svelte) and a **complete CLI** with machine-readable output.
- **History and certificates:** a local log of every wipe, and an exportable wipe record per device.

### 2.2 Out of scope (v1)

- Internal disks of any kind (SATA, NVMe, eMMC soldered to the board), external HDDs and SSDs presented as non-removable,
  network or virtual disks, RAID members. They are shown as *protected* with the reason and can never be selected.
- ATA/NVMe Secure Erase, sanitize and crypto-erase commands (not reachable through typical USB bridges; a later version
  may add them for drives that support them).
- Wiping individual files, free space or a single partition.
- A terminal UI (TUI). The CLI is plain commands and output.
- Windows and macOS builds (Windows is designed for, section 3.3; macOS is not planned).
- Accounts, cloud sync, telemetry. blankslate makes no network connections.

---

## 3. Technology Stack & Architecture

### 3.1 Components

```
 ┌──────────────────────────────┐   ┌──────────────────────────┐
 │ Desktop app (Tauri 2)        │   │ CLI: `blankslate`        │
 │ Svelte 5 + TS + Tailwind UI  │   │ clap, human + --json     │
 └──────────────┬───────────────┘   └────────────┬─────────────┘
                │ typed IPC                       │ library calls
        ┌───────▼─────────────────────────────────▼───────┐
        │ blankslate-core (Rust library, unprivileged)    │
        │ discovery & hotplug · safety gate · job planner │
        │ history & certificates · platform trait         │
        └───────────────────────┬─────────────────────────┘
                                │ JSON-lines protocol over stdio
        ┌───────────────────────▼─────────────────────────┐
        │ blankslate-helper (privileged, via polkit)      │
        │ re-runs the safety gate · opens devices         │
        │ wipe engine (one worker per device) · verify    │
        └─────────────────────────────────────────────────┘
```

- **`blankslate-core`** (library crate): device discovery and hotplug, the safety gate (section 5), job planning,
  history, certificates, and the platform abstraction. Runs as the user. Has no UI code.
- **`blankslate-helper`** (binary crate): the only component that ever opens a device for writing. Started on demand
  through **polkit** (`pkexec`, one authorisation per session, an installed polkit action
  `org.blankslate.wipe`), it speaks a small versioned JSON-lines protocol over stdin/stdout, **re-runs the full safety
  gate itself** against fresh system state, and refuses anything the gate refuses. It never trusts its caller.
- **`blankslate`** (CLI binary crate): every feature of the app as commands (section 8).
- **`app/`** (Tauri 2): the desktop shell and the Svelte 5 UI. The Rust side of the Tauri app is a thin adapter over
  `blankslate-core`; the UI reads state and sends commands, and never decides safety.

The app and the CLI run unprivileged. Neither runs as root, and the UI never asks for root to *look* at devices.

### 3.2 Key libraries (initial choices; a bead may propose a change with a reason)

| Need | Choice |
| :--- | :--- |
| CLI parsing | `clap` (derive) |
| Async runtime | `tokio` in the core and the Tauri side; the wipe engine uses plain OS threads, one per device |
| Device discovery, hotplug | `udev` crate (sysfs + netlink events) |
| Mounts, swaps, holders | `/proc/self/mountinfo`, `/proc/swaps`, `/sys/block/*/holders`, parsed in-crate |
| Unmount before wipe | UDisks2 over D-Bus (`zbus`), so the user's own session unmounts without root |
| Random data | ChaCha20 CSPRNG (`rand_chacha`), seeded per job from the OS |
| Partitioning and format | `gpt`/MBR writing in-crate; `mkfs.exfat` / `mkfs.fat` invoked by the helper |
| Serialisation | `serde`, `serde_json` |
| UI | Svelte 5, TypeScript, Tailwind CSS, Vite; Tauri 2 IPC with generated TypeScript types (`specta` / `tauri-specta`) |
| Tests | `cargo test`, `insta` snapshots, Playwright (UI against a mocked backend) |

### 3.3 The Windows port

Everything platform-specific sits behind one trait in `blankslate-core` (`Platform`: enumerate devices, watch hotplug,
read mounts and holders, unmount, identify the system disk, start the helper) and one in the helper (`RawDevice`: open
exclusively, write, read, flush, discard, size, sector size). v1 implements Linux only. A Windows implementation later
maps them to SetupAPI / `IOCTL_STORAGE_*`, volume locking and dismount, and an elevated helper through UAC. The UI and the
CLI must not contain `#[cfg(target_os)]` code, and no Linux path or concept leaks into the core's public types.

### 3.4 Performance Budget

| Metric | Budget |
| :--- | :--- |
| Wipe throughput | ≥ 95% of the device's sequential write speed (measured against `dd bs=4M oflag=direct` on the same device) |
| Parallel wipes | 16 at once with no device slower than it would be alone because of blankslate (bus limits excepted) |
| App start to device list | ≤ 1 s |
| Hotplug to card on screen | ≤ 500 ms |
| UI during 16 wipes | 60 fps animations, progress updated at ≥ 4 Hz per device, app CPU ≤ 5% of one core |
| Helper memory | ≤ 16 MiB per active device (bounded, aligned buffers) |
| Installed size | ≤ 20 MB |

---

## 4. Devices: Discovery and Identity

### 4.1 What is shown

Every block device the system has is listed in one of two groups:

- **Removable** — candidates. USB-transport disks and SD/MMC cards, each with its *safety status* (section 5): wipeable,
  or blocked with the reason and how to fix it (e.g. "Mounted at /media/ana/PHOTOS — Unmount").
- **Protected** — everything else (the system disk, internal disks, loop, RAM, optical, device-mapper, md), collapsed by
  default, each with the reason it can never be wiped. Showing them is deliberate: the user sees that blankslate knows
  which disk is their system.

### 4.2 Device identity

A device is identified by a **fingerprint**, never by its kernel name (`/dev/sdb` can change on replug):

- transport and bus path (e.g. `usb-0000:00:14.0-2.1`), vendor, model, serial (when the device reports one),
- capacity in bytes and logical/physical sector size,
- the `/dev/disk/by-id` link and the sysfs path,
- the kernel's disk sequence number (`diskseq`), where it reports one; it changes when a disk is instantiated again (for
  example a re-attached loop device or a replug), so it tells apart two serial-less devices of one model, size and bus path,
- a short **display tag** derived from the fingerprint (e.g. `SanDisk Ultra 32 GB · …4F2A`) that the UI and CLI show
  everywhere and that the user confirms against (section 5.3).

The fingerprint is captured when the user confirms and **checked again by the helper immediately before opening the
device**. Any difference — unplugged, replugged, a different card in the same reader, a different size — cancels that
device's job and requires a new confirmation.

### 4.3 Shown details

Per device: display tag, capacity, connection (USB 2/3.x speed, or SD reader), media type (USB stick, SD/SDHC/SDXC
card, card reader slot), partitions and filesystem labels (so the user recognises their own stick), write-protect switch
state, and the safety status. Card readers with no card show as an empty slot, not as a device.

---

## 5. Safety Gate and Guard Rails

The safety gate is a pure function in `blankslate-core`, `assess(system_snapshot, device) -> Verdict`, where the snapshot
is everything read from sysfs, udev, mountinfo, swaps, holders and the running process. It is the most-tested code in the
project. The helper runs the same function on a fresh snapshot before every open.

### 5.1 Hard refusals (no override, ever)

A device is **never** wiped if any of these hold:

1. **It is not removable storage**: its transport is not USB and it is not an SD/MMC card in a reader (`mmcblk` on an
   SD host, not soldered eMMC with boot partitions).
2. **It holds the running system**: it backs `/`, `/boot`, `/boot/efi`, `/usr`, `/var`, `/home`, or any mount the
   system marks as essential; resolved through partitions, device-mapper, LVM, LUKS and md stacks, so a stick that is
   (part of) the root filesystem is caught however it is layered.
3. **It holds active swap**, or any of its partitions is a member of an active LVM volume group, md array, or open LUKS
   mapping (it has holders).
4. **blankslate itself runs from it**: the executable, the helper or the AppImage lives on it.
5. **It is a virtual device**: loop, ram, zram, nbd, dm, md, optical — *except* loop devices in test builds compiled
   with the `test-devices` feature, which never ships (section 11).
6. **It is write-protected** (lock switch or read-only flag): shown, not selectable.
7. **Its fingerprint changed** between confirmation and open (section 4.2).

### 5.2 Blocks the user can resolve

- **Mounted**: any partition mounted. The UI offers *Unmount* (through UDisks2, as the user); the wipe cannot start while
  anything is mounted. The helper opens the device with `O_EXCL`, so the kernel itself refuses if something still has
  it mounted or claimed.
- **Open by another process** (e.g. a file manager reading it): shown with the process name when visible.
- **Too large for removable media**: above **512 GB** the device needs an extra, explicit confirmation ("This is larger
  than a typical stick — it may be an external drive"). Above **4 TB** it is refused in v1.
- **Looks like an OS installer or a bootable system** (an EFI system partition, an ISO 9660 hybrid image, a Linux root
  filesystem): allowed, with a warning naming what was found.

### 5.3 Confirmation

- Nothing is ever pre-selected, and there is no "select all removable" default. Batch selection is allowed, but each
  selected device is listed with its display tag on the confirmation screen.
- **Desktop:** the confirmation sheet lists every device to be erased with its tag, capacity, partitions and labels.
  The user types the **number of devices** (e.g. `3`) or, for one device, the last four characters of its tag, and then
  holds the *Erase* button for 1.5 s. Keyboard users have an equivalent.
- **CLI:** interactive runs print the same list and require typing the same confirmation. Non-interactive runs require
  `--yes` **and** a `--confirm <tag-suffix>` per device that matches; a mismatch aborts everything before any write.
- **Grace period:** after confirmation, every job waits **5 s** with a visible countdown and *Cancel* before its first
  write.
- **Dry run:** `--dry-run` in the CLI and a *Simulate* toggle in the app run discovery, the gate, the plan and the
  confirmation, and stop before opening any device.

### 5.4 During and after

- Cancelling one job never affects another. A cancelled or failed device is left partially erased and marked so.
- If a device disappears mid-wipe, its job fails as *removed*; the others continue.
- Every attempted wipe — completed, cancelled, failed or refused by the helper — is written to the history log (section 7).
- The helper never writes outside `[0, device size)` of the opened device, checked on every write.

---

## 6. Wiping

### 6.1 Methods

| Method | What it does | When |
| :--- | :--- | :--- |
| **Quick erase** | Clears partition tables and filesystem signatures at the start and end of the device (first and last 64 MiB). Not a secure erase. | Re-using a stick yourself |
| **Zero** (default) | One full pass of zeros. NIST SP 800-88 *Clear* for flash media. | Giving a stick away |
| **Random** | One full pass of CSPRNG data. | Hides that the device was wiped |
| **Multi-pass** | Three passes (random, random, zero). Offered with a note that it adds nothing on flash and wears the device. | Policies that require it |
| **Hardware discard** | `BLKSECDISCARD`, else `BLKDISCARD`, over the whole device, then one zero pass of the start/end regions. Only shown when the device advertises support. | SD cards that support secure erase |

Any method can be followed by **verify**: *full* (read back everything; for random data the helper regenerates the same
stream from the job's seed and compares) or *sampled* (1% of the device in random 1 MiB blocks plus the first and last
64 MiB). Full verify is the default for Zero and Random.

### 6.2 The wipe engine

- One OS thread per device in the helper, writing with `O_DIRECT` and aligned buffers (4 MiB by default, tuned per
  device), `fdatasync` at the end and a `BLKFLSBUF` before verify, so the verify reads the media and not the page cache.
- Write errors are retried 3 times, then the range is recorded as *unwritable* and the job continues; the result lists
  every bad range. A device that stops responding fails its job after a timeout.
- Progress events (bytes done, current speed, ETA, phase) go to the core at ≥ 4 Hz per device.
- Optional **post-wipe format**: a fresh GPT or MBR (MBR + FAT32 for ≤ 32 GB, GPT + exFAT above, by default) with a
  user-chosen label, written after verify.

### 6.3 Honesty about flash

The app explains, in plain words where the user picks a method and on the certificate: overwriting a USB stick or SD card
erases everything the device lets the computer address, but flash controllers keep spare and remapped blocks that no
overwrite can reach. For most uses a verified full overwrite is the accepted standard (NIST SP 800-88 *Clear*). For
media that held secrets that must never be recovered, the honest advice is physical destruction, and blankslate says so.

---

## 7. History and Certificates

- Every job is appended to `~/.local/share/blankslate/history.jsonl`: fingerprint, method, verify mode and result,
  start and end times, bytes written, bad ranges, outcome, app version, hostname.
- A **wipe record** per job can be exported as JSON and as a printable one-page HTML (and PDF through the system print
  dialog): device identity, method, NIST 800-88 category, verification, timestamps, a SHA-256 over the record.
- The history view lists past wipes, searchable by display tag or serial.

---

## 8. CLI

The CLI is complete: everything the app does is a command, and every command has `--json` with a versioned schema.

```
blankslate list [--all] [--json]                 # removable devices with safety status; --all adds protected
blankslate show <device> [--json]                # full details and the gate's verdict with reasons
blankslate wipe <device>... [--method zero|random|quick|multipass|discard]
                [--verify full|sampled|none] [--format none|fat32|exfat] [--label NAME]
                [--dry-run] [--yes --confirm <tag-suffix>...] [--ack-large <tag-suffix>...] [--json]
blankslate unmount <device>
blankslate history [--json] [--device <tag|serial>]
blankslate record <job-id> [--html FILE | --json FILE]
```

- `<device>` is a by-id path, a display-tag suffix or a serial. Kernel names (`/dev/sdb`) are accepted only to *look up*
  a device, and the confirmation still uses the tag. A name that matches nothing, or several devices, is a usage error
  (exit 2); the several-devices message lists every match by display tag.
- `list` shows removable devices (wipeable or blocked) and, greyed with their reason, removable-transport devices that
  are only write-protected or have no medium; `--all` adds every protected device. `--json` prints schema 2:
  `{ "schema": 2, "removable": [...], "protected": [...], "empty_slots": [...] }`. Each entry is the device's fields plus
  the gate's verdict: `verdict` (`wipeable`, `blocked` or `protected`), with `blocks` and `warnings` for the first two
  and `reason` for `protected`. Greyed devices stay in `protected` in the JSON.
- `show <device>` prints the same block as `list`, then the kernel name, by-id path, serial, bus path and sector sizes, then a line per block or reason; each warning is in the block.
  `show --json` prints `{ "schema": 2, "device": <entry> }`.
- `unmount <device>` unmounts every mounted partition of one device through UDisks2, as the user, and prints each mount
  point released ("nothing is mounted" when none). Exit 0 when everything is unmounted, 2 for an unknown or ambiguous
  device, 3 for a protected device (nothing is unmounted), 4 when polkit or UDisks2 refuses, 5 for any other failure.
- `--ack-large <tag-suffix>` acknowledges, per device, that it is over 512 GB; it is separate from `--confirm`.
- Several devices in one `wipe` run in parallel; human output is one live line per device, `--json` is a stream of
  progress events: `{"schema":1,"event":...}` per line (`plan`, `refused`, `countdown`, `start`, `progress`, `finished`,
  `summary`). Prompts and the countdown go to stderr under `--json`, so stdout is only events.
- `wipe` records every job in the history log as it ends (a dry run is not recorded). A job's outcome is `completed`,
  `completed_bad_ranges`, `verify_failed`, `failed`, `cancelled`, `removed`, `unresponsive`, `refused_by_helper` or
  `refused_before_helper`. The run exits 3 only when every job was refused by the gate, 5 if the helper could not read
  the system, 4 if it could not be authorised, else 1 for any job that did not complete cleanly.
- A `--confirm` or `--ack-large` value is the tag suffix, at least four characters; it never matches a serial or a
  kernel name. `--format` and `--label` are accepted and refused (exit 2) until the post-wipe format exists.
- `history --json` prints `{ "schema": 1, "jobs": [...] }`, one record per job.
- Exit codes, printed by `--help` for every command: 0 ok (all succeeded), 1 failed or cancelled, 2 usage error,
  3 refused by the safety gate, 4 not authorised, 5 discovery or system error (the snapshot or hotplug monitor could not
  be had).

---

## 9. Desktop UI & Visual Design

### 9.1 Screens

- **Devices** (home): a grid of device cards that slide in on plug and fade out on unplug; the *Protected* group
  collapsed beneath. A card shows the display tag, an illustration by media type (stick, SD, microSD, reader), capacity,
  connection speed, labels of its partitions, and the safety badge. Clicking a blocked badge shows the reason and the
  fix (e.g. *Unmount*).
- **Erase sheet**: opened with one or more cards selected; method (with a one-line explanation each), verify, after-wipe
  format and label, and the confirmation (section 5.3).
- **Progress**: the selected cards stay in place and become live: a progress ring, phase (*Erasing*, *Verifying*,
  *Formatting*), speed with a small throughput sparkline, ETA, and *Cancel*. An overall bar shows the batch.
- **Done**: each card shows its outcome (verified, completed with bad sectors, failed, cancelled) with *Save record*
  and *Wipe again*; a gentle completion animation and an optional desktop notification.
- **History**: past wipes, with their records.
- **Settings**: theme (light, dark, system), default method and verify, large-device threshold acknowledgement, sound
  on completion, reduce motion.

### 9.2 Visual language

- Calm and spacious: one accent colour; **destructive red is reserved for erase actions and errors**; safety badges use
  green (wipeable), amber (resolvable block) and grey (protected) with icons, never colour alone.
- Motion: cards enter and leave with spring transitions; progress is interpolated so it never jumps; everything respects
  *reduce motion*.
- Typography and icons: one variable sans-serif font bundled with the app; an icon set drawn or chosen for the project
  (a licence that allows bundling).
- Light and dark themes from one token set (CSS custom properties), contrast ≥ WCAG AA.
- Fully keyboard-operable; screen-reader labels on every control; progress announced politely.

---

## 10. Packaging & Distribution

- `.deb` (Ubuntu 24.04+, Debian 12+) installing the app, the CLI, the helper at a fixed path and the polkit action.
- AppImage for other distributions (the helper is extracted to a stable path and authorised through `pkexec`).
- No auto-update in v1. No network access at all.

---

## 11. Testing Strategy

- **Safety gate:** table tests over captured *system snapshots* (sysfs trees, mountinfo, swaps, holders) stored as
  fixtures: a laptop with LUKS+LVM root, root on a USB stick (a live session), a card reader with and without a card,
  eMMC with boot partitions, a mounted stick, a stick in an md array, a 6 TB USB HDD, and every hard refusal of section
  5.1. Each refusal has at least one fixture that triggers it and one near miss that does not. Property tests: the gate
  never returns *wipeable* for a device whose mount or holder chain reaches `/`.
- **Wipe engine:** runs against a `RawDevice` trait; tests use files and an in-memory fake that can fail at an offset,
  return short writes, stall, or disappear, and check bad-range reporting, cancellation, parallel independence and that
  no write ever falls outside the device.
- **Helper protocol:** golden tests of every message; a fuzz target for the parser; the helper refuses a stale
  fingerprint.
- **Real block devices:** loop devices, only in builds with the `test-devices` feature, through an opt-in test suite
  (`BLANKSLATE_LOOP_TESTS=1`). The suite gets its devices from `sudo -n /usr/local/sbin/blankslate-loop`, a root-owned
  wrapper (reference copy in `scripts/host/`): `attach SIZE_MB` (1-1024) makes a fresh backing file in the root-only
  `/var/lib/blankslate-loop`, attaches it and hands that one `/dev/loopN` to the user; `detach /dev/loopN` detaches only
  devices it made and deletes their file; `list` shows them. The wrapper takes no path from the caller. The helper and the
  tests run as the normal user against the device they were given, never as root. Release builds are checked to contain
  no `test-devices` code.
- **UI:** Playwright runs the Svelte UI in Chromium against a mocked Tauri backend (`@tauri-apps/api/mocks`) driven by
  scripted scenarios (hotplug, a blocked device, 8 parallel wipes, a removal mid-wipe, a failure); screenshots of every
  screen in both themes are reviewed by the bead that changes them.
- **Done means** `verify` is green: `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo test`, the
  frontend check and lint, the frontend build, and Playwright.

---

## 12. Milestones

| Milestone | Scope | Exit criteria |
| :--- | :--- | :--- |
| **M0: Scaffold** | Rust toolchain on this machine, the cargo workspace (core, helper, CLI), the Tauri 2 + Svelte app shell, `verify`, CLAUDE.md, the platform traits | `verify` is green. `blankslate list` prints this machine's devices, read-only, with the system disk protected. The app window opens and shows the same list. |
| **M1: Safe CLI wipes** | Safety gate with its fixtures, the polkit helper and protocol, the wipe engine, all methods and verify, parallel jobs, history | Several loop devices (test build) wipe in parallel from the CLI with full verify; every hard refusal is proven by a fixture; the helper refuses a stale fingerprint. (Real sticks moved to M2's exit, operator 2026-10-22.) **Done 2026-10-23:** exit review in bead bs-dbh's notes (stories 1-4, 6-8 pass; 5 passes after bs-hxww, 8432e5c, which adds `diskseq` so a same-size serial-less replacement is refused; 9's detach mid-wipe on a real stick is M2, bs-ranv). |
| **M2: The desktop app** | Device cards with hotplug, the erase sheet and confirmation, live parallel progress, done states, history, settings, themes | The whole flow of section 9 works on real devices; real sticks also wipe in parallel from the CLI with full verify through `pkexec` and the installed helper (moved from M1, operator 2026-10-22); Playwright covers every screen; the operator signs off the look. |
| **M3: Polish & ship** | Post-wipe format, wipe records (HTML/PDF), notifications, accessibility pass, `.deb` and AppImage | Installs from the `.deb` on a clean Ubuntu, wipes and formats a stick, exports a record. |
| **Later** | The Windows port (section 3.3), Secure Erase for drives that support it | — |

---

## 13. Open Questions

The proposed answer is in bold. Each is confirmed before the bead that depends on it is written.

1. ~~Licence.~~ **Settled 2026-10-15: GPL-3.0-or-later.**
2. ~~Large-device thresholds.~~ **Settled 2026-10-15: extra confirmation above 512 GB, refused above 4 TB** (section 5.2).
3. ~~Default method.~~ **Settled 2026-10-15: Zero with full verify** (section 6.1).
4. ~~Loop-device tests.~~ **Settled 2026-10-15: the operator adds a narrow NOPASSWD sudoers rule**, so the real-device
   suite runs in `verify` (section 11). **Amended 2026-10-22:** the rule covers only the root-owned wrapper
   `/usr/local/sbin/blankslate-loop`, not `losetup` and the test helper: the helper is built in a user-writable target
   directory, so a NOPASSWD rule on it would give root to anything running as the user. Installed and checked
   2026-10-22 (attach, write and read back as the user, detach, and refusals of other devices and sizes).
5. ~~Repository.~~ **Settled 2026-10-15: a private GitHub repository, `Feddle/blankslate`.**
6. ~~Font and icons.~~ **Settled 2026-10-15: Inter (OFL) and Lucide (ISC)**, bundled (section 9.2).
