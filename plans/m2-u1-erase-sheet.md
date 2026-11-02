# Plan: bs-8umg — M2 U1: selection and the Erase sheet (PRD §5.2, §5.3, §6.1, §6.3, §9.1, §9.2; story 1)

The design is in `plans/m2-desktop-app/implementation-plan.md`, section "U1". This file records only what that
design leaves open, the decisions, and the progress checklist.

## Starting point (main 48c0b02)

- `ipc/backend.ts` already has `planBatch`, `startBatch`, `cancelJob`, `cancelAll`, `readHistory`, `getSettings`,
  `setSettings` and `onBatchEvent`, with types in `bindings.ts` (`BatchPlan`, `PlannedDevice`, `MethodText`,
  `LargeAck`, `PlanError`, `StartError`). The mock backend has batch scripts. No new Rust, no new dependencies.
- `App.svelte` owns the device list in local `state`; `DeviceCard.svelte` takes `{ entry }` and uses the `backend`
  context. U3 also edits `App.svelte` and the header: keep edits there to a few lines and rebase carefully.

## Decisions

1. **Selection store** `state/selection.svelte.ts`: a `SvelteMap<key, Fingerprint snapshot>` keyed by the device's
   by-id (else sysfs path). API: `toggle(entry)`, `has(key)`, `clear()`, `reconcile(list)`. `toggle` refuses anything
   whose verdict is not `wipeable`. `reconcile` is called from `App.svelte` on each ok `devices_changed`/list: it
   drops a key that is gone or whose fingerprint differs (deep compare of the fingerprint object) and returns the
   dropped tags, which `App.svelte` shows as a `Notice` ("<tag> was unplugged and removed from the selection" / "...
   changed and was removed"). No select-all, nothing initially selected.
2. **Over-512 GB devices** are a `Blocked` verdict with `large_needs_ack` in the core's classification. Whether such
   a card is selectable is the core's call; the UI makes a card selectable when the verdict is `wipeable`, or
   `blocked` with only `large_needs_ack` blocks (the ack is collected in the sheet). I will check the exact shape in
   `display.ts`/`classify` before coding; if the core says otherwise, the core wins (invariant 3).
3. **Sheet owns the plan.** `EraseSheet` calls `planBatch(ids, method, verify)` on open and when the method or verify
   changes; the returned `plan_id` is the only one passed to `startBatch`. Stale plans are never reused. `PlanError`
   is shown in the sheet by `detail.message`; branch on `detail.kind` only (`not_connected`/`not_wipeable` drop that
   device from the selection and re-plan).
4. **Set changes while open.** The sheet compares the selection's by-id set and fingerprints with the plan's devices;
   on any difference it clears the typed answer, the acks and the hold, shows the reason, and re-plans if devices
   remain, else closes.
5. **Confirm text** comes from the plan (count) and the device tag (`suffix` = last four characters). The UI builds
   the prompt only; it never compares the answer: the Erase button is enabled when the input is non-empty, all
   large acks are ticked and a plan exists, and the core's `StartError` is what rejects a wrong answer. (A local
   equality check would be the UI deciding; the spec text says "the UI only enables the button".) To make
   "a wrong count keeps Erase disabled" testable, the enable rule uses the same length/shape the prompt asks for
   (count digits, or four characters); the core's check remains the authority.
6. **HoldButton**: pointer down starts a timer (1500 ms via `setTimeout`, so `page.clock` drives it); up, leave and
   cancel reset. Held Space/Enter does the same (ignore key repeat, reset on keyup/blur). The fill is a CSS
   transform transition of 1.5 s, or 5-6 discrete steps under reduce motion (`motion.ts`). `aria-describedby`
   explains the keyboard hold. On completion it calls `onhold` once.
7. **Simulate**: a toggle in the sheet; when on, the title/button read "Simulate", and `startBatch(..., simulate=true)`
   resolves; the sheet closes and shows a "Simulated, no device was opened" status when the `simulated` event
   arrives (a small page-level notice; U2 will own the batch state).
8. **Focus/modal**: `role="dialog"` `aria-modal`, focus trap by Tab wrap, Escape closes (and cancels any hold),
   focus returns to the "Erase N devices" button. The rest of the page gets `inert`.
9. **Settings default**: VerifyPicker defaults from `getSettings()` (`verify`, else null = the method's default);
   MethodPicker defaults to the settings' `method`.
10. **Screenshots** via a Playwright spec project script that writes to `app/screenshots/` (same mechanism as the
    existing Devices screenshots): one device, three, a large device, Simulate; light/dark; 720x480 and 960x640 = 16.

## Files

New: `state/selection.svelte.ts`, `lib/SelectionBar.svelte`, `lib/EraseSheet.svelte`, `lib/MethodPicker.svelte`,
`lib/VerifyPicker.svelte`, `lib/ConfirmInput.svelte`, `lib/HoldButton.svelte`, `e2e/erase-sheet.spec.ts`,
`app/screenshots/erase-sheet-*.png`. Changed: `lib/DeviceCard.svelte`, `lib/DeviceGrid.svelte` (pass-through),
`App.svelte` (reconcile call, bar, sheet mount), scenarios in `ipc/scenarios/` if a one/three/large/mixed
scenario is missing.

## Risks

- Merge with U3 in `App.svelte`/header: keep the diff to imports, one `$effect` hook and two components.
- Hold timing under Playwright: use `page.clock` with `fastForward`/`runFor` for 1400 vs 1500 ms; hold via
  `mouse.down`/`keyboard.down`.
- Selection keyed on by-id: a device without one falls back to sysfs path; test with a mock that has none.

## Testing

`cd app && bun run check && bun run lint && bun run test:e2e`, then `scripts/verify` (detached, setsid nohup, log).
Spec cases: as listed in the bead (no pre-selection and blocked inert; wrong count; wrong suffix; 1.4 s vs 1.5 s;
large ack required; discard hidden when mixed; Simulate; unplug while open; keyboard-only start; a fingerprint
change clears the confirmation).

## Progress

- [ ] selection store and reconcile with Notice for dropped devices
- [ ] DeviceCard selection control; SelectionBar; App.svelte wiring
- [ ] MethodPicker, VerifyPicker (settings defaults, discard rule, multi-pass note)
- [ ] ConfirmInput and large acks
- [ ] HoldButton (pointer, keyboard, reduce-motion steps)
- [ ] EraseSheet (modal, focus trap, Escape, FLASH_NOTE, Simulate, startBatch errors, set-change clearing)
- [ ] mock scenarios needed by the spec
- [ ] e2e/erase-sheet.spec.ts
- [ ] screenshots (4 states x 2 themes x 2 sizes)
- [ ] scripts/verify green; rebase and land
