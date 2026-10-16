# Plan: M0 U1 app shell and design system

Work bead: bs-6b5. Branch `flow/bs-6b5` from 84ef803. Design: `plans/m0-scaffold/implementation-plan.md` section "U1"
(PRD §9.1, §9.2, §11; requirements story 4). This file only records what that design leaves open.

## Decisions

- **Scope:** `app/` only. No edits to `crates/`, and none to `app/src-tauri` beyond what the window needs
  (`tauri.conf.json`; the Rust side stays as is).
- **IPC types are a local stand-in** in `app/src/ipc/types.ts` (`Device`, `Verdict`, `DeviceList`, `DevicesChanged`),
  shaped after PRD §4 and the L1 JSON (`removable` / `protected`). U2 replaces the file with the tauri-specta
  `bindings.ts`; nothing else imports types from anywhere else. **No `tauri-specta` Rust dependency in U1**: with no
  core types to export there is nothing to generate, and C1 is not landed.
- **One `Backend` interface** (`app/src/ipc/backend.ts`): `listDevices(): Promise<DeviceList>` and
  `onDevicesChanged(cb): Promise<Unlisten>`. `tauriBackend.ts` implements it with `invoke("list_devices")` and
  `listen("devices_changed")`; `mockBackend.ts` implements it from a scenario JSON. `getBackend()` picks the mock when
  `window.__TAURI_INTERNALS__` is absent (Vite dev, Playwright) and the real one otherwise. The mock scenario is chosen
  with `?scenario=<name>`, loaded from `app/src/ipc/scenarios/*.json` (static imports, no network, CSP intact).
  The mock can also push `devices_changed` (a `window.__mock` hook is not used; scenarios may carry timed steps), which
  U2 needs for hotplug tests.
- **Dependencies beyond the current `package.json`** (the minimum for the named deliverables; the plan says "bundled"
  and "invoke/events"): `lucide-svelte`, `@fontsource-variable/inter` (ships the Inter variable woff2 and its OFL
  licence; bundled by Vite, `font-src 'self'` holds), `@tauri-apps/api`. If any of these is unwanted, the escalation
  point is the implement step, not a silent substitution.
- **Screen state, no router:** `app/src/state/screen.svelte.ts` holds `screen = $state<"devices">`; only Devices exists
  in M0, the shape is there for Erase/Progress later.
- **Theme:** `data-theme` on `<html>` is `light | dark | system`; `system` follows `prefers-color-scheme`. Tokens are
  defined under `:root` (light), `@media (prefers-color-scheme: dark) :root:not([data-theme="light"])` and
  `:root[data-theme="dark"]`. No settings UI in M0; a tiny header toggle (Sun/Moon/Monitor icons) exists so both themes
  are reachable and testable. Playwright uses `colorScheme` emulation and the `data-theme` attribute.
- **Reduce motion:** tokens `--dur-*` become `0ms` under `@media (prefers-reduced-motion: reduce)`; components use only
  those tokens for transitions, so there is one switch.
- **Tailwind 4:** tokens live in `src/styles/tokens.css` as CSS custom properties and are exposed to Tailwind with
  `@theme inline` in `app.css`, so utilities (`bg-surface`, `text-muted`) read the same variables.
- **Contrast test:** a Playwright-free unit-style spec (`e2e/tokens.spec.ts`, runs in the same `playwright test`
  invocation; no new test runner) parses `tokens.css`, resolves each theme's variables, and asserts WCAG AA (4.5:1
  text, 3:1 for UI icons/borders) over a declared list of foreground/background pairs, including the badge pairs
  (green/amber/grey on their tints), accent on surface, and muted text. The destructive red is in the file and in the
  list of "reserved, unused": a second assertion greps `src/` for `--destructive` outside `tokens.css` and fails on use.
- **Devices screen layout (Svelte components in `app/src/lib/`):** `AppHeader` (name, theme toggle), `DeviceCard`
  (placeholder: tag, capacity, connection, partition labels, status badge with icon + text, a Lucide media icon by
  type: `usb` stick, SD, reader), `DeviceGrid`, `ProtectedGroup` (collapsed `<details>`-style disclosure with a
  count; keyboard operable, `aria-expanded`), `EmptyState` ("Plug in a USB stick or SD card"). Cards render the
  verdict given by the backend; no safety logic in the UI (invariant 3).
