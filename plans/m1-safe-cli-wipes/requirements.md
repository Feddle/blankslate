---
plan_slug: m1-safe-cli-wipes
phase: requirements
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
status: approved
created_at: '2026-10-22T18:40:00Z'
updated_at: '2026-10-22T19:25:00Z'
---

# Requirements: M1 Safe CLI wipes

## Problem Statement

M0 (closed, main `bb7a8e7`) lists devices read-only, and its classification is a first cut. It sorts devices into
`Candidate` and `Protected` using direct mounts, transport, media and the read-only flag. It does not walk
device-mapper, LVM, LUKS or md stacks, so a USB stick that carries a LUKS/LVM root is still a `Candidate`
(`luks-root-on-usb` fixture). It has no verdict for a block the user can resolve, such as a mounted stick. The helper is
a stub that prints its version. Nothing can wipe yet.

M1 makes blankslate wipe, from the CLI, safely. This needs four things: the full safety gate of PRD §5, the privileged
helper and its protocol (§3.1), the wipe engine with every method and verify (§6), and parallel jobs with history (§7).
The exit criteria are in PRD §12. Several loop devices (test build) wipe in parallel from the CLI with full verify.
Every hard refusal is proven by a fixture. The helper refuses a stale fingerprint. Real sticks moved to M2's exit
(operator, 2026-10-22), together with the `pkexec` run of the installed helper.

Six beads from M0 are folded in: bs-702, bs-5nl, bs-ae7, bs-eeb, bs-6nq and bs-ynz.

## Solution

1. **Gate.** The core's gate becomes the full PRD §5 gate. It is still a pure function over a snapshot:
   - It enforces every hard refusal of §5.1, with the holder-stack walk.
   - It adds a verdict for resolvable blocks (§5.2): mounted, open by a process, large-device acknowledgement.
   - It adds warnings for bootable or installer media.
   - The snapshot gains the fields these rules need.
2. **Helper.** `blankslate-helper` becomes the only writer:
   - It is started through `pkexec` in release builds, and spawned directly as the user in `test-devices` builds.
   - It speaks a versioned JSON-lines protocol.
   - It re-runs the same gate on its own fresh snapshot.
   - It re-checks the full fingerprint and refuses on any difference.
   - It opens the device it found itself, never a path the caller gave.
3. **Engine.** The wipe engine in the helper runs one thread per device over a `RawDevice` trait:
   - All five methods, and full or sampled verify.
   - Bad ranges, cancellation, a bounds check on every write, and progress at least 4 times a second.
4. **CLI.**
   - `blankslate wipe` plans the jobs, takes the PRD §5.3 confirmation, runs the 5 s grace period, drives the helper,
     and prints one live line per device or a `--json` event stream.
   - Every attempt goes to the history log.
   - `show`, `unmount` and `history` join `list`.
5. **App.** The app only follows the core's new verdicts in M1: the amber blocked badge with Unmount, and greyed
   write-protected or no-medium devices. The erase flow is M2.

## User Stories

1. **As a user, blankslate never offers a disk that holds my running system, however it is layered.**
   (PRD §5.1 rules 2-3; bs-702)
   - The gate walks holders and slaves from every essential mount (`/`, `/boot`, `/boot/efi`, `/usr`, `/var`, `/home`)
     down to the physical disks, through partitions, dm, LVM, LUKS and md. Every disk it reaches is
     `Protected: system disk`.
   - A device with active swap, or with any holder (a member of an active VG or md array, or an open LUKS mapping), is
     `Protected` with that reason.
   - The `luks-root-on-usb` fixture flips to `Protected: system disk`. New fixtures cover a stick in an md array, swap
     on a stick, and an LVM PV on a stick, each with a near miss that stays wipeable.
   - The property test is extended: no device whose mount or holder chain reaches `/` is ever wipeable.

