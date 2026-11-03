---
plan_slug: m2-desktop-app
phase: requirements
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
status: approved
created_at: '2026-11-02T14:30:00Z'
updated_at: '2026-11-02T14:09:00Z'
---

# Requirements: M2 The desktop app

## Problem Statement

M1 (closed, main `4c53681`) wipes from the CLI, safely. Several loop devices wipe in parallel with full verify. Every
hard refusal is proven by a fixture, and the helper refuses a stale fingerprint. The desktop app is still the Devices
screen only:

- device cards with hotplug, and the Protected group;
- the amber blocked badge with *Unmount*, and greyed write-protected and no-medium devices;
- light and dark tokens, Inter and Lucide;
- typed IPC (`list_devices`, `unmount`) with a mock backend driven by Playwright scenarios.

Nothing in the window can erase anything.

M2 makes the whole flow of PRD §9 work in the app: select, confirm, watch, finish, look back, set preferences. It also
does the real-device run that moved from M1's exit to M2's (operator, 2026-10-22). Real sticks wipe in parallel from
the CLI with full verify, through `pkexec` and the installed helper. The exit criteria are in PRD §12.

Four open beads are folded in:

- bs-ranv: a stick pulled mid-wipe ends as *removed*, on a real device.
- bs-szur: does `diskseq` change on a real card swap?
- bs-jbsa: the AppImage caller under `pkexec`.
- bs-3yph: the helper re-checks `diskseq` on the opened device. It is labelled m1 but was never done.

## Solution

1. **One job driver.** The run logic the CLI has today moves into `blankslate-core`, so the CLI and the app share it:
   - planning;
   - the helper session: spawn, `pkexec` or direct, the protocol, cancel;
   - the grace countdown;
   - outcome mapping and history records.

   The CLI's behaviour, output and exit codes do not change. The app gets the same guards because it calls the same
   code, not a copy.
2. **App backend.** The Tauri side gains commands and events, each with a Tauri permission (invariant 5):
   - plan and confirm a batch;
   - start it, and cancel one job or all;
   - stream each job's progress and outcome;
   - read the history;
   - read and write the settings.

   It starts the helper through `pkexec` in release builds, once per app session, and spawns it directly in
   `test-devices` builds. The app never runs as root.
3. **Screens.** The Erase sheet, Progress, Done, History and Settings of PRD §9.1. They are built on M0's tokens and
   components and driven through the mock backend in Playwright.
4. **Helper gaps.** The `diskseq` re-check on the opened device (bs-3yph) and the AppImage caller (bs-jbsa).
5. **Real-device exit.**
   - A reference installer, `scripts/host/install-helper`, which the operator runs with sudo.
   - The CLI and app runs on real sticks passed through to the VM.
   - The §3.4 figures, measured and recorded.
   - The operator's sign-off on the look.

## User Stories

1. **As a user, I pick the sticks to erase and see exactly what will be erased before anything happens.**
   (PRD §5.3, §6.1, §6.3, §9.1 Erase sheet)
   - Selection:
     - Nothing is pre-selected, and there is no "select all".
     - Only wipeable cards can be selected. Blocked and protected cards cannot, and they show why.
     - Selecting one or more cards opens the Erase sheet.
   - The sheet lists every selected device with its display tag, capacity, partitions and labels.
   - Method:
     - Zero, Random, Quick, Multi-pass and Hardware discard, each with a one-line explanation. Hardware discard is
       shown only when the device advertises support.
     - Multi-pass carries the note that it adds nothing on flash and wears the device.
     - The §6.3 flash honesty text is on the sheet in plain words.
   - Verify: full, sampled or none. Zero with full verify is the default (PRD §13.3) unless Settings change it.
   - Confirmation:
     - The user types the number of devices, or the last four characters of the tag when there is one device.
     - The user then holds *Erase* for 1.5 s.
     - Every device over 512 GB needs its own acknowledgement on the sheet, separate from the count.
     - The whole flow works from the keyboard, with an equivalent to the hold.
   - *Simulate*:
     - It runs discovery, the gate, the plan and the confirmation, and stops before the helper opens any device.
     - The sheet says plainly that it is a simulation. A simulated run is not recorded in history.
   - If a selected device changes or leaves while the sheet is open, the sheet drops it or invalidates the
     confirmation, and says so. A device is never erased on a confirmation given for a different set.
   - Format and label are not on the sheet in M2 (M3).

