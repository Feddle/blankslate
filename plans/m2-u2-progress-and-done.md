# Plan: M2 U2 — grace, live progress and Done (bs-ytyo; PRD §1.1 pillar 3, §3.4, §5.3, §5.4, §6.2, §9.1, §9.2)

Work bead: bs-ytyo. Branch `flow/bs-ytyo`, worktree `worktrees/bs-ytyo`, from main `7cfe6e4`.
Includes bs-a5er (confirm before closing during a batch; operator 2026-11-03).

The design is `plans/m2-desktop-app/implementation-plan.md`, section "U2". This file restates none of it. It records
what that section leaves open, the decisions made, and the Progress checklist.

## What the code gives us (checked against main)

- `batch_event` (A1) already carries `countdown`, `grace_over`, `grace_cancelled`, `started`, `progress`, `finished`,
  `refused`, `cancel_requested`, `job_cancel_requested`, `notice`, `ended{batch_id, broke}`, `simulated`. The mock
  (`ipc/mockBatch.ts`) replays scripts through `setTimeout`, so `page.clock` drives it.
- Events carry `job_id`, not a device. The mapping comes from the plan: `BatchPlan.devices[].job_id` + `device`.
  `startBatch` resolves with `batch_id`, which `cancelJob(batchId, jobId)` and `cancelAll(batchId)` take.
- `App.svelte` already subscribes to `onBatchEvent` only for `simulated`; `EraseSheet` calls `onstarted` after
  `startBatch`, and `selection.clear()` runs then. `Outcome::text()` words live in the core (`history.rs`); the
  bindings export only the enum, so the UI needs the words from the core (see decision 2).
- `selection.svelte.ts` `isSelectable` is the card's single gate (invariant 3); `reduce motion` is `motion.ts`
  `prefersReducedMotion()`.

## Decisions

