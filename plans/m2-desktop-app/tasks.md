---
plan_slug: m2-desktop-app
phase: tasks
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m2-desktop-app/requirements.md
implementation_plan_file: /home/noble-four/projects/blankslate/plans/m2-desktop-app/implementation-plan.md
status: created
created_at: '2026-11-02T15:25:00Z'
updated_at: '2026-11-02T15:21:44Z'
created_beads_at: '2026-11-02T15:21:44Z'
---

# Tasks: M2 The desktop app

There is one convoy, **M2 — The desktop app**, with 9 beads. Each bead's design is in `implementation-plan.md`, under
the section with the same key. Six open beads are folded in:

| Open bead | Folded into | Closed |
|---|---|---|
| bs-3yph | H1 | when H1 is created |
| bs-jbsa | H1 | when H1 is created |
| bs-gntl | H1 | when folded in (operator 2026-11-02) |
| bs-a5er | U2 | when folded in (operator 2026-11-03) |
| bs-ranv | X | by X, with the real-stick result |
| bs-szur | X | by X, with the card-swap result |

| Key | Bead | Depends on | Group |
|---|---|---|---|
| D1 | The run driver moves into the core; the CLI's output does not change | — | 1 |
| H1 | Helper: `diskseq` on the opened device (bs-3yph), the AppImage caller (bs-jbsa), Discard gate (bs-gntl) | — | 1 |
| P1 | `scripts/host/install-helper` and the release build recipe | — | 1 |
| H2 | Helper serves several batches in one session | D1, H1 | 2 |
| A1 | App backend (commands, `batch_event`, settings, history) and the mock backend | D1, H2 | 3 |
| U1 | Selection and the Erase sheet | A1 | 4 |
| U3 | History and Settings screens, theme and reduce motion | A1 | 4 |
| U2 | Grace, live progress and Done; confirm before closing during a batch (bs-a5er) | U1 | 5 |
| X | M2 exit review on real devices with the operator | U2, U3, P1 | 6 |

Outside the convoy: one follow-up, "Concurrent batches in the app", labelled `later` (operator, 2026-11-02: one batch
now, two later).

Every bead description carries these conventions:
- The PRD (`blankslate_prd.md`) is the spec, and the bead cites its sections. The approved requirements and plan are
  the design.
- `scripts/verify` green is the bar for done. No bead adds a skip.
- The invariants hold:
  - invariants 1-5 of `docs/invariants.md`;
  - `unsafe` only in `crates/helper/src/raw/linux.rs`;
  - no test opens a real `/dev/*` outside the loop suite;
  - no real stick, pkexec or root in any test.
- The CLI's `crates/cli/tests/` expected outputs are never edited to make a change pass.
- A bead may refuse its own premise. Closing with a written finding is better than building the wrong thing.

## Bead Creation Payload

