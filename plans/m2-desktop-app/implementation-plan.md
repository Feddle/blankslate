---
plan_slug: m2-desktop-app
phase: implementation-plan
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m2-desktop-app/requirements.md
status: approved
created_at: '2026-11-02T14:40:00Z'
updated_at: '2026-11-02T15:19:00Z'
---

# Implementation Plan: M2 The desktop app

## Summary

Nine beads in one convoy. They run in four tracks, and the tracks meet at the exit review.

- **Driver track (core, then the helper):**
  - D1: the CLI's run logic moves into `blankslate-core`. The CLI's output does not change.
  - H2: the helper serves several batches in one session, so the app authorises once per app session (operator,
    2026-11-02).
- **Helper gaps:** H1 covers bs-3yph (re-check `diskseq` on the opened device) and bs-jbsa (the AppImage caller). It
  can start at once.
- **App track:**
  - A1: the Tauri backend and the mock backend.
  - U1: selection and the Erase sheet.
  - U2: grace, progress and Done.
  - U3: History and Settings, which runs beside U1 and U2.
- **Install:** P1 is `scripts/host/install-helper` and the release build recipe. It can start at once.
- **Exit:** X is the real-device run with the operator. It covers bs-ranv, bs-szur and the §3.4 figures.

```
D1 driver into core ──────────┐
                              ├─► H2 helper: many batches ─► A1 app backend ─┬─► U1 erase sheet ─► U2 progress + done ─┐
H1 helper gaps (3yph, jbsa) ──┘                                              └─► U3 history + settings ───────────────┼─► X exit
P1 install-helper + release recipe ────────────────────────────────────────────────────────────────────────────────────┘
```

D1, H1 and P1 start in parallel. H2 waits for D1, because the driver must keep a link across batches. It also waits
for H1, because both edit `crates/helper/src/session.rs`. A1 needs D1 and H2. U1 and U3 need A1's bindings. U2 follows
U1: both edit the device card and the selection state. U3 touches only new screens and the header navigation, so its
`App.svelte` merge with U1 and U2 is mechanical.

One batch runs at a time in M2 (operator, 2026-11-02). Concurrent batches are a follow-up bead outside M2, labelled
`later`.

## Current System

Main is `cc81318` (M1 closed at `4c53681`; M2 requirements approved 2026-11-02).

- **`crates/cli/src/wipe.rs`** (982 lines) is the whole run:
  - resolve, `admission` per device, `jobs::plan`;
  - the confirmation (`confirm.rs`: `suffix`, `check_answer`, `check_large_answer`, `check_flags`);
  - `session()`: spawn, then Hello/Ready, Plan with Accepted/Refused per job, `grace()`, Start, `wipe_loop()` on
    Progress/Finished/Refused/Error, Bye;
  - outcome mapping (`final_of`, `final_of_refusal`, `run_exit`), `write_history`, `finish()`;
  - `FLASH_NOTE` and `METHOD_HELP`.

  Everything external sits in `Env`: platform, `spawn`, `CancelToken`, `Clock`, input, out, err, tty flags, history
  path, hostname and `grace_secs`. Rendering (human lines, `--json` events) is interleaved with the logic.
  `crates/cli/tests/wipe.rs` has 30 tests on a scripted helper (`tests/support/harness.rs`). Those tests are the
  regression net for D1.
- **`crates/cli/src/link.rs`:** `HelperLink { send, recv(wait) -> Recv }`, plus `Threaded`, which reads a `HelperConn`
  on a thread. **`cancel.rs`:** `CancelToken`, an `AtomicUsize` count that supports cancelling everything only.
- **`crates/core`** already has:
  - `protocol.rs`: `ClientMsg`/`HelperMsg`, `CancelTarget::{All, Job}`, `Refusal`
    (`FingerprintDiffers { field }`, ...) and a fixed `Version` of 1;
  - `jobs.rs`: `Admission`, `Job`, `Plan`, `plan()`;
  - `history.rs`: `Record`, `append`, `read` returning `Loaded` with unreadable lines, and `matches`;
  - `platform/spawn.rs`: `launch_plan()` (`pkexec /usr/libexec/blankslate/blankslate-helper`, or a direct spawn under
    `test-devices`), `spawn_helper() -> HelperConn`, and `is_not_authorised`.