2. **As a user, blankslate refuses its own medium, virtual devices, write-protected media and anything over 4 TB.**
   (PRD §5.1 rules 4-6, §5.2; bs-ynz)
   - Rule 4: a device holding the running `blankslate`, the helper or the AppImage is refused.
   - Rule 5: virtual devices (loop, ram, zram, nbd, dm, md) are refused. Optical drives get their own reason, "optical
     drive", not "virtual device".
   - The `test-devices` exception admits only loop devices backed by a file in `/var/lib/blankslate-loop/`, the
     wrapper's directory (PRD §11). Every other loop device stays refused even in a test build.
   - Above 4 TB: refused in v1.
   - Every hard refusal has a fixture that triggers it and a near miss that does not (PRD §11).

3. **As a user, a stick I can fix shows what is wrong and how to fix it.** (PRD §4.1, §5.2, §5.1.6; bs-ae7, bs-eeb)
   - A new verdict, *blocked*, carries one or more resolvable blocks:
     - mounted (with its mount points)
     - open by a process (with the process name, when visible)
     - larger than 512 GB, needing an explicit acknowledgement
   - Wipeable devices may carry warnings: an EFI system partition, an ISO 9660 hybrid image or a Linux root filesystem,
     each named.
   - The default `blankslate list` and the app's main grid show removable devices that are write-protected or have no
     medium, greyed, with their reason. Other protected devices stay under `--all` and the collapsed group.
   - `blankslate unmount <device>` and the app's *Unmount* (on the amber badge) unmount every partition through
     UDisks2, as the user, without root.

4. **As a user, I erase several sticks at once from the CLI and see each one's progress.** (PRD §5.3, §6, §8)
   - Command line: `blankslate wipe <device>... [--method zero|random|quick|multipass|discard]
     [--verify full|sampled|none] [--dry-run] [--yes --confirm <tag-suffix>...] [--json]`. `--format` and `--label` are
     M3.
   - Confirmation:
     - Interactive runs list every device with its tag, capacity, partitions and labels, then require typing the
       number of devices, or the last four characters of the tag for one device.
     - Non-interactive runs require `--yes` and a matching `--confirm` per device. Any mismatch aborts everything
       before a write.
     - Devices over 512 GB need their own acknowledgement.
   - A 5 s grace countdown, with Ctrl-C to cancel, runs before the first write. `--dry-run` stops before opening any
     device.
   - Human output is one live line per device: phase, percent, speed, ETA. `--json` is a versioned event stream.
   - Defaults are Zero with full verify (PRD §13.3). Hardware discard is offered only where the device advertises it.
   - One failing, cancelled or removed device never stops the others. Each is reported as such and left marked
     partially erased.

5. **As a user, what was erased is exactly what I confirmed, and nothing else is touched.** (PRD §4.2, §5.1.7, §5.4)
   - The helper re-runs the gate on a fresh snapshot of its own. It re-checks the full fingerprint: transport, bus
     path, vendor, model, serial, capacity, sector sizes, by-id and sysfs path, never just the display tag. Any
     difference refuses that device's job and requires a new confirmation.
   - The helper finds the device to open from its own snapshot and opens it with `O_EXCL`.
   - It never writes outside `[0, size)`, checked on every write.
   - It never trusts its caller. A malformed, unknown-version or out-of-order message is refused.
   - Two serial-less sticks on the same bus path have distinguishable fingerprints, or the helper refuses (bs-6nq).

6. **As a user, I know whether the wipe really worked.** (PRD §6.1, §6.2, §6.3)
   - Full verify reads back every byte. For random data the helper regenerates the stream from the job's seed.
     Sampled verify reads 1% of the device in random 1 MiB blocks, plus the first and last 64 MiB.
   - Before verify the helper syncs the data to the device and flushes the kernel's buffer cache, so verify reads the
     media.
   - Write errors are retried 3 times, then the range is recorded as unwritable and the job continues. A device that
     stops responding fails after a timeout. The result lists every bad range.
   - The CLI's method help and the end of a wipe say plainly what an overwrite of flash does and does not guarantee
     (§6.3).

