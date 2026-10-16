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

## Progress

- [ ] Add `lucide-svelte`, `@fontsource-variable/inter`, `@tauri-apps/api`; refresh `bun.lock`
- [ ] `tokens.css` (light, dark, system; spacing, radius, shadow, motion; reduced motion; unused destructive) + `@theme` wiring
- [ ] IPC stand-in types, `Backend` interface, mock backend + scenarios, real backend, selector
- [ ] Screen state and components: header + theme toggle, DeviceCard, DeviceGrid, ProtectedGroup, EmptyState
- [ ] `App.svelte` Devices screen over the backend; Tauri window settings
- [ ] Playwright: devices (empty/populated x light/dark, reduce motion), keyboard, token contrast, destructive-unused
- [ ] Screenshots viewed and noted in a bead comment
- [ ] `scripts/verify` green