- **`crates/helper/src/session.rs`:**
  - States are `AwaitHello -> Idle -> Planned -> Running -> Done`, with one Plan per session. A second Plan is
    `out_of_order`.
  - `open_job` binds by fingerprint, including `diskseq`, from a fresh snapshot, then checks the opened size and
    logical sector only. That leaves bs-3yph's window.
  - `cancel_pending(only)` already cancels one job before it opens.
- **`crates/helper/src/raw/linux.rs`:** the ioctls `BLKGETSIZE64`, `BLKSSZGET`, `BLKPBSZGET`, `BLKFLSBUF`, `BLKDISCARD`
  and `BLKSECDISCARD`, the only `unsafe`. `RawDevice` is in `raw/mod.rs`, and `MemDevice`/`FileDevice` are in
  `testkit.rs`.
- **`crates/core/src/platform/linux.rs`:** `running_from_at(proc, ppid, ...)` counts `/proc/self/exe`, the helper path
  and, through `with_caller`, the parent's `exe`. For an AppImage the parent's `exe` is inside `/tmp/.mount_*`, which is
  bs-jbsa's gap.
- **App, Rust (`app/src-tauri/src/lib.rs`, 172 lines):**
  - The commands are `list_devices` and `unmount`, and the event is `devices_changed`.
  - `tauri-specta` (`=2.0.0-rc.25`) exports `app/src/ipc/bindings.ts`, pinned by `bindings_are_up_to_date`.
  - `build.rs` allows commands by name (`AppManifest::commands`), and `capabilities/default.json` lists
    `allow-<command>`.
- **App, frontend (`app/src`, about 1,700 lines):**
  - `App.svelte` shows the Devices screen only. `state/screen.svelte.ts` has `Screen = "devices"`.
  - Components in `lib/`: `DeviceCard`, `DeviceGrid`, `ProtectedGroup`, `EmptySlotCard`, `Notice`, `MediaIcon`, plus
    `display.ts` and `motion.ts` (which reads `prefers-reduced-motion`).
  - `styles/tokens.css` has light and dark tokens. The dark values appear twice, for the media query and for
    `data-theme`.
  - `ipc/backend.ts` is the `Backend` interface, with `tauriBackend` and `mockBackend` driven by `ipc/scenarios/*.ts`
    built with `scenarioKit.ts`. Playwright pushes updates through `window.__blankslateMock`.
  - Five e2e specs, and screenshots in `app/screenshots/` for Devices states at 720x480 and 960x640, in both themes.
- **Packaging:** `packaging/polkit/org.blankslate.wipe.policy` (`auth_admin_keep`, `exec.path` set to the install path)
  is a reference file. Nothing installs it. `scripts/host/` has the loop wrapper and its sudoers file.
- **Release check:** `crates/cli/tests/release_build.rs` scans a release build for `discover::TEST_DEVICES_MARKER` and
  `BLANKSLATE_HELPER`.

## Proposed Implementation

### D1 — The run driver moves into the core (PRD §5.3, §5.4, §7, §8; story 6)

The aim is one implementation of "confirm, ask the helper, count down, start, follow, record" for both front ends.

- **New `crates/core/src/run/`:**
  - `link.rs`: `HelperLink`, `Recv` and `Threaded`, moved from the CLI.
  - `cancel.rs`: `CancelToken` grows a per-job queue. `trip()` cancels everything, as now, and `cancel_job(JobId)`
    pushes onto the queue, which the driver drains.
  - `clock.rs`: `Clock` and `SystemClock`.
  - `mod.rs`: the driver.