2. **As a user, I watch every stick erase side by side, and stopping one never touches the others.**
   (PRD §1.1 pillar 3, §3.4, §5.3 grace period, §5.4, §6.2, §9.1 Progress)
   - After confirmation, each job shows a visible 5 s countdown with *Cancel* before its first write.
   - The selected cards stay in place and become live. Each shows:
     - a progress ring;
     - the phase (*Erasing*, *Verifying*);
     - speed with a small throughput sparkline;
     - ETA;
     - *Cancel*.
   - An overall bar shows the batch.
   - Progress is updated at least 4 times a second per device, and interpolated so it never jumps. With *reduce
     motion*, nothing animates.
   - Up to 16 devices run at once.
   - Cancelling one job never affects another. A device unplugged mid-wipe ends as *removed* and the others continue.
   - Authorisation:
     - The first wipe of an app session asks for authorisation once, through polkit.
     - A refused authorisation ends the batch with a clear message and writes nothing.
   - Hotplug during a run keeps working: new devices appear and others leave, without disturbing the jobs.

3. **As a user, when it finishes each card says what happened.** (PRD §5.4, §6.2, §9.1 Done)
   - Each card shows its outcome, using the same outcome set as the CLI:
     - verified (completed);
     - completed with bad sectors, with the bad ranges;
     - verify failed;
     - failed;
     - cancelled;
     - removed;
     - unresponsive;
     - refused by the helper, with the reason. A stale fingerprint asks for a new confirmation.
   - A cancelled or failed device is marked *partially erased*.
   - *Wipe again* returns the device to the grid for a new selection and confirmation. Nothing is re-run without a new
     confirmation.
   - A gentle completion animation plays, and it respects *reduce motion*.
   - *Save record* and the desktop notification are M3.

4. **As a user, I can look back at every wipe, whichever tool did it.** (PRD §7, §9.1 History)
   - The History screen reads the same `~/.local/share/blankslate/history.jsonl` that the CLI writes and lists every
     job, newest first:
     - display tag;
     - method;
     - verify mode and result;
     - start and end times;
     - bytes written;
     - bad ranges;
     - outcome.
   - It is searchable by display tag or serial.
   - A wipe started in the app writes the same record as one started from the CLI, through the shared driver.
     `blankslate history` shows app wipes and the app shows CLI wipes.
   - An unreadable line in the log is reported, not fatal, as in the CLI's `history`.
   - Exported records are M3.

5. **As a user, the app remembers how I like it.** (PRD §9.1 Settings, §9.2)
   - Theme: light, dark or system. System follows the desktop's preference live.
   - Default method and verify, used to fill the Erase sheet.
   - *Reduce motion*. The app also follows the system's reduced-motion preference.
   - Settings are stored locally and persist across restarts. A missing or corrupt settings file falls back to the
     defaults without blocking the app.
   - No setting weakens a guard. The large-device acknowledgement (§9.1 Settings) only explains the 512 GB and 4 TB
     thresholds. Each device over 512 GB still needs its own acknowledgement on the sheet.
   - Sound on completion is M3, with notifications.

6. **As a user, the app is exactly as safe as the CLI.** (PRD §1.1 pillar 1, §4.2, §5, invariants 1-5)
   - The app renders the core's verdicts and decides nothing about safety itself (invariant 3).
   - Confirmation, grace and the job session go through the same core driver as the CLI.
   - The helper re-runs the gate and the full fingerprint check on its own fresh snapshot.
   - A device swapped or replugged between confirmation and open is refused, and the card asks for a new confirmation.
   - The app opens no device itself (invariant 1). It makes no network connections (invariant 5).
   - Each new Tauri command has its own permission, listed in `capabilities/default.json`.
   - The CLI keeps its M1 behaviour: its tests, JSON schemas and exit codes are unchanged after the driver moves.

7. **As a user, the helper closes the last identity gaps.** (PRD §4.2, §5.1.4, §5.1.7; bs-3yph, bs-jbsa)
   - After opening a device, the helper reads its `diskseq` from the opened descriptor. If it differs from the
     confirmed fingerprint, the job is refused as a stale fingerprint before any write. This is tested with the
     `RawDevice` fakes.
   - When the caller is an AppImage, the helper reads `APPIMAGE` from the caller's environment and refuses the stick
     that holds the image (§5.1 rule 4), not only the FUSE mount.