- **Badges:** green wipeable, amber blocked-resolvable, grey protected; each with an icon (check, alert-triangle,
  lock) and a text label, never colour alone.
- **Tauri window:** `tauri.conf.json` already has title/min size; add `"center": true`, `"decorations": true`, and
  `"theme"` unset (follow system). No menu is configured by Tauri 2 on Linux by default, so nothing to remove.
- **Screenshots:** `e2e/devices.spec.ts` takes screenshots to `app/test-results/` (already ignored, to be checked) for
  {empty, populated} x {light, dark}, with `reducedMotion: "reduce"`; I open them with the image viewer and write what
  I saw (layout, contrast, clipping) in a bead comment.

## Files

New: `app/src/ipc/{types,backend,tauriBackend,mockBackend,index}.ts`, `app/src/ipc/scenarios/{empty,one-stick,mixed}.json`,
`app/src/state/screen.svelte.ts`, `app/src/styles/tokens.css`, `app/src/lib/*.svelte`, `app/e2e/{devices,tokens}.spec.ts`.
Changed: `app/src/App.svelte`, `app/src/app.css`, `app/src/main.ts`, `app/package.json`, `app/bun.lock`,
`app/src-tauri/tauri.conf.json`, `app/e2e/smoke.spec.ts` (heading text may change; keep it meaningful).

## Risks

- `scripts/verify` runs `cargo clippy`/`test` against a shared target dir while C1 runs in parallel: expect lock waits.
- Lockfile conflict with C1 is only possible in `Cargo.lock` (U1 adds no Rust deps) and is resolved by regeneration.
- Font file size inflates `app/dist`; subset to the latin variable file only if the package allows (use the `wght`
  latin import), otherwise accept it.
- Mock-vs-real selection must not leak into production: the mock and scenario JSON are tree-shaken only if the choice
  is a static branch; accepted for M0 (the bundle is local, no network), noted for U2.
