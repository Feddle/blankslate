# Plan: M2 U3 — History and Settings screens (bs-9ixu)

Feature: header navigation, the History screen (search, unreadable-lines notice), the Settings screen (theme, default
method/verify, reduce motion, large-device paragraph), settings loaded before first paint, Playwright specs and
screenshots. PRD §7, §9.1 History and Settings, §9.2; requirements stories 4-5.

The design is `plans/m2-desktop-app/implementation-plan.md` section "U3". It is not restated here. This file records
what that design leaves open, and the Progress checklist. A1 (bs-16ge) has landed: `readHistory`, `getSettings`,
`setSettings`, `onBatchEvent` and the mock's history/settings exist in `app/src/ipc/`.

## Decisions

1. **Nav.** `Screen = "devices" | "history" | "settings"`. The header gets a `<nav>` with `role="tablist"`, three
   `role="tab"` buttons (`aria-selected`, roving `tabindex`, Left/Right/Home/End move and activate), and the screens
   sit in `role="tabpanel"` regions. The Devices markup in `App.svelte` moves unchanged into the `devices` branch, so
   the U1/U2 merge stays mechanical. Only the header block and the screen switch are edited.
2. **Screens stay mounted-on-demand.** History and Settings are mounted when shown. History reloads in an `$effect`
   on mount (that is "refresh on show") and subscribes to `onBatchEvent`, reloading on `ended`. The Devices screen's
   own subscription lives in `App.svelte` and is not touched.
3. **History rows.** Newest first as `readHistory` returns them; the UI does not sort or filter. Search is a text
   box, debounced by 200 ms through `setTimeout` (so `page.clock` drives it), passed verbatim to `readHistory`; the
   core's `matches` decides (invariant 3). A stale response (older query) is dropped by a request counter. Columns:
   tag, method, verify mode and result, start, end, duration (derived from the two timestamps), bytes, bad ranges
   (count; the ranges in a `title`/expandable detail), outcome (+ reason). Outcome is text plus the existing
   ok/warn/grey token pair, never colour alone. No `--destructive` use (reserved).
   Timestamps render in the viewer's locale, with the ISO string in `title`. Narrow width (720x480): rows become
   stacked cards via a Tailwind breakpoint, not a horizontally scrolling table.
4. **States.** Loading, error (Notice kind error), empty with no query ("No wipes recorded yet"), empty with a query
   ("Nothing matches"), and `skipped > 0` shows "N line(s) could not be read" (singular/plural) as a Notice.
5. **Settings screen.** Radio groups (native `input type=radio` in a `fieldset`/`legend`) for theme, method and
   verify; a checkbox for reduce motion. Verify has "Method default" (`null`) plus the core's modes from the
   `Verify` binding type. Every change calls `setSettings` immediately with the whole object. A failed save shows an
   error Notice and reverts the control to the last saved value. The large-device paragraph (512 GB, 4 TB) is plain
   text with no control; its numbers are taken from the existing large-device text if A1's plan texts expose them,
   otherwise written as fixed prose citing PRD §6.3 (the UI renders, it does not decide, so no threshold logic).
   The corrupt-file `notice` is shown once per app session: `main.ts` keeps it in the settings state and the
   Settings screen shows it with a dismiss button; dismissal and the first display clear it (module state, not
   storage).
6. **Settings state.** New `state/settings.svelte.ts`: `settings` (`$state`), `load(backend)`, `save(patch)`,
   `notice`. Also the single place that applies settings to the document:
   `data-theme` on `<html>` is set for Light/Dark and removed for System (tokens.css already honours the media
   query when the attribute is absent, so System follows it live with no JS listener); `data-reduce-motion="true"`
   is set or removed.
7. **No flash.** `main.ts` becomes async: `await backend.getSettings()` (caught: on failure use defaults and keep a
   notice), apply to `<html>`, then `mount`. `index.html` keeps the page background from tokens so the pre-mount
   frame is neutral. Nothing else awaits before mount.
8. **Reduce motion.** `motion.ts`: `prefersReducedMotion()` returns true if `settings.reduce_motion` or the media
   query matches (read per call, as now). `tokens.css` adds a second block
   `:root[data-reduce-motion="true"] { --dur-*: 0ms }` next to the media-query block. The existing `reducedMotion`
   e2e tests must keep passing.
9. **Defaults reach the Erase sheet.** U1 (bs-8umg) has not landed on main. This bead only guarantees the stored
   values round-trip through the mock (`getSettings` after reload) and asserts that in `settings.spec.ts`; the test
   that the sheet preselects them is left to U1 / a note in the commit and the report. If U1 is on main when this
   bead is implemented, add the sheet assertion.
10. **Mock persistence across reload.** The mock's `stored` settings are in-memory, so reload loses them. Change
    `mockBackend.ts` to also write settings to `sessionStorage` (key `blankslate.mock.settings`, try/catch, per
    page tab, so each Playwright test starts clean) and read them in preference to the scenario's. This is mock-only
    code; the real backend persists in the core's `settings.json`. History is untouched (the mock's history is
    per scenario).