7. **As a user, every wipe is recorded.** (PRD §7, §5.4)
   - Every attempted job is appended to `~/.local/share/blankslate/history.jsonl`, whether it completed, was cancelled,
     failed or was refused by the helper. Each entry records the fingerprint, method, verify mode and result, start
     and end times, bytes written, bad ranges, outcome, app version and hostname.
   - `blankslate history [--json] [--device <tag|serial>]` lists past jobs. Exported wipe records (HTML/PDF, `record`)
     are M3.

8. **As a script, exit codes and JSON are stable and documented.** (PRD §8; bs-5nl, bs-ynz, bs-6nq)
   - Exit codes:

     | Code | Meaning |
     | :--- | :--- |
     | 0 | all succeeded |
     | 1 | any failed or cancelled (also bad ranges, a failed verify, a device removed or unresponsive) |
     | 2 | usage error |
     | 3 | refused by the safety gate (for a run: every job refused) |
     | 4 | not authorised |
     | 5 | discovery or system error (was 4 in M0's `list`) |

     Every code has a test.
   - JSON schema 2 for `list` and `show` (new verdicts, reasons and warnings), and schema 1 for the `wipe` event stream
     and `history`. Each schema version is asserted in tests.
   - The display tag uses MB below 1 GB.

9. **As the project, the real-device path is tested on every verify.** (PRD §11, §13.4)
   - The `test-devices` cargo feature enables the loop exception and the direct spawn of the helper. The suite runs
     only under `BLANKSLATE_LOOP_TESTS=1` and gets its devices from `sudo -n /usr/local/sbin/blankslate-loop`.
   - What it proves:
     - Several loop devices wipe in parallel from the CLI with full verify, for each method that loop devices support.
     - A detach and re-attach between confirmation and open is refused as a stale fingerprint.
     - A device detached mid-wipe fails as removed while the others finish.
     - Nothing outside the loop devices changes.
   - `verify` runs the suite. If the wrapper is missing it fails with a hint, never skipping silently. A release build
     is checked to contain no `test-devices` code.

## Out Of Scope

- The desktop erase sheet, live progress cards, done states, history and settings screens: M2. M1's app changes are
  limited to story 3.
- Post-wipe partitioning and format (`--format`, `--label`), wipe records (HTML/PDF/`record`), notifications and
  packaging: M3. M1 ships a reference polkit action file for the operator to install by hand.
- ATA/NVMe Secure Erase, the Windows port (PRD §2.2, §12 Later).
- Asserting throughput in tests. The §3.4 throughput and memory figures are measured and recorded in the exit review,
  not asserted.

## Other Notes

- **Machine (2026-10-22).** 6 cores, 15 GB RAM, 77 GB free on `/`. `pkexec`, `mkfs.exfat` and `mkfs.fat` are
  installed. The loop wrapper and its NOPASSWD rule are installed and checked (`scripts/host/`, PRD §13.4). No USB
  storage is attached to the VM. M1 needs none: the real-stick run is at M2's exit (operator, 2026-10-22).
- **Agents have no root.** The loop suite runs as the user against devices the wrapper hands out. Installing the
  helper at a fixed root-owned path with the polkit action, for the real-stick run, is an operator step at M2's exit.
  M1 builds and unit-tests the `pkexec` path but never runs it.
- **Invariants.** These hold throughout (`docs/invariants.md`):
  - Only the helper opens a block device for writing. In M1 it also does all reads of device contents (verify).
  - OS code lives in `core::platform` and the helper's `RawDevice` only.
  - The UI and CLI render verdicts and never decide.
  - The gate is pure over a snapshot.
  - No network.
- **Dependencies** are named per bead in the implementation plan. CLAUDE.md allows none beyond the PRD or a plan.