- **The driver's API:**

  ```rust
  pub struct Session { link: Box<dyn HelperLink>, ... }       // after Hello/Ready
  impl Session {
      pub fn open(spawn: &dyn Fn() -> Result<Box<dyn HelperLink>, Error>, client: &str, cancel: &CancelToken)
          -> Result<Session, OpenError>;                         // NotAuthorised | Discovery(String)
      pub fn run_batch(&mut self, batch: &Plan, ctx: &mut RunCtx<'_>) -> BatchEnd;
      pub fn close(self);                                         // Bye
  }
  pub struct RunCtx<'a> { clock, cancel, sink: &'a mut dyn Sink, history: Option<PathBuf>, hostname, grace_secs }
  pub trait Sink { fn event(&mut self, e: &RunEvent); }
  pub enum RunEvent { Refused{..}, Countdown{seconds_left}, Started, Progress{job_id, phase, done, total, speed, eta},
                      Finished{job_id, fin: Final, report: Option<Report>}, Notice(String) }
  pub struct Final { pub outcome: Outcome, pub reason: Option<String> }
  pub struct BatchEnd { pub finals: Vec<(JobId, Final, Option<Report>)>, pub broke: Option<Broke> }
  ```

  - `run_batch` is today's `session()` from Plan to the last Finished, without Hello or Bye. Its states are Plan,
    `await_plan`, grace, Start, `wipe_loop`, settle.
  - `Final` drops `exit`. The CLI maps `BatchEnd` to `Exit` with today's `run_exit`.
  - `write_history` moves in, so every front end records the same `Record`.
  - The per-job cancel sends `ClientMsg::cancel(CancelTarget::Job(id))`. During grace it marks that job cancelled
    (history outcome `cancelled`, "cancelled in the grace period") and sends `Cancel(Job)` immediately after Start;
    the helper's `cancel_pending(Some(id))` drops it before open.
- **`crates/core/src/confirm.rs`:** `suffix`, `check_answer`, `check_large_answer` and `check_flags` move out of the
  CLI. The prompt text stays in the CLI.
- **Shared texts:** `FLASH_NOTE` and the one-line method texts move into the core (`run::texts`), so the app shows the
  same words. `METHOD_HELP` is built from them.
- **The CLI:**
  - `wipe.rs` keeps argument handling, resolution, prompts and rendering.
  - A `CliSink` turns `RunEvent`s into exactly today's human lines, redraws and `--json` events.
  - `main.rs` builds `Session::open`, calls `run_batch` once, then `close`.
  - `link.rs` and `cancel.rs` become re-exports or are deleted.
- **Tests:**
  - `crates/cli/tests/wipe.rs` passes unchanged. No snapshot or expected string is edited. A diff to those files is
    a review finding.
  - New `crates/core/tests/run.rs` covers the driver with a scripted link (the harness moves to
    `crates/core/tests/common/`):
    - cancel one job in grace and cancel one mid-wipe, while the others complete;
    - a helper error mid-batch, and Closed;
    - NotAuthorised at open;
    - history written for every job, including refused ones;
    - two `run_batch` calls on one `Session`, against a script that answers both.
- **Dependencies:** none.

### H1 — The helper closes the last identity gaps (PRD §4.2, §5.1.4, §5.1.7; bs-3yph, bs-jbsa, bs-gntl; story 7)

- **bs-3yph:**
  - `raw/linux.rs` gets `BLKGETDISKSEQ = 0x8008_1280` (`_IOR(0x12, 128, __u64)`) and a `diskseq()` read through
    `ioctl_u64`, with a SAFETY note like its siblings.
  - `RawDevice::diskseq(&self) -> io::Result<Option<u64>>` defaults to `Ok(None)`, for regular files and for `ENOTTY`
    on kernels before 5.15. `MemDevice` and `FileDevice` get a scriptable value.
  - In `session.rs`, `open_job` compares it with `job.fingerprint.diskseq` (a `u64` where 0 means not reported)
    after the size and sector checks. When the opened device reports `Some(n)`, the fingerprint is nonzero and they
    differ, the job gets `Refusal::FingerprintDiffers { field: "diskseq" }` before any write and the descriptor is
    closed.
  - Tests in `crates/helper/tests/session.rs` with `MemDevice`: a match goes ahead; a mismatch is refused, and no
    write is recorded; `None` from the device or 0 in the fingerprint keeps today's behaviour.