- Playwright Chromium must be installed (verify's hint covers it).

## Testing

`bun run check`, `bun run lint`, `bun run build`, `bun run test:e2e` (devices both themes, empty/populated, reduce
motion; token contrast; destructive-unused; keyboard toggle of Protected group; mock and real backend both satisfy
`Backend` by a type-level check in `svelte-check`), then `scripts/verify`.

## Plan review resolutions (bs-w6z; these override anything above they contradict)

1. **Loading and error states.** `App` has `status: loading | ready | error`. Loading shows a spinner and "Looking for
   devices"; error shows "Couldn't read devices" plus the message, never the EmptyState. Test: the mock rejects
   (`?scenario=error`) and the error state shows, EmptyState does not. `tauriBackend.ts` cannot run before U2 (no
   `list_devices`/`devices_changed` in src-tauri) and is covered only by the type check. `listen("devices_changed")`
   needs a `core:event:*` permission; `capabilities/default.json` stays empty (invariant 5) and the permission is a
   **U2 item**. U1 does not touch capabilities.
2. **Stand-in types copy C1.** `ipc/types.ts`: `Device { fingerprint, displayTag, capacity, logicalSector,
   physicalSector, transport, media, removableHint, readOnly, partitions }` (camelCase of the C1 fields; `platform` omitted:
   platform detail is opaque to the UI), `Transport = {kind:"usb",speed}|{kind:"sdMmc"}|...|{kind:"other"}`,
   `Verdict = {kind:"candidate"} | {kind:"protected", reason: Reason}`, `Reason = systemDisk{mounts} | notRemovable{transport} |
   virtual{kind} | readOnly`. `DeviceList { devices: {device, verdict}[] }`; `DevicesChanged` is the **full list**
   (`DeviceList`), no delta; U2 swaps in the generated bindings. No amber state exists; a `blocked` variant is not
   added. A Candidate is labelled **"Removable"** in M0 (not "wipeable": that waits for the §5 gate). Mapping lives in
   one pure function `lib/display.ts: verdictBadge(verdict) -> {tone, icon, label, detail}` and `groupDevices`; the UI
   holds no safety logic (invariant 3). Unit-tested through the Playwright run via a page fixture, no new runner.
3. **Mock indicator.** A visible banner "Mock data (scenario: X)" whenever the mock backend is active. The mock is chosen
   only when `__TAURI_INTERNALS__` is absent; `?scenario=` is ignored when it is present. Tests: indicator present on the
   plain page; absent with `addInitScript` stubbing `__TAURI_INTERNALS__` (the real backend then fails to invoke, which
   shows the error state: also a check that `?scenario=mixed` does not render mock devices).
4. **Dependencies.** `lucide-svelte@1.0.1` (named; peer `svelte ^5` ok) and `@tauri-apps/api@2.12.4` (PRD §11 names
   `@tauri-apps/api/mocks`; the bead names invoke/events), both `--exact` in `dependencies`. **No Inter package**: the
   single `inter-latin-wght-normal.woff2` and its OFL text are vendored into `app/src/assets/` (taken from the
   `@fontsource-variable/inter@5.3.0` tarball, fetched once outside the repo), with my own `@font-face`. Per-icon imports
   (`lucide-svelte/icons/usb`).
5. **Contrast test** is a Playwright test over computed styles: pages for light, dark via `data-theme`, dark via
   `colorScheme` emulation (system). A declared pair list resolves each token with `getComputedStyle`; tokens must be
   opaque hex/rgb (unparsable value fails); ratios: 4.5 text, 3 for focus ring, borders and icons. Badge tints are
   opaque tokens, not `color-mix`.
6. **Destructive unused.** The token is not exposed in `@theme`. A test greps `src/` (`.svelte`, `.ts`, `.css`)
   case-insensitively for `destructive` outside `src/styles/tokens.css` and fails on any hit.
7. **Reduce motion asserted:** a card's computed `transition-duration` is `0s` under reduce and non-zero without. The
   `--dur-*` switch covers CSS only; JS-driven Svelte transitions/springs (U2 slide-in) do not read it, so a `motion.ts`
   helper (reads `prefers-reduced-motion`) is exported now and U2 must use it. Recorded as a U2 item.
8. **No theme toggle.** Dropped. Tests reach both themes with `colorScheme` and `data-theme`. Settings arrives later.
9. **No timed steps in the mock.** Scenarios are static; U2 adds steps. The `Backend.onDevicesChanged` contract is
   tested on the mock with an in-page `emit` exposed by the mock module only to a unit-style spec via dynamic import
   (`/src/ipc/mockBackend.ts` is not reachable from the preview build, so the spec exercises the contract through a
   `?scenario=` that has one `changes` entry delivered once after subscribe). Kept minimal: one scenario field `after`
   (a full `DeviceList` delivered once on subscribe); test asserts the card list updates.
10. **Playwright specifics.** Viewports 960x640 and 720x480; assert `scrollWidth <= clientWidth`; the `mixed` scenario
    has a very long display tag and partition label, asserted truncated (`text-overflow: ellipsis`, no overflow);
    screenshots are written to `app/screenshots/` (gitignored), outside `outputDir`; `getByRole` checks for card
    labels, badges and the Protected disclosure, plus a keyboard (Tab/Enter) test of the group.
11. **Disclosure** is a `<button aria-expanded aria-controls>`, tested. Media icons: stick = `usb`, SD = `memory-stick`,
    microSD = `card-sim` plus a "microSD" text chip, reader = `hard-drive`... a reader slot with no card is not listed;
    a reader with media shows the media icon. `tauri.conf.json` gets only `"center": true`;
    `cargo check -p blankslate-app` validates it. "Click a blocked badge shows reason and fix" is deferred to U2.

## Progress

- [ ] Deps (exact), vendored Inter woff2 + OFL, `@font-face`
- [ ] `tokens.css` (light, dark, system; spacing, radius, shadow, motion; reduced motion; opaque colours; destructive unused, not in `@theme`) + `motion.ts`
- [ ] IPC stand-in types (C1 shapes), `Backend` interface, mock backend + scenarios (empty, one-stick, mixed, error), real backend, selector, mock banner
- [ ] `lib/display.ts` and components: DeviceCard, DeviceGrid, ProtectedGroup, EmptyState, loading and error states, mock banner
- [ ] `App.svelte` Devices screen over the backend; `tauri.conf.json` center
- [ ] Playwright: devices (empty/populated x light/dark, two viewports, truncation, reduce motion on/off), roles and keyboard, error state, mock indicator vs Tauri stub, contrast, destructive-unused
- [ ] Screenshots viewed and noted in a bead comment
- [ ] `scripts/verify` green