11. **Scenarios.** Add `history-50` (50 records alternating methods/outcomes, a mix of tags and serials), `history-empty`
    and `history-unreadable` (a few records, `historySkipped: 3`) and `settings-corrupt` (`settingsNotice`), built
    with `scenarioKit` helpers (`historyRecord`, `settings`). Add them to the scenario registry. Reuse existing
    scenarios where they already fit (check `batch-two-sticks` history).
12. **Dependencies.** None. Icons only from `lucide-svelte` if the nav wants them (already present); text labels are
    required regardless.

## Files

- `app/src/state/screen.svelte.ts`, new `app/src/state/settings.svelte.ts`
- `app/src/App.svelte` (header + switch only), `app/src/main.ts`
- new `app/src/lib/HistoryScreen.svelte`, `SettingsScreen.svelte`, `TabNav.svelte`, `HistoryRow.svelte` if the row
  grows past ~60 lines
- `app/src/lib/motion.ts`, `app/src/styles/tokens.css`
- `app/src/ipc/mockBackend.ts`, `app/src/ipc/scenarios/*` (new scenarios, registry)
- new `app/e2e/history.spec.ts`, `app/e2e/settings.spec.ts`; `app/e2e/tokens.spec.ts` only if the new reduce-motion
  block needs the dark-twin check extended
- `app/screenshots/` (History and Settings, both themes, 720x480 and 960x640)

No Rust change is planned. If one turns out to be needed (e.g. `HistoryPage` lacks a field the row needs), stop and
file an m2 bead rather than widening this one.

## Risks

- **`App.svelte` conflicts with U1/U2.** Keep edits to the header and the screen switch; rebase before landing and
  resolve mechanically.
- **Flash.** Awaiting `getSettings` delays first paint by one IPC round trip. Acceptable; the e2e checks
  `data-theme` is set before the first `#app` content exists.
- **Time-dependent output.** Durations and timestamps come from fixed record data, so screenshots are stable; the
  duration formatter is a pure function with a unit-style assertion in the e2e.
- **Contrast.** New surfaces use existing tokens only; `tokens.spec.ts` stays the contrast guard.

## Testing

- `e2e/history.spec.ts`: empty state; 50 records newest first (count, first/last row); search by tag suffix and by
  serial (debounce driven with `page.clock`), a no-match state; unreadable-lines notice with the right count;
  refresh on show (a record added by the mock between visits appears) and on `ended`; keyboard: arrow keys move
  between tabs.
- `e2e/settings.spec.ts`: theme Light/Dark set `data-theme`; System removes it and follows an emulated
  `prefers-color-scheme` change live; default method/verify save and survive `page.reload()`; reduce motion sets
  `data-reduce-motion`, zeroes `--dur-*` and `motionMs`; no flash (attribute present at `DOMContentLoaded`/before
  mount); the large-device paragraph is present and the screen contains no control for it; the corrupt-file notice
  shows once; a failed save reverts and shows an error.
- Screenshots in both themes at both sizes for History (50 records, unreadable notice) and Settings.
- Gate: `cd app && bun run check && bun run lint && bun run test:e2e`, then `scripts/verify` (detached with
  `setsid nohup`, with a log; report its result, wall time, and the 1-minute load average beside it).

## Progress

- [x] Screen state and `TabNav` (keyboard-operable tab list), wired into the `App.svelte` header and switch
- [x] `state/settings.svelte.ts` (load, save with revert, apply to `<html>`) and async `main.ts` (no flash)
- [x] `motion.ts` honours the setting; `tokens.css` `data-reduce-motion` block
- [x] Mock: settings kept in `sessionStorage`; new history/settings scenarios registered
- [x] `HistoryScreen.svelte` (rows, search, empty, unreadable notice, refresh on show and `ended`)
- [x] `SettingsScreen.svelte` (theme, method, verify, reduce motion, large-device paragraph, corrupt notice)
- [x] `e2e/history.spec.ts`
- [x] `e2e/settings.spec.ts`
- [x] Screenshots, both themes, both sizes
- [x] `bun run check`, `lint`, `test:e2e` green; `scripts/verify` green (result, wall time, load average recorded)
- [ ] Rebase onto origin/main (U1/U2 `App.svelte` merge), re-verify if the rebase brought commits, push to main

## Notes from implementation

- `app/screenshots/` is gitignored (as for M0/M1); the screenshots are written by the specs, not committed.
- The JS side of reduce motion (`motionMs`) has no e2e: `motion.ts` imports `.svelte.ts` state, which Playwright's
  node side cannot load, and the built bundle exposes no module. The CSS side and the `data-reduce-motion` attribute are
  tested.
- `getBackend()` is now memoised (main.ts and App share one mock).
- The Rebase/land item is the land step's (the bead says not to push).