- **bs-jbsa:**
  - `caller_exe` in `core/src/platform/linux.rs` also reads `/proc/<ppid>/environ`, NUL-split. If it holds
    `APPIMAGE=<path>`, that path is `stat`ed and its device added to `running_from`, beside the parent's `exe`.
  - An unreadable environ or a missing file is skipped, as for other callers. Only `/proc/self/exe` is mandatory.
  - Tests use `running_from_at` with a fake proc root: an environ with `APPIMAGE` on a stick's partition makes the
    stick `Protected: running from`; an environ without it changes nothing.
- **bs-gntl** (operator 2026-11-02):
  - The CLI already refuses discard where `Device.discard_supported` is false (bs-a2g7), but the helper's own gate
    does not re-check it. In `open_job`, after `bind` and `admit` and before the device is opened, a job whose
    method is `Method::Discard` on a device whose `discard_supported` is false in the helper's own snapshot gets
    a new `Refusal::DiscardUnsupported` (wire `"refusal": "discard_unsupported"`), with nothing opened or written.
  - The new variant gets a protocol v1 golden, `crates/core/tests/protocol/refused_discard_unsupported.json`, wired
    into `crates/core/tests/protocol.rs` beside the other refusals. Callers that render refusals (the CLI) get a
    plain text for it.
  - Tests in `crates/helper/tests/session.rs`: Discard on a device without discard support is refused and nothing
    is opened or written; Discard on a supporting device and other methods on a non-supporting one go ahead.
- **Dependencies:** none.

### H2 — The helper serves several batches in one session (PRD §3.1; story 2, operator 2026-11-02)

- **`crates/helper/src/session.rs`:**
  - When every job of a batch has its `Finished` or `Refused` and the workers have joined, the state goes from
    `Done` back to `Idle`, clearing `planned`, `pending` and the job table.
  - A new `Plan` takes a fresh snapshot, as the first one does, and job ids may repeat across batches.
  - A `Plan` while `Planned` or `Running` stays `out_of_order`. The helper itself enforces one batch at a time.
  - The module comment's state line is updated.
- **No wire change.** The client knows that a batch has ended from its per-job messages, and `Version` stays 1. The
  CLI sends one batch, then Bye, and does not notice.
- **Tests (`crates/helper/tests/session.rs` plus the protocol goldens):**
  - two batches in one session, where the second plans a device the first wiped;
  - a Plan while Running is refused as out of order;
  - Cancel after a batch has settled does nothing;
  - Bye between batches ends cleanly.

  A `core/tests/run.rs` case runs two batches through `Session` against the real helper binary under `test-devices`
  on files. That is the `crates/helper/tests/binary.rs` pattern.
- **Dependencies:** none.

### A1 — App backend and mock backend (PRD §3.1, §7, §9; stories 1-6)