8. **As the project, every screen is covered by Playwright.** (PRD §11, §12 M2 exit)
   - Scenarios on the mock backend:
     - hotplug;
     - a blocked device;
     - 8 parallel wipes;
     - a removal mid-wipe;
     - a failure;
     - a cancel of one job;
     - a stale-fingerprint refusal;
     - authorisation refused;
     - a large device;
     - *Simulate*;
     - history (empty, many, search);
     - settings (theme, defaults, reduce motion).
   - The confirmation is tested both ways: the wrong count or suffix keeps *Erase* disabled, and a hold under 1.5 s
     does nothing.
   - A keyboard-only run goes from selection to Done.
   - Screenshots of every screen, in both themes, are generated by Playwright with the bead that changes them and
     viewed by it. `app/screenshots/` is git-ignored, so they are not committed (operator 2026-11-03).

9. **As the operator, I see it work on real sticks before M2 closes.** (PRD §3.4, §12 M2 exit; bs-ranv, bs-szur)
   - `scripts/host/install-helper`:
     - It is a reference copy like the loop wrapper.
     - Run with sudo from a release build, it installs the helper at `/usr/libexec/blankslate/blankslate-helper` and
       the polkit action `org.blankslate.wipe`.
     - It refuses a `test-devices` build. The operator runs it; no agent gains root.
   - Real devices reach the VM by USB passthrough from the KVM host.
   - CLI: several real sticks wipe in parallel with full verify through `pkexec` and the installed helper.
   - App: the whole §9 flow on real devices, from plug-in to History.
   - bs-ranv: one of several sticks is pulled mid-wipe. That job ends *removed* (history outcome, CLI exit 1), and the
     others complete.
   - bs-szur: a card is swapped in a reader and a stick is replugged, with `/sys/block/<dev>/diskseq` read before and
     after. Record whether blankslate refuses the swapped card. If it does not, the PRD §4.2 wording and the
     serial-less card-reader case get a follow-up.
   - §3.4 figures, measured and recorded in the exit review, not asserted:
     - throughput against `dd bs=4M oflag=direct` on the same stick;
     - app start to device list;
     - hotplug to card;
     - app CPU and frame rate during the parallel run;
     - helper memory per device.
   - The operator signs off the look on the real window.

## Out Of Scope

- Post-wipe partitioning and format, and `--format` and `--label` in the CLI (M3).
- Wipe records: HTML, PDF and `record`, plus *Save record* (M3).
- Desktop notifications and sound on completion (M3).
- The accessibility pass and screen-reader audit (M3). M2 still keeps the flow keyboard-operable and every control
  labelled.
- `.deb` and AppImage packaging (M3). bs-jbsa's helper code is in M2, but building an AppImage is not.
- ATA/NVMe Secure Erase and the Windows port (PRD §2.2, §12 Later).
- Asserting throughput, frame rate or CPU in tests.

## Other Notes

- **Real devices (operator, 2026-11-02).** USB passthrough of a hub or readers from the KVM host to this VM. The VM
  has no USB storage today: `lsusb` shows only QEMU's tablet. The operator runs the exit at the VM console
  (seat0), with the sticks in hand. Workers build and test against mocks and loop devices only.
- **Helper install (operator, 2026-11-02).** By hand, with sudo, from a release build the mayor names, through
  `scripts/host/install-helper`. No sudoers rule: PRD §13.4 rejected giving root to user-built binaries. Everyday
  development and Playwright spawn the helper directly as the user in `test-devices` builds.
- **Look sign-off (operator, 2026-11-02).** Only at the exit, on the real window. Screens are built on M0's tokens
  and PRD §9.2 without an earlier review. The risk of late rework is accepted. Beads still generate and view
  screenshots (git-ignored, not committed, operator 2026-11-03); the exit review regenerates them from main.
- **The driver lives in the CLI today.** The session, grace, outcome mapping and history writes are in
  `crates/cli/src/wipe.rs` (982 lines). The core has the protocol (`protocol.rs`), admission (`jobs.rs`) and history
  I/O (`history.rs`). Moving the rest into the core comes first, and the CLI's M1 tests are its regression net.
- **Agents have no root.** Playwright runs against the mock backend. Tauri-side code is tested in Rust. Loop-device
  checks of the app path, if any, use the existing wrapper under `BLANKSLATE_LOOP_TESTS=1`.
- **Invariants** hold throughout (`docs/invariants.md`). Invariant 5's permission list grows only by the new commands.
- **Dependencies** are named per bead in the implementation plan. None are added without the PRD or the plan.