1. **`state/batch.svelte.ts`** is a class like `Selection`. `begin(batchId, plan.devices)` is called by the sheet's
   `onstarted` (before the sheet closes), registering `jobId -> deviceKey` and setting every device to `countdown`
   (or `running` at once if the mock/core sends no countdown, graceSecs 0). `apply(event)` reduces events:
   - per device: `idle | countdown | running{phase, done, total, speed points, eta} | done{outcome, reason, verify,
     bad_ranges, bytes_written, refusal?}`;
   - batch: `batchId`, `phase: none|countdown|running`, `secondsLeft`, totals for the BatchBar (bytes done, bytes total,
     jobs done / jobs), `endedBroke`.
   - `grace_cancelled` ends the batch with every device `done{cancelled, nothing written}` (core words; not "partially
     erased", since nothing was written — "partially erased" applies when `started` was seen).
   - `refused` stores the reason on the job; the `finished` that follows (refused_by_helper / refused_before_helper)
     turns it into the Done card. A `fingerprint_differs` reason is recognised by the core's typed refusal, not by
     matching prose (see decision 3).
   - `ended`: batch phase back to none; devices stay `done` until Wipe again. `broke: not_authorised` -> Notice
     "Authorisation was refused; nothing was written." and the devices return to idle (not done). `helper_failed` ->
     a Notice with the core's `notice` text if any; unfinished jobs stay as the core reported them.
   - Sparkline samples: appended on each `progress` with `speed_bps`, trimmed to the last 30 s of event time and
     downsampled so there are ≤ 120 points. Time comes from `performance.now()`/`Date.now()` (both are faked by
     `page.clock`), never `setInterval`.
2. **Outcome words.** The UI must say what `Outcome::text()` says (acceptance: "worded as Outcome::text() from the
   core"). Check how A1 exposes it: if the bindings do not carry the texts, add them to the existing `plan_batch`
   answer (`BatchPlan` already ships `methods` and `flash_note` the same way) as `outcomes: Vec<OutcomeText>`, so no
   hand-copied table and no new command. Mock copies them like it copies `METHODS`. The Rust side is a one-line
   iterator over the enum plus a bindings regeneration. If A1 already exports them, use that and skip this.
3. **Stale fingerprint refusal.** The text "This device changed since you confirmed it. Select it again to confirm."
   is shown when the finished/refused record is a `fingerprint_differs` refusal. If the event carries only a prose
   `reason`, that cannot be told from other refusals without matching text, which invariant 3 forbids. Resolve by
   checking `bindings.ts` for a typed field on `refused`; if absent, add `kind: Option<RefusalKind>` (or reuse
   `Refusal`) to `BatchEvent::Refused` in `app/src-tauri/src/wipe.rs`, with a Rust test and regenerated bindings
   (`BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app bindings_are_up_to_date`), and the mock to match.
   This is inside A1's event, not a new command or permission. If the type already exists, nothing to do.
4. **Cards.** `DeviceCard.svelte` gains the three states (countdown, running, done) rendered from
   `batch.stateOf(key)`. The idle card keeps its current body. New components, all dumb and prop-driven:
   `ProgressRing.svelte` (SVG circle; `Tween` from `svelte/motion`, duration `motionMs(250)` so reduce motion sets it
   directly), `Sparkline.svelte` (SVG polyline, `aria-hidden`, with a text speed beside it), `BatchBar.svelte`
   (a `role="progressbar"` with `aria-valuenow`, jobs done of total, *Cancel all* when running).
   The countdown banner is part of `BatchBar` (a `role="status"`, `aria-live="polite"`, not announced every second:
   announce the start and the final seconds only, to keep screen readers quiet; the visible number updates every
   second).
   ETA formatting and byte/speed formatting go into `display.ts` (pure, unit-tested via e2e text assertions as
   elsewhere in this app).
5. **Selection lock.** While `batch.active` (countdown or running), `isSelectable` stays the verdict gate, but the
   card control is disabled with the line "A wipe is running" (new helper `selectionLocked()`), and `SelectionBar`
   hides *Erase*. Hotplug still works: `devices_changed` keeps updating the list. A removed device that is part of
   the batch stays visible as its card (it is keyed by the job, not only by the list) until the batch ends; if it
   vanishes from the list mid-wipe the card shows `removed` from the core's `finished`, not from the list.
   Note: `DeviceGrid` today renders list entries only, so a vanished mid-wipe card needs a `batch`-held snapshot of
   the entry, taken at `begin`. That snapshot is the only copy; it is dropped on Wipe again.
6. **Wipe again** clears that card's done state in `batch` and returns it to `idle`; the selection is not
   re-ticked (no pre-selection). A `fingerprint_differs` card says to select again, and Wipe again is the same button.
7. **Completion glow** is a CSS class on the ring for 600 ms, set on `completed`/`completed_bad_ranges`; it is not
   added under reduce motion (checked by `prefersReducedMotion()` at the time, and the global `data-reduce-motion`
   attribute already zeroes the `--dur-*` tokens, so the animation also uses a token).
8. **Closing the window (bs-a5er).** The decision of whether a batch is active is the core's/Rust's, not the
   window's (invariant 3), so the intercept is in Rust:
   - `app/src-tauri/src/lib.rs`: `on_window_event` for `WindowEvent::CloseRequested`. If `Wipe` reports a batch in
     countdown or running (a new `Wipe::is_busy()` reading the existing `running` flag), call `api.prevent_close()`
     and emit a `close_requested` event (a new unit `Event` in `wipe.rs`, bindings regenerated; Rust-to-JS emits need
     no permission). Otherwise the window closes at once and the existing `RunEvent::ExitRequested` shutdown runs as
     today.
   - The dialog's *Close and cancel* needs a way to say "now close". Candidates: (a) a new app command
     `confirm_close` -> permission `allow-confirm-close`; (b) `core:window:allow-destroy` and JS `destroy()`.
     **Choice: (a)**, the narrowest: it is one app-defined permission that can do only what the app defined (set a
     flag and close the window, so `shutdown` runs: cancel, settle up to 15 s, record), where (b) hands the page
     the ability to destroy windows without the shutdown. `build.rs` `AppManifest::commands` and
     `capabilities/default.json` gain `confirm_close`; the capability description and `docs/invariants.md`
     invariant 5 and the "seven commands" note in the M2 plan are updated to eight. This is the one permission
     added; it is named in the report.
   - *Keep wiping* (default focus, and Escape) just dismisses the dialog; the close was already prevented.
   - Dialog: modal `role="alertdialog"` with the same focus trap as the sheet (reuse `EraseSheet`'s trap, or extract
     it into `lib/focusTrap.ts` if it is inline). Text: closing cancels the wipe and leaves the devices partially
     erased.
   - Mock: `mockBackend` gets `closeRequested(cb)` via `onCloseRequested`, driven from Playwright through
     `window.__blankslateMock.requestClose()`, and `confirmClose()` records a call visible to the test
     (`window.__blankslateMock.closed`). With no batch the mock's `requestClose` reports "closed at once" without
     emitting the event, matching Rust's behaviour.
   - Rust tests: `is_busy` is false idle / true in countdown and running (existing scripted-link tests), and
     `confirm_close` while busy runs `shutdown` and marks closed.
9. **No new dependencies.** `Tween` is in Svelte 5; icons from the existing `lucide-svelte`.

## Files

New: `app/src/state/batch.svelte.ts`, `app/src/lib/{ProgressRing,Sparkline,BatchBar,CloseDialog}.svelte`,
`app/e2e/{progress,done}.spec.ts`.
Changed: `app/src/lib/DeviceCard.svelte`, `DeviceGrid.svelte`, `SelectionBar.svelte`, `display.ts`,
`app/src/App.svelte`, `app/src/lib/EraseSheet.svelte` (hand the plan to `batch.begin`), `app/src/state/selection.svelte.ts`
(lock), `app/src/ipc/{backend,tauriBackend,mockBackend,mockBatch,scenarioKit}.ts`, `app/src/ipc/bindings.ts`
(regenerated), `app/src-tauri/src/{lib,wipe}.rs`, `app/src-tauri/build.rs`, `app/src-tauri/capabilities/default.json`,
`docs/invariants.md`, plus scenarios for 8 and 16 devices (`batch-eight.ts`, `batch-sixteen.ts`) and for each Done
outcome if the existing `batch-*` scenarios do not cover it.

## Risks

- **A1's mock may not cover every outcome** (bad ranges, verify failed, removed mid-wipe, unresponsive, stale
  fingerprint): `DeviceEnd` already lists them; `refused` as stale fingerprint depends on decision 3.
- **16 cards at 4 Hz** each re-render: keep per-device state in a `SvelteMap` keyed by device so only the affected
  card updates; the ≥ 4 DOM updates/s check runs on one card of a 4 Hz mock, and a timing check of the 16-device run
  prints the load average beside any figure.
- **Close intercept ordering:** `CloseRequested` fires before `ExitRequested`. After `confirm_close` the window must
  close without a second prompt: `confirm_close` sets a `closing` flag that the handler honours.
- **A card for a device that vanished** (decision 5) is new state; dropping it on Wipe again and at the next batch
  `begin` avoids leaks.
- Playwright run time: 16-device specs use `page.clock.runFor`, no real waits.

## Testing

Per the M2 plan "Testing": `e2e/progress.spec.ts` (8 and 16 parallel to Done; cancel one in countdown and one
mid-wipe; removal mid-wipe; ≥ 4 DOM updates per second at 4 Hz; reduce motion has no animation; keyboard-only from
selection to Done) and `e2e/done.spec.ts` (every outcome with its core text; "partially erased" on cancelled,
failed, removed, unresponsive and not on completed; bad ranges; failed verify; stale-fingerprint text; auth refused
Notice; Wipe again; close dialog both choices and no-batch immediate close). Rust: `is_busy`, `confirm_close`,
the typed refusal if added, `bindings_are_up_to_date`. Screenshots (git-ignored, generated and viewed, never
committed): countdown, running, every Done outcome, the close dialog; both themes, 720x480 and 960x640.
`scripts/verify` green is the bar; run it detached (`setsid nohup`, log) per decision 0010.

## Progress

- [x] 1. Check bindings for outcome texts and a typed refusal on `refused` (decisions 2, 3); add them in `wipe.rs`
      if missing, regenerate bindings, extend the mock
- [x] 2. `state/batch.svelte.ts`: reducer, job map, sparkline samples, totals, not_authorised handling
- [x] 3. `ProgressRing`, `Sparkline`, `BatchBar` (with the countdown banner and Cancel all) and `display.ts` formatters
- [x] 4. `DeviceCard`: countdown, running and Done states, partially erased, bad ranges, refusal texts, Wipe again,
      completion glow; vanished-device snapshot in `DeviceGrid`
- [x] 5. Selection lock ("A wipe is running"), `SelectionBar`, `EraseSheet` -> `batch.begin`, `App.svelte` wiring and
      the `not_authorised` Notice
- [x] 6. Close guard: Rust `is_busy`, `on_window_event`, `close_requested` event, `confirm_close` command and
      permission, invariants doc; `CloseDialog.svelte`; mock `requestClose`; Rust tests
- [x] 7. Scenarios for 8 and 16 devices and any missing outcome
- [x] 8. `e2e/progress.spec.ts`
- [x] 9. `e2e/done.spec.ts` (including both close choices)
- [x] 10. Screenshots generated and viewed (countdown, running, every outcome, close dialog; both themes and sizes)
- [x] 11. `scripts/verify` green (detached); report its result, wall time and load average, and the one permission
      added