```yaml
target_rig: blankslate
labels: [m2]
convoys:
  - key: M2
    title: "M2 — The desktop app: erase sheet, live parallel progress, done, history, settings; real sticks from the CLI and the app"
    description: |
      PRD blankslate_prd.md section 12 row M2 (real sticks moved here from M1's exit, operator 2026-10-22).
      Requirements: plans/m2-desktop-app/requirements.md (stories 1-9, approved 2026-11-02). Plan:
      plans/m2-desktop-app/implementation-plan.md (approved 2026-11-02). Exit: the whole flow of section 9 works on
      real devices; real sticks wipe in parallel from the CLI with full verify through pkexec and the installed
      helper; Playwright covers every screen; the operator signs off the look. Operator decisions 2026-11-02: USB
      passthrough for real devices; the helper is installed by hand with sudo; the look is signed off only at the
      exit; the helper serves several batches per session; one batch at a time. Folds in bs-3yph, bs-jbsa, bs-gntl (H1),
      bs-ranv and bs-szur (X).
    beads:
      - key: D1
        title: "Run driver into the core — Session/run_batch/Sink, per-job cancel, confirm checks and texts; CLI renders it with unchanged output"
        type: feature
        priority: 1
        description: |
          One implementation of "confirm, ask the helper, count down, start, follow, record" for the CLI and the app.
          The design is in plans/m2-desktop-app/implementation-plan.md section "D1". The spec is PRD §5.3, §5.4, §7,
          §8 and requirements story 6.

          - New crates/core/src/run/:
            - link.rs: HelperLink, Recv and Threaded, moved from crates/cli/src/link.rs.
            - cancel.rs: CancelToken, plus a per-job queue (cancel_job).
            - clock.rs: Clock and SystemClock.
            - mod.rs: Session::open, run_batch and close, RunCtx, Sink, RunEvent, Final (no exit) and BatchEnd.
              run_batch is today's session() from Plan to the last Finished; write_history moves in.
          - Per-job cancel:
            - in grace, the job is recorded cancelled and Cancel(Job) is sent right after Start;
            - mid-wipe, Cancel(Job).
          - crates/core/src/confirm.rs: suffix, check_answer, check_large_answer and check_flags, moved from the CLI.
          - Core texts: FLASH_NOTE and the one-line method texts. METHOD_HELP is built from them.
          - The CLI:
            - wipe.rs keeps arguments, resolution, prompts and rendering;
            - a CliSink reproduces today's human lines, redraws and --json events exactly;
            - run_exit maps BatchEnd to Exit;
            - main opens the Session, runs one batch and closes it.
          - Tests:
            - crates/cli/tests/wipe.rs (30 tests) and every snapshot pass unchanged. Editing an expected output is a
              finding, not a fix.
            - New crates/core/tests/run.rs with the scripted link (the harness moves to core/tests/common/):
              - cancel one job in grace and one mid-wipe, while the others complete;
              - a helper error, and Closed;
              - NotAuthorised at open;
              - history for every job, refused ones included;
              - two run_batch calls on one Session.

          No new dependencies. Commit messages cite the bead id and the PRD section.
        acceptance_criteria:
          - "crates/cli/tests/ has no edited expected output; all 30 wipe tests and the snapshots pass"
          - "crates/core/src/run/ owns the helper session, grace, per-job cancel and history writes; crates/cli/src/wipe.rs only renders and prompts"
          - "core/tests/run.rs covers per-job cancel in grace and mid-wipe, helper failure, NotAuthorised, and two batches on one Session"
          - "scripts/verify is green"
        files: [crates/core/src/run/, crates/core/src/confirm.rs, crates/core/src/lib.rs, crates/cli/src/wipe.rs, crates/cli/src/link.rs, crates/cli/src/cancel.rs, crates/cli/src/confirm.rs, crates/cli/src/main.rs, crates/core/tests/run.rs, crates/core/tests/common/]
        verification: ["cargo test -p blankslate-core", "cargo test -p blankslate", "scripts/verify"]

      - key: H1
        title: "Helper identity gaps — BLKGETDISKSEQ re-check on the opened device (bs-3yph), APPIMAGE from the caller's environ (bs-jbsa), Discard gate (bs-gntl)"
        type: feature
        priority: 1
        description: |
          Close the last windows between "the device you confirmed" and "the device that is written". The design is
          in plans/m2-desktop-app/implementation-plan.md section "H1". The spec is PRD §4.2, §5.1 rules 4 and 7, and
          requirements story 7. Supersedes bs-3yph, bs-jbsa and bs-gntl.

          - bs-3yph:
            - crates/helper/src/raw/linux.rs: BLKGETDISKSEQ = 0x8008_1280 (_IOR(0x12, 128, __u64)) through
              ioctl_u64, with a SAFETY note.
            - RawDevice::diskseq() -> io::Result<Option<u64>>, defaulting to Ok(None) for regular files and for
              ENOTTY.
            - MemDevice and FileDevice get a scriptable value.
            - session.rs open_job: after the size and sector checks, if the device reports Some(n), the fingerprint's
              diskseq is nonzero and they differ, refuse with FingerprintDiffers { field: "diskseq" } before any
              write.
          - bs-jbsa: crates/core/src/platform/linux.rs caller_exe also reads /proc/<ppid>/environ (NUL-split). It
            stats APPIMAGE=<path> and adds that file's device to running_from. An unreadable environ or a missing file
            is skipped.
          - Tests:
            - helper session tests on MemDevice: a match proceeds; a mismatch is refused with no write recorded;
              None, or 0 in the fingerprint, keeps today's behaviour;
            - running_from_at with a fake proc root: APPIMAGE on a stick's partition gives RunningFrom; an environ
              without it changes nothing.
          - bs-gntl: session.rs open_job, after bind and admit and before opening, refuses a Method::Discard job on a
            device whose own-snapshot discard_supported is false with a new Refusal::DiscardUnsupported
            ("discard_unsupported"); protocol v1 golden refused_discard_unsupported.json; CLI text for it; session
            tests (refused with nothing opened or written; supporting device and other methods go ahead).

          No new dependencies.
        acceptance_criteria:
          - "a diskseq mismatch on the opened device is refused as fingerprint_differs (diskseq) before any write, tested on MemDevice"
          - "a caller whose environ holds APPIMAGE on a stick makes that stick RunningFrom, tested with a fake proc root"
          - "Discard for a device whose own snapshot lacks discard support is refused as discard_unsupported before anything is opened, tested in session tests; the new refusal has a protocol v1 golden"
          - "unsafe stays only in crates/helper/src/raw/linux.rs; scripts/verify (with the loop suite) is green"
        files: [crates/helper/src/raw/linux.rs, crates/helper/src/raw/mod.rs, crates/helper/src/testkit.rs, crates/helper/src/session.rs, crates/helper/tests/session.rs, crates/core/src/platform/linux.rs, crates/core/src/protocol.rs, crates/core/tests/protocol.rs, crates/core/tests/protocol/]
        verification: ["cargo test -p blankslate-helper", "cargo test -p blankslate-core", "scripts/verify"]

      - key: P1
        title: "scripts/host/install-helper (install, uninstall, check; refuses test-devices builds) and the release build recipe"
        type: task
        priority: 2
        description: |
          Let the operator install the real helper and polkit action by hand, and nothing else gain root. The design
          is in plans/m2-desktop-app/implementation-plan.md section "P1". The spec is PRD §3.1, §10, §12 row M2 and
          requirements story 9 (operator 2026-11-02: installed by hand with sudo, no sudoers rule).

          - scripts/host/install-helper (bash, set -euo pipefail), a reference copy like blankslate-loop:
            - install <release helper> requires root and refuses a binary containing BLANKSLATE_TEST_DEVICES_BUILD or
              BLANKSLATE_HELPER. It installs the helper with mode 0755 root:root to
              /usr/libexec/blankslate/blankslate-helper, and packaging/polkit/org.blankslate.wipe.policy with mode
              0644 to /usr/share/polkit-1/actions/. It prints the paths and the sha256.
            - uninstall removes both.
            - check <binary> runs only the marker scan and needs no root.
          - scripts/host/README.md: a "Real-device run" section with the release recipe:
            1. bun run build in app/;
            2. cargo build --release -p blankslate -p blankslate-helper;
            3. cargo build --release -p blankslate-app --features custom-protocol;
            4. the install command and where the binaries are (scripts/target-dir resolve).
          - crates/cli/tests/install_helper.rs: check refuses a test-devices helper and passes a release one. Skipped
            when no release build exists, as release_build.rs does.

          Agents never run install (no root).
        acceptance_criteria:
          - "install-helper check refuses a test-devices helper and accepts a release helper, under test"
          - "install refuses without root and refuses a test-devices binary before copying anything"
          - "the README's release recipe builds the CLI, helper and app from a clean checkout"
          - "scripts/verify is green"
        files: [scripts/host/install-helper, scripts/host/README.md, crates/cli/tests/install_helper.rs]
        verification: ["scripts/host/install-helper check <release helper>", "scripts/verify"]

      - key: H2
        title: "Helper serves several batches in one session — Done back to Idle, fresh snapshot per Plan, still one batch at a time"
        type: feature
        priority: 1
        dependencies: [D1, H1]
        description: |
          The app authorises once per app session (operator, 2026-11-02). The design is in
          plans/m2-desktop-app/implementation-plan.md section "H2". The spec is PRD §3.1 and requirements story 2.

          - crates/helper/src/session.rs:
            - When every job of the batch has Finished or Refused and the workers have joined, the state goes from
              Done to Idle, clearing planned, pending and the job table.
            - A new Plan takes a fresh snapshot, and job ids may repeat across batches.
            - A Plan while Planned or Running stays out_of_order: the helper enforces one batch at a time.
            - Update the module comment's state line.
          - No wire change. Version stays 1. The CLI sends one batch, then Bye.
          - Tests:
            - two batches in one session, the second on a device the first wiped;
            - a Plan while Running is refused;
            - Cancel after settle does nothing;
            - Bye between batches.
            - A core run test: two run_batch calls on one Session against the real helper binary under test-devices,
              on files (the crates/helper/tests/binary.rs pattern).

          No new dependencies.
        acceptance_criteria:
          - "two consecutive batches run in one helper session, each re-checked on a fresh snapshot"
          - "a Plan while Planned or Running is refused as out of order"
          - "the protocol goldens and the CLI's tests are unchanged; scripts/verify (with the loop suite) is green"
        files: [crates/helper/src/session.rs, crates/helper/tests/session.rs, crates/helper/tests/binary.rs, crates/core/tests/run.rs]
        verification: ["cargo test -p blankslate-helper", "scripts/verify"]

      - key: A1
        title: "App backend — plan_batch/start_batch/cancel_*/read_history/settings commands, batch_event, permissions, bindings; mock backend batch scripts"
        type: feature
        priority: 1
        dependencies: [D1, H2]
        description: |
          The window gets the core's run, behind typed IPC, with the safety checks in Rust. The design is in
          plans/m2-desktop-app/implementation-plan.md section "A1". The spec is PRD §3.1, §5.3, §7, §9 and requirements
          stories 1-6.

          - app/src-tauri/src/wipe.rs:
            - plan_batch(by_ids, method, verify): fresh snapshot, admission, jobs::plan, plan_id. Returns per-device
              display data, large and discard_supported, plus the core's method texts and FLASH_NOTE.
            - start_batch(plan_id, answer, acks, simulate):
              - core confirm checks per device;
              - re-snapshot, refusing with "the devices changed; confirm again" if a fingerprint is gone or differs;
              - "a wipe is running" while a batch runs;
              - simulate ends with a simulated event and writes no history;
              - otherwise the Session opens lazily (once per app session, reopened if the helper died) and run_batch
                runs on a thread.
            - cancel_job, cancel_all, read_history(query).
          - batch_event, a tagged tauri-specta event: countdown, started, progress (coalesced to at most 10 Hz per
            job), finished, refused, ended{broke}, simulated.
          - app/src-tauri/src/settings.rs: Settings {theme, method, verify, reduce_motion} at
            $XDG_CONFIG_HOME/blankslate/settings.json (else ~/.config/...). Atomic writes. A corrupt file gives the
            defaults plus a notice. get_settings and set_settings.
          - build.rs AppManifest::commands and capabilities/default.json gain exactly the seven commands (invariant
            5). Regenerate app/src/ipc/bindings.ts.
          - Frontend IPC:
            - backend.ts and tauriBackend.ts gain the methods and onBatchEvent;
            - mockBackend.ts and scenarioKit.ts gain batch scripts: per-device rate and end, auth refused, history and
              settings, with setTimeout timers for Playwright's page.clock.
          - Rust unit tests of the command functions over a fake Platform and the core's scripted link: a wrong
            answer, a missing large ack, a changed fingerprint, start while running, simulate, NotAuthorised (the
            session is not kept), a helper death (the next batch reopens), and settings round trip, corrupt and
            missing.

          serde_json moves to [dependencies] in app/src-tauri; nothing else is added.
        acceptance_criteria:
          - "start_batch refuses a wrong answer, a missing large ack, a changed device set and a second batch, each under test"
          - "one Session serves two batches; NotAuthorised and a dead helper are handled as the plan says, under test"
          - "the seven commands are in build.rs and capabilities/default.json and nowhere else; bindings_are_up_to_date passes"
          - "the mock backend scripts typecheck against the bindings (bun run check); scripts/verify is green"
        files: [app/src-tauri/src/wipe.rs, app/src-tauri/src/settings.rs, app/src-tauri/src/lib.rs, app/src-tauri/build.rs, app/src-tauri/capabilities/default.json, app/src-tauri/Cargo.toml, app/src/ipc/]
        verification: ["cargo test -p blankslate-app", "cd app && bun run check", "scripts/verify"]

      - key: U1
        title: "Selection and the Erase sheet — no pre-selection, methods and flash note, large acks, typed count/suffix, 1.5 s hold with keyboard equivalent, Simulate"
        type: feature
        priority: 1
        dependencies: [A1]
        description: |
          The user sees exactly what will be erased before anything happens. The design is in
          plans/m2-desktop-app/implementation-plan.md section "U1". The spec is PRD §5.2, §5.3, §6.1, §6.3, §9.1
          Erase sheet, §9.2 and requirements story 1.

          - state/selection.svelte.ts:
            - only wipeable cards are selectable; nothing is pre-selected; there is no select-all;
            - a device that leaves, or whose fingerprint changes, is dropped with a Notice.
          - DeviceCard selection control and SelectionBar ("Erase N devices").
          - EraseSheet.svelte, a modal with a focus trap and Escape:
            - the device list;
            - MethodPicker with the core's texts and the multi-pass note; discard only when every selected device
              supports it, else one line why;
            - VerifyPicker, defaulting from Settings;
            - FLASH_NOTE;
            - per-device acks over 512 GB;
            - ConfirmInput (count, or the tag's last four);
            - HoldButton: 1.5 s, pointer or held Space/Enter, a stepped fill under reduce motion;
            - the Simulate toggle.
          - startBatch errors show in the sheet. A devices_changed that alters the planned set clears the answer and
            the hold.
          - The UI only enables the button; the core checks the answer (invariant 3).
          - e2e/erase-sheet.spec.ts:
            - no pre-selection, and blocked cards cannot be selected;
            - a wrong count, and a wrong suffix;
            - a 1.4 s hold does nothing, 1.5 s starts;
            - the large ack is required;
            - discard is hidden for a mixed batch;
            - Simulate;
            - an unplug while the sheet is open;
            - keyboard-only to the start.
          - Screenshots of the sheet (one device, three, a large device, Simulate) in both themes at 720x480 and
            960x640.

          No new dependencies (Svelte, Tailwind and lucide-svelte are already there).
        acceptance_criteria:
          - "the sheet lists every device with tag, capacity, partitions and labels; Erase needs the typed count or suffix, the large acks and a 1.5 s hold"
          - "the keyboard-only path reaches the start; a short hold and a wrong answer do nothing, under Playwright"
          - "an unplug or a changed fingerprint while the sheet is open drops the device or clears the confirmation, under Playwright"
          - "screenshots generated and viewed for every sheet state in both themes (git-ignored, not committed); scripts/verify is green"
        files: [app/src/state/selection.svelte.ts, app/src/lib/DeviceCard.svelte, app/src/lib/SelectionBar.svelte, app/src/lib/EraseSheet.svelte, app/src/lib/MethodPicker.svelte, app/src/lib/VerifyPicker.svelte, app/src/lib/ConfirmInput.svelte, app/src/lib/HoldButton.svelte, app/src/App.svelte, app/e2e/erase-sheet.spec.ts]
        verification: ["cd app && bun run check && bun run lint && bun run test:e2e", "scripts/verify"]

      - key: U3
        title: "History and Settings screens — header navigation, history search and unreadable lines, theme without flash, default method/verify, reduce motion"
        type: feature
        priority: 2
        dependencies: [A1]
        description: |
          Look back at every wipe, whichever tool did it; the app remembers preferences. The design is in
          plans/m2-desktop-app/implementation-plan.md section "U3". The spec is PRD §7, §9.1 History and Settings,
          §9.2 and requirements stories 4-5.

          - screen.svelte.ts gains "history" and "settings". A header nav, as a keyboard-operable tab list.
          - HistoryScreen.svelte:
            - rows newest first: tag, method, verify mode and result, start and end, duration, bytes, bad ranges,
              outcome;
            - search by tag or serial through the core's matches;
            - an empty state, and an "N lines could not be read" notice;
            - refreshes on show and on ended.
          - SettingsScreen.svelte:
            - theme System/Light/Dark (data-theme on <html>; System follows the media query live);
            - default method and verify;
            - reduce motion (motion.ts honours the setting or the system; data-reduce-motion gates transitions in
              tokens.css);
            - the large-device paragraph, with no control;
            - saved on change; the corrupt-file notice shown once.
          - main.ts awaits getSettings before the first paint, so the theme does not flash.
          - e2e/history.spec.ts and e2e/settings.spec.ts:
            - history: empty, 50 records, search by tag and by serial, unreadable lines;
            - theme incl. System with an emulated prefers-color-scheme;
            - defaults reaching the Erase sheet (once U1 has landed; otherwise asserted through the settings
              round-trip and noted);
            - reduce motion stops transitions;
            - persistence across reload.
          - Screenshots in both themes at both sizes.

          No new dependencies. App.svelte is shared with U1 and U2; resolve its header/nav merge mechanically.
        acceptance_criteria:
          - "History lists CLI-written records from the mock's history with search and the unreadable-lines notice, under Playwright"
          - "theme, default method/verify and reduce motion persist across reload and apply without a flash, under Playwright"
          - "no setting weakens a guard; the large-device paragraph has no control"
          - "screenshots generated and viewed in both themes (git-ignored, not committed); scripts/verify is green"
        files: [app/src/state/screen.svelte.ts, app/src/App.svelte, app/src/main.ts, app/src/lib/HistoryScreen.svelte, app/src/lib/SettingsScreen.svelte, app/src/lib/motion.ts, app/src/styles/tokens.css, app/e2e/history.spec.ts, app/e2e/settings.spec.ts]
        verification: ["cd app && bun run check && bun run lint && bun run test:e2e", "scripts/verify"]

      - key: U2
        title: "Grace, live progress and Done — countdown with cancel, rings/phase/sparkline/ETA, batch bar, every outcome, partially erased, Wipe again"
        type: feature
        priority: 1
        dependencies: [U1]
        description: |
          Watch every stick erase side by side; stopping one never touches the others. The design is in
          plans/m2-desktop-app/implementation-plan.md section "U2". The spec is PRD §1.1 pillar 3, §3.4, §5.3 grace,
          §5.4, §6.2, §9.1 Progress and Done, §9.2 and requirements stories 2-3.

          - state/batch.svelte.ts reduces batch_event into per-device idle, countdown, running or done.
          - Countdown: a 5 s banner with Cancel all, and Cancel per card.
          - Running card:
            - ProgressRing (Tween, direct under reduce motion);
            - phase;
            - Sparkline (≤ 120 points, 30 s);
            - ETA;
            - Cancel.
          - BatchBar.svelte for the batch.
          - Done card:
            - every outcome, worded as Outcome::text() from the core;
            - bad ranges;
            - "partially erased" on cancelled, failed, removed and unresponsive;
            - the refusal reason, and the fingerprint_differs text asking to select again;
            - Wipe again;
            - a completion glow (none under reduce motion).
          - While a batch runs, other wipeable cards are not selectable ("A wipe is running"); hotplug keeps working.
          - ended{broke: not_authorised} gives a Notice ("Authorisation was refused; nothing was written").
          - e2e/progress.spec.ts and e2e/done.spec.ts with page.clock:
            - 8 and 16 in parallel;
            - cancel one in the countdown and one mid-wipe;
            - a removal mid-wipe;
            - a failure, bad ranges and a failed verify;
            - a stale-fingerprint refusal;
            - auth refused;
            - reduce motion;
            - keyboard-only from selection to Done;
            - ≥ 4 DOM updates per second at a 4 Hz mock.
          - bs-a5er: while a batch is in countdown or running, closing the window asks first (Keep wiping, the
            default and Escape; Close and cancel runs A1's shutdown). No batch: it closes at once. Any permission
            this needs is the narrowest one, named in the report (invariant 5). Playwright covers both choices.
          - Screenshots of the countdown, running, every Done outcome and the close dialog, in both themes at both
            sizes (git-ignored, viewed, not committed).

          No new dependencies.
        acceptance_criteria:
          - "8 and 16 parallel wipes run to Done; cancelling or removing one leaves the others completing, under Playwright"
          - "every outcome in the requirements' set renders with its text, and partially erased where it applies"
          - "a keyboard-only run reaches Done; reduce motion stops every animation"
          - "closing the window during a batch asks first: Keep wiping stays, Close and cancel runs the shutdown; with no batch it closes at once (bs-a5er)"
          - "screenshots generated and viewed for countdown, running, every outcome and the close dialog in both themes (git-ignored, not committed); scripts/verify is green"
        files: [app/src/state/batch.svelte.ts, app/src/lib/DeviceCard.svelte, app/src/lib/ProgressRing.svelte, app/src/lib/Sparkline.svelte, app/src/lib/BatchBar.svelte, app/src/App.svelte, app/e2e/progress.spec.ts, app/e2e/done.spec.ts]
        verification: ["cd app && bun run check && bun run lint && bun run test:e2e", "scripts/verify"]

      - key: X
        title: "M2 exit review on real devices — CLI and app through pkexec, pull mid-wipe (bs-ranv), card swap (bs-szur), §3.4 figures, operator sign-off"
        type: task
        priority: 1
        dependencies: [U2, U3, P1]
        description: |
          Close M2 on real hardware. The design is in plans/m2-desktop-app/implementation-plan.md section "X". The spec
          is PRD §3.4, §12 row M2 and requirements story 9. The mayor drives it with the operator; the operator does
          every step that needs hands or root. Do not sling this to a worker.

          1. The operator passes the USB hub or readers through from the KVM host; lsblk shows the sticks as usb.
          2. The mayor builds the release recipe at main's tip and names the helper sha256. The operator runs
             sudo scripts/host/install-helper install <path>.
          3. CLI at the console: 3 or more real sticks, Zero with full verify, through pkexec; history and exit 0.
             Random on at least one.
          4. bs-ranv: pull one stick mid-pass in a run of 3 or more. It must be removed (history, exit 1) while the
             others complete.
          5. bs-szur: diskseq before and after a card swap and a stick replug. Then confirm, swap and start: is it
             refused (fingerprint_differs)? If not, file a follow-up on PRD §4.2's card-reader case.
          6. The app at the console, release build:
             - plug in, and Unmount;
             - select 3 or more, confirm and wipe in parallel;
             - cancel one;
             - Done;
             - History shows the CLI and app wipes;
             - Settings;
             - one authorisation covers two batches more than 5 minutes apart.
             If no polkit agent runs in the session, record it and have the operator install one.
          7. §3.4, recorded and not asserted:
             - throughput against dd if=/dev/zero bs=4M oflag=direct on the same stick;
             - start to list, and hotplug to card, from the app timing log (BLANKSLATE_TIMING=1, bs-fuf3);
             - app CPU (pidstat);
             - helper RSS per device.
          8. The operator signs off the look on the real window. Requested changes become beads before close, or are
             deferred to M3 by the operator.
          9. Write plans/m2-desktop-app/exit-review.md and the bead notes, story by story. Mark M2 done in PRD §12.
             Close bs-ranv and bs-szur with their results.
        acceptance_criteria:
          - "exit-review.md records stories 1-9 with evidence, the bs-ranv and bs-szur results and the §3.4 figures"
          - "real sticks wiped in parallel with full verify from both the CLI and the app through pkexec and the installed helper"
          - "the operator's sign-off on the look is recorded with its date; PRD §12 marks M2 done"
        files: [plans/m2-desktop-app/exit-review.md, blankslate_prd.md]
        verification: ["scripts/verify at the reviewed commit"]
```