- **Rust, a new `app/src-tauri/src/wipe.rs`.** App state is `Wipe { session: Mutex<Option<Session>>, batch:
  Mutex<Option<Running>> }`, where `Running` holds a `CancelToken` and the driver thread.

  | command | does |
  | :--- | :--- |
  | `plan_batch(by_ids, method, verify) -> BatchPlan` | Takes a fresh snapshot, then `discover`, then `admission` per device; a non-wipeable or unknown id is an error with the reason. Builds `jobs::plan` and keeps it under a `plan_id`. Returns per device the display tag, capacity, partitions, labels, `large` and `discard_supported`, plus the method texts and `FLASH_NOTE` from the core. |
  | `start_batch(plan_id, answer, acks, simulate)` | Runs `confirm::check_answer` and `check_large_answer` per large device. Re-snapshots and requires every planned fingerprint to be present unchanged; otherwise the error is "the devices changed; confirm again". Refuses while a batch runs ("a wipe is running"). `simulate` ends here with a `simulated` event and writes no history. Otherwise it opens the `Session` lazily (pkexec once per app session; reopened if the helper has died) and runs `run_batch` on a thread. |
  | `cancel_job(job_id)`, `cancel_all()` | Through the `CancelToken`. |
  | `read_history(query)` | `history::read` and `matches`, newest first, with the unreadable-line count. |
  | `get_settings()`, `set_settings(settings)` | See `settings.rs` below. |

  - Event `batch_event` (tauri-specta, tagged), from a `Sink` that forwards `RunEvent`s:
    `countdown{seconds_left}`, `started`, `progress{job_id, phase, done, total, speed_bps, eta_s}` (coalesced to at most
    10 Hz per job, never below the helper's 4 Hz), `finished{job_id, outcome, reason, verify, bad_ranges,
    bytes_written}`, `refused{job_id, reason}`, `ended{broke: null|"not_authorised"|"helper_failed"}`,
    `simulated`.
  - The session closes (`Bye`) when the app exits.
- **`app/src-tauri/src/settings.rs`:**
  - `Settings { theme: System|Light|Dark, method: Method, verify: Option<Verify>, reduce_motion: bool }`, stored at
    `$XDG_CONFIG_HOME/blankslate/settings.json`, else `~/.config/blankslate/settings.json`.
  - Writes are atomic (temp file, then rename). A missing file gives the defaults. A corrupt file gives the defaults
    plus a `notice`, and the file is left in place until the next save.
- **Wiring:**
  - `build.rs` `AppManifest::commands` gains the seven commands.
  - `capabilities/default.json` gains their `allow-*` entries and its description is updated (invariant 5).
  - The bindings are regenerated, and `bindings_are_up_to_date` pins them.
- **Frontend IPC:**
  - `backend.ts` gains `planBatch`, `startBatch`, `cancelJob`, `cancelAll`, `readHistory`, `getSettings`,
    `setSettings` and `onBatchEvent`, implemented in `tauriBackend.ts`.
  - In `mockBackend.ts`, a scenario may carry a `batch` script: per device, a progress rate and an end
    (`completed`, `bad_ranges`, `verify_failed`, `failed`, `removed_at`, `unresponsive`, `refused`), plus
    `auth: "refused"`, `history` records and `settings`.
  - Timers go through `setTimeout`, so Playwright's `page.clock` runs a 16-device batch in milliseconds.
  - `scenarioKit.ts` gains builders for these.
- **Tests:**
  - Rust: unit tests of the command functions over a fake `Platform` and the core's scripted link. They cover a
    wrong answer, a missing large-device ack, a changed fingerprint, start while running, simulate, NotAuthorised at
    open (the session is not kept), a helper death (the next batch reopens), and settings round trip, corrupt and
    missing.
  - `bun run check` holds the mock to the bindings' types.
- **Dependencies:** none new. `serde_json` moves from `[dev-dependencies]` to `[dependencies]` in `app/src-tauri` for
  `settings.rs`.

### U1 — Selection and the Erase sheet (PRD §5.3, §6.1, §6.3, §9.1; story 1)

- **`state/selection.svelte.ts`:** the selected by-ids, keyed by fingerprint.
  - Only `wipeable` entries are selectable. Blocked and protected cards show why, and greyed cards are inert.
  - Nothing starts selected, and there is no select-all.
  - On `devices_changed`, a selected device that has gone or whose fingerprint differs is dropped, with a `Notice`
    ("SanDisk ... was unplugged and removed from the selection").
- **`DeviceCard.svelte`:** a selection control (a checkbox role with the tag in its label). An action bar,
  `SelectionBar.svelte`, says "Erase N devices".
- **`EraseSheet.svelte`:** a modal dialog with a focus trap, closed by Escape. It calls `planBatch` when it opens and
  again when the method changes. It holds:
  - the device list: tag, capacity, partitions and labels;
  - `MethodPicker.svelte`: a radio group with the core's one-line texts, and the multi-pass note. Discard is shown
    only when every selected device has `discard_supported`; otherwise one line says why it is absent;
  - `VerifyPicker.svelte`, defaulted from Settings, else full for Zero and Random;
  - the `FLASH_NOTE` text;
  - one acknowledgement checkbox per device over 512 GB, with the PRD §5.2 sentence;
  - `ConfirmInput.svelte`: "Type 3 to erase 3 devices", or "Type the last four characters of the tag". It only
    enables the button; the check is the core's, at `startBatch`;
  - `HoldButton.svelte`: a 1.5 s hold with a visible fill. Pointer up or leave resets it. The keyboard equivalent is
    holding Space or Enter for 1.5 s, announced through `aria-describedby`. With *reduce motion*, the fill is a
    stepped bar, not an animation;
  - the *Simulate* toggle. When it is on, the sheet and the button say "Simulate" and the result is a "Simulated, no
    device was opened" state;
  - a `devices_changed` that changes the planned set clears the answer and the hold, and shows why.
- **Errors from `startBatch`** (a wrong answer, a changed set, a wipe already running) show in the sheet, and the
  sheet stays open.
- **Playwright, `e2e/erase-sheet.spec.ts`:**
  - no pre-selection, and blocked cards cannot be selected;
  - a wrong count keeps Erase disabled;
  - a wrong suffix for a single device;
  - a 1.4 s hold does nothing, and 1.5 s starts;
  - the large-device ack is required;
  - discard is hidden for a mixed batch;
  - Simulate;
  - an unplug while the sheet is open;
  - keyboard-only to the start.

  Screenshots of the sheet for one device, three devices, a large device and Simulate, in both themes and at both
  sizes.

### U2 — Grace, live progress and Done (PRD §5.3, §5.4, §6.2, §9.1; stories 2-3; bs-a5er)

- **`state/batch.svelte.ts`** reduces `batch_event`s into per-device `idle | countdown | running | done` with the
  last `Final`. `screen` stays on Devices. The cards change in place.
- **Countdown:** a 5 s banner with *Cancel all*, and a *Cancel* on each card (`cancelJob`).
- **Running card:**
  - `ProgressRing.svelte` (SVG, interpolated with Svelte's `Tween`, or set directly under reduce motion);
  - the phase, Erasing or Verifying;
  - `Sparkline.svelte`, the speed over the last 30 s, ≤ 120 points;
  - ETA, and *Cancel*.
- **`BatchBar.svelte`:** overall bytes and jobs done.
- **Done card:**
  - The outcome with its icon and text, for each outcome in the requirements' set, using the same words as
    `Outcome::text()` (exported in the core texts).
  - Bad ranges listed (count, total size, first ranges).
  - *Partially erased* on cancelled, failed, removed and unresponsive.
  - A refusal shows its reason. A `fingerprint_differs` refusal says "This device changed since you confirmed it.
    Select it again to confirm."
  - *Wipe again* clears that card's done state and returns it to selectable.
  - The completion animation is a short glow on the ring; under reduce motion there is none.
- **While a batch runs:** other wipeable cards are not selectable, with "A wipe is running". Hotplug still adds and
  removes cards.
- **Closing the window during a batch (bs-a5er, operator 2026-11-03):** the close is intercepted while a batch is
  in countdown or running. A dialog explains that closing cancels the wipe and leaves the devices partially erased,
  with *Keep wiping* (the default, and Escape) and *Close and cancel*. Only the latter lets A1's shutdown run (cancel,
  settle up to 15 s, record). With no batch running the window closes at once. If intercepting needs a permission,
  it is the narrowest one and is named in the report (invariant 5). Playwright covers both choices against the mock.
- **`ended{broke: "not_authorised"}`:** a `Notice`, "Authorisation was refused; nothing was written." No card
  changes state, apart from returning to idle.
- **Playwright, `e2e/progress.spec.ts` and `e2e/done.spec.ts`** (with `page.clock`):
  - 8 parallel wipes to Done;
  - 16 at once;
  - cancel one in the countdown and one mid-wipe, while the others complete;
  - a removal mid-wipe ends *removed*, with the others unaffected;
  - a failure, bad ranges and a failed verify;
  - a stale-fingerprint refusal;
  - authorisation refused;
  - reduce motion;
  - a keyboard-only run from selection to Done;
  - progress updates at least 4 times a second in the DOM (via a mock at 4 Hz).

  Screenshots of the countdown, running, and every Done outcome, in both themes.

### U3 — History and Settings (PRD §7, §9.1, §9.2; stories 4-5)

- **Navigation:** `screen.svelte.ts` becomes `"devices" | "history" | "settings"`. A header nav is added as a tab
  list, and it is keyboard-operable.
- **`HistoryScreen.svelte`:**
  - `readHistory` results newest first, as rows: tag, method, verify mode and result, start and end, duration, bytes,
    bad ranges, outcome;
  - a search box (tag or serial, passed to the core's `matches`);
  - an empty state;
  - the "N lines could not be read" notice;
  - it refreshes when it becomes the current screen, and on `ended`.
- **`SettingsScreen.svelte`:**
  - Theme: System, Light or Dark. It sets or clears `data-theme` on `<html>`; System follows the media query live.
  - Default method and verify.
  - *Reduce motion*. `motion.ts` returns true when the setting or the system says so, and `data-reduce-motion` gates
    the CSS transitions in `tokens.css`.
  - The large-device paragraph: an explanation of 512 GB and 4 TB, with no control.
  - Saved on change through `setSettings`. A corrupt-file notice is shown once.
- **Startup:** settings are loaded before the first paint (`main.ts` awaits `getSettings`), so the theme does not
  flash.
- **Playwright, `e2e/history.spec.ts` and `e2e/settings.spec.ts`:**
  - history empty, 50 records, search by tag, search by serial, unreadable lines;
  - theme switching, including System following an emulated `prefers-color-scheme`;
  - defaults reaching the Erase sheet;
  - reduce motion stopping the transitions;
  - persistence across a reload (through the mock's storage).

  Screenshots in both themes.

### P1 — `install-helper` and the release recipe (PRD §3.1, §10, §12 M2 exit; story 9)

- **`scripts/host/install-helper`** (bash, `set -euo pipefail`), a reference copy like `blankslate-loop`:
  - `install-helper install <release helper>`:
    - it must run as root;
    - it refuses a binary containing `TEST_DEVICES_MARKER` or `BLANKSLATE_HELPER` (the same scan as
      `release_build.rs`);
    - `install -o root -g root -m 0755` to `/usr/libexec/blankslate/blankslate-helper`;
    - `install -m 0644` of `packaging/polkit/org.blankslate.wipe.policy` to `/usr/share/polkit-1/actions/`;
    - it prints both paths and the binary's sha256.
  - `install-helper uninstall` removes both.
  - `install-helper check <binary>` needs no root. It runs only the marker scan.
- **`scripts/host/README.md`:** a "Real-device run" section with the release recipe:
  1. `bun run build` in `app/`;
  2. `cargo build --release -p blankslate -p blankslate-helper`;
  3. `cargo build --release -p blankslate-app --features custom-protocol`;
  4. the install command.

  The release binaries live in the checkout's own target dir (`scripts/target-dir resolve`).
- **Test, `crates/cli/tests/install_helper.rs`:** runs `install-helper check` on a `test-devices` helper (refused,
  exit 1) and on a release helper (ok). It is skipped when no release build exists, as `release_build.rs` does.
- **Dependencies:** none.

### X — M2 exit review (PRD §12; bs-ranv, bs-szur; story 9)

The mayor prepares and records the review. The operator does everything that needs hands or root.

1. The operator passes a USB hub, or the readers, through from the KVM host. `lsblk -d -o NAME,TRAN,RM,SIZE,MODEL`
   shows the sticks as `usb`.
2. The mayor builds the release recipe at main's tip and names the helper's sha256. The operator runs
   `sudo scripts/host/install-helper install <path>`.
3. CLI at the VM console: `blankslate wipe` on 3 or more real sticks with Zero and full verify, through pkexec. All
   complete and verify, with history and exit 0. A Random run on at least one stick.
4. bs-ranv: in a run of 3 or more sticks, the operator pulls one mid-pass. That job is `removed` (in history, exit 1)
   and the others complete.
5. bs-szur: `/sys/block/<dev>/diskseq` before and after a card swap in one reader, and before and after a stick
   replug. Then: confirm, swap the card, start. Is the swapped card refused (`fingerprint_differs`)? If not, a
   follow-up bead on PRD §4.2's card-reader case.
6. App at the console, from the release build:
   - plug in, and the cards appear;
   - Unmount a mounted stick;
   - select 3 or more, confirm, and wipe in parallel;
   - cancel one;
   - Done;
   - History shows both the CLI wipes and the app wipes;
   - Settings: theme and reduce motion.

   One authorisation covers two batches more than 5 minutes apart (H2).
7. §3.4 figures, recorded and not asserted:
   - throughput on one stick against `dd if=/dev/zero bs=4M oflag=direct` on the same stick;
   - app start to device list, and hotplug to card, from the app's timing log (`BLANKSLATE_TIMING=1`) beside
     `udevadm monitor --kernel --udev --subsystem-match=block`, read as `scripts/host/README.md` "Timing log" says
     (operator, 2026-11-03; bs-fuf3). Record hotplug to card with and without Settings' reduce motion: the card's
     260 ms intro runs after the stamped frame;
   - app CPU (`pidstat -p <app> 1`) and helper RSS (`/proc/<helper>/status`) during the parallel run.
8. The operator signs off the look on the real window (operator, 2026-11-02: only at the exit). Changes they ask for
   become beads before M2 closes, or are deferred to M3 by their decision.
9. Recorded in `plans/m2-desktop-app/exit-review.md` and in X's bead notes. PRD §12 marks M2 done with the review's
   commit. bs-ranv and bs-szur are closed by X.

## Testing

- **Done means `scripts/verify` is green** for every bead: fmt, clippy, cargo test (with the loop suite under the
  wrapper), and frontend check, lint, build and Playwright. No bead adds a skip.
- **Regression net for D1:** the 30 CLI `wipe` tests and all snapshots must pass unchanged. The reviewer checks that
  `git diff` touches no expected output in `crates/cli/tests/`.
- **Helper changes (H1, H2):** session tests on `MemDevice`, the protocol goldens, and a binary-level two-batch test.
  The loop suite still passes, since it is the real-device path in verify.
- **App backend (A1):** Rust unit tests of each command function. The bindings test pins the TypeScript contract,
  and `bun run check` pins the mock to it.
- **Screens (U1-U3):** Playwright against the mock with `page.clock`, covering every scenario in requirements story
  8. Screenshots per screen, in both themes, at 720x480 and 960x640, are generated by Playwright into the
  git-ignored `app/screenshots/` and viewed by the bead, as in M0 and M1; they are not committed (operator
  2026-11-03). The operator reviews the look at the exit, not per bead.
- **Never in tests:** real sticks, pkexec, or root. Story 9 is X, by hand.
- **Invariants:**
  - `cfg_guard.rs` still forbids `cfg(target_os)` outside `core::platform` and the helper's `raw`.
  - Invariant 5's permission list grows by exactly the seven commands.
  - The release check still passes, including the app binary, which `release_build.rs` is extended to scan.

## Rollout

- **One convoy for M2, nine beads,** each run on `feddle-flow` with the rig's constraints file. Plan review is on for
  D1, H2 and A1 (the driver, the helper's state machine and the IPC contract) and off for the rest.
- **Order:** D1, H1 and P1 are slung together. Then H2, then A1. Then U1 and U3 together, then U2, then X.
- **Concurrency:** at most 3 runs at once, since `scripts/verify` with Playwright is the heavy step (decision 0008's
  load rule applies).
- **Follow-up outside M2:** "Concurrent batches in the app" (operator, 2026-11-02: one now, two later), labelled
  `later`. It needs the helper to accept a Plan while Running.
- **polkit agent:** the app runs pkexec with no terminal, so it needs the desktop session's polkit agent. X step 6 is
  the first time this is exercised. If the VM's seat0 session has no agent, pkexec fails as not authorised, and the
  app says so. The fix is an operator install, not code.

## Open Questions

None blocking. Two calls made in this plan that the operator may want to revisit:

1. **Discard in a mixed batch** is hidden unless every selected device supports it. The alternative is per-device
   methods in one batch, which the CLI also does not have.
2. **Progress coalescing** is capped at 10 Hz per job to the window. The PRD sets only a floor of 4 Hz, and 16
   devices at the helper's raw rate would spend app CPU against the 5% budget.