## Created Beads

| Key | Kind | Bead ID | Title |
|---|---|---|---|
| M2 | convoy | bs-ukzy | M2 — The desktop app: erase sheet, live parallel progress, done, history, settings; real sticks from the CLI and the app |
| D1 | bead | bs-jhxy | Run driver into the core — Session/run_batch/Sink, per-job cancel, confirm checks and texts; CLI renders it with unchanged output |
| H1 | bead | bs-980h | Helper identity gaps — BLKGETDISKSEQ re-check on the opened device (bs-3yph), APPIMAGE from the caller's environ (bs-jbsa), Discard gate (bs-gntl) |
| P1 | bead | bs-t70y | scripts/host/install-helper (install, uninstall, check; refuses test-devices builds) and the release build recipe |
| H2 | bead | bs-5uxc | Helper serves several batches in one session — Done back to Idle, fresh snapshot per Plan, still one batch at a time |
| A1 | bead | bs-16ge | App backend — plan_batch/start_batch/cancel_*/read_history/settings commands, batch_event, permissions, bindings; mock backend batch scripts |
| U1 | bead | bs-8umg | Selection and the Erase sheet — no pre-selection, methods and flash note, large acks, typed count/suffix, 1.5 s hold with keyboard equivalent, Simulate |
| U3 | bead | bs-9ixu | History and Settings screens — header navigation, history search and unreadable lines, theme without flash, default method/verify, reduce motion |
| U2 | bead | bs-ytyo | Grace, live progress and Done — countdown with cancel, rings/phase/sparkline/ETA, batch bar, every outcome, partially erased, Wipe again, confirm before closing (bs-a5er) |
| X | bead | bs-i6ln | M2 exit review on real devices — CLI and app through pkexec, pull mid-wipe (bs-ranv), card swap (bs-szur), §3.4 figures, operator sign-off |
