# bs-hfg: M0 U2 Devices screen, live

Work bead: bs-hfg. Design: `plans/m0-scaffold/implementation-plan.md` section "U2" (not restated). Spec: PRD §4.1, §4.3,
§9.1, §9.2; requirements stories 4 and 5. Scope: `app/` and `app/src-tauri` only; `crates/core` gets at most small
additive changes (L1 runs in parallel), `crates/cli` is untouched.

## Decisions the design leaves open

**Wire types.** The core has no `DeviceList`/`DeviceEntry`. The app crate defines them (not the core, to keep core
untouched and avoid clashing with L1):
`DeviceList { entries: Vec<DeviceEntry>, empty_slots: Vec<EmptySlot> }`, `DeviceEntry { device: Device, verdict:
Verdict }`, all `Serialize + specta::Type`. Built by one pure function `build_list(&SystemSnapshot) -> DeviceList` over
`discover` + `classify` + `empty_slots`, unit-tested on core fixtures (snapshot files read via `CARGO_MANIFEST_DIR` at
run time). No `/dev/*`, no live platform in tests.

**Commands and events.** `list_devices() -> Result<DeviceList, String>` (takes `current().snapshot()`; snapshot
failure becomes the error string the UI already renders as an error, never as an empty list). `devices_changed` is a
`tauri_specta::Event` carrying the full `DeviceList` (no delta, as U1's contract says). A watcher thread started in
`setup`: `Platform::watch(tx)`, then loop on `rx`: snapshot, `build_list`, emit; on a snapshot error emit nothing and
log to stderr (the UI keeps its last good list). `WatchHandle` lives in managed state so it drops at exit. Platform
calls only through `blankslate_core::platform::current()` (invariant 2).

**Bindings.** `tauri-specta` (`2.0.0-rc.25`, matches the core's pinned `specta =2.0.0-rc.25`) with its `typescript`
feature generates `app/src/ipc/bindings.ts`. It is exported from a `cargo test` in the app crate (so `scripts/verify`
regenerates and a diff check fails on drift) and in debug builds on startup. The generated file is checked in. It
replaces `src/ipc/types.ts`, which is deleted; `tauriBackend` calls `commands.listDevices()` and `events.devicesChanged`.
Dependencies added to `app/src-tauri/Cargo.toml`: `tauri-specta`, `specta` (same pin as core), `specta-typescript` (the
exporter `tauri-specta`'s `typescript` feature requires), `serde`. All are the PRD §3.2 "specta / tauri-specta" choice;
if `specta-typescript` does not resolve to a version compatible with specta rc.25, stop and escalate instead of
bumping anything.

**Type shapes the UI must follow (from the core, replacing U1's guesses).** `Transport.usb.speed_mbps: number|null`
(was `speed: string`), `Emmc` exists, `Media = usb_stick|sd_card|disk|optical|virtual` (no microSD, no reader: the
microSD badge and `reader` go; an `EmptySlot` is the reader case), `Verdict = {verdict:"candidate"} |
{verdict:"protected", reason:{reason:...}}` with snake_case tags, `NoMedium` reason, partition `name/fs_type/label/
mount_points`, fingerprint nested in `Device` (`device.fingerprint.capacity_bytes` etc.). specta emits snake_case field
names (serde has no camelCase rename on the core types); the UI uses them as generated and adds no mapping layer.
`display.ts` is updated to match; `groupDevices` keys on the verdict. `u64` bytes arrive as `number` (core note).

**Cards (PRD §9.1, §4.3).** Tag, media illustration (Lucide: `usb`, `memory-stick`, `hard-drive`, `disc` for optical,
`cpu`-free: virtual uses `hard-drive` with the virtual kind in the text), capacity, connection (USB speed
`speed_mbps` formatted as "USB · 5 Gbit/s"; SD reader), partition labels (label, else fs type, else omitted) with the
mount points as plain informational text ("Mounted at /media/ana/PHOTOS") and no safety claim, write-protect state
shown when `read_only`, status badge with icon + text. Empty reader slots render as a muted non-interactive slot
element (not an `article`, never a device, not selectable) per §4.3.

**Blocked badge reason and fix (U1 follow-up, PRD §9.1).** Invariant 3: the core's verdict is the only safety input.
M0's verdicts have no "resolvable block", so a Protected badge becomes a button (`aria-expanded`) that discloses the
core's reason text plus a static fix line per `Reason` variant in `display.ts` (for example SystemDisk: "This is the
disk your system runs from. It can never be wiped."; ReadOnly: "Switch the card's write-protect lock off, then
re-insert it."). The mount-based "Unmount" fix waits for M1's blocked verdict (noted in the DONE mail, not invented
here). Keyboard operable, focus-visible.

**Transitions (PRD §9.2).** Cards enter (slide + fade) and leave (fade) via Svelte transitions driven from
`src/lib/motion.ts`: add `motionDuration(ms)` returning 0 when `prefersReducedMotion()` (checked at transition time,
and listening to the media query change), used by every `in:`/`out:` custom transition; nothing JS-driven reads the CSS
`--dur-*` tokens. Keyed `{#each}` on `fingerprint` plus `animate:flip` for reflow, same reduce-motion gate. Leaving
cards must not overlap layout (absolute-position during outro or `animate`-free wrapper) so hotplug does not jump.

**`core:event` permission.** Add `core:event:default` (listen/unlisten only) to `capabilities/default.json` and update
its description; no other permission (invariant 5). Regenerate `gen/schemas` if the build changes them.

**Mock scenarios and hotplug.** Scenario JSON is regenerated in the real wire shape. `Scenario` gains
`steps: [{ at: ms, list }]` (replacing the single `after`) so a scenario can plug in then out; the mock plays steps
after subscribe. Scenarios: `empty`, `one-stick`, `mixed` (stick, SD, protected system disk, read-only card, long
tag), `three-mixed` is `mixed`'s non-protected trio reachable by name, `hotplug` (empty, stick in, stick out),
`read-only` (a read-only card), `error`. Playwright drives hotplug deterministically by exposing a test hook on the
mock (`window.__blankslateMock?.push(list)` only when `backend.kind === "mock"`) so tests do not depend on timers.

**tauriBackend test.** A Playwright test (as in the existing `__TAURI_INTERNALS__` stub test) installs a fake
`__TAURI_INTERNALS__` with `invoke` handling `list_devices` and the `plugin:event|listen` call, returns a wire-shape
list, then fires the registered callback to simulate `devices_changed`. Asserts the screen renders the list and then
updates without a reload, with no mock banner.

## Risks

- `tauri-specta` rc API drift: confirm the builder/`Event` API from the crate source in the cargo registry before
  writing code; keep the Rust side small.
- Concurrent cargo with L1 (lock waits) and `Cargo.lock`/`bun.lock` conflicts on land: regenerate the lockfile.
- Generated snake_case differing from the UI's U1 camelCase: contained in one pass over `display.ts`, components, and
  the e2e files that use fixtures/`display.spec.ts`.
- The known M0 gap (LUKS/LVM root on a USB stick classifies as Candidate, bs-702) is not fixed here.

## Testing

- Rust: `build_list` over core fixtures (none/one stick/mixed/empty slot/read-only/system disk protected); a
  serialisation test pinning the wire shape; bindings export test with drift check; `cargo check -p blankslate-app`.
- Playwright: update `display.spec.ts` and `devices.spec.ts` to the real types; scenarios none, one stick, three
  mixed, hotplug in and out without reload, read-only card, empty slot, protected disclosure with reason + fix (mouse
  and keyboard), reduce-motion (no JS transition duration; entering card appears immediately), tauriBackend stub test.
- Screenshots in light and dark for each scenario, viewed, and notes written on bs-hfg itself.
- `scripts/verify` green before pushing and again after the land rebase.

## Progress

- [x] 1. Add app crate dependencies; confirm tauri-specta rc.25 API; `DeviceList`/`DeviceEntry` + `build_list` with tests
- [x] 2. `list_devices` command, `devices_changed` event, watcher thread, managed `WatchHandle`
- [x] 3. Bindings export (test + debug startup), commit `bindings.ts`, delete `types.ts`, point `tauriBackend` at it
- [x] 4. `core:event:default` capability; refresh `gen/schemas`
- [x] 5. Update `display.ts`, `DeviceCard`, `MediaIcon`, `DeviceGrid`, `ProtectedGroup` to the real types; empty-slot element
- [x] 6. Protected badge disclosure with reason and fix text
- [x] 7. Motion helper + enter/leave/flip transitions honouring reduce motion
- [x] 8. Mock scenarios in wire shape, `steps`, mock test hook
- [x] 9. Playwright: update specs, add scenarios, hotplug, reduce motion, tauriBackend stub test
- [x] 10. Screenshots in both themes viewed; notes posted on bs-hfg
- [ ] 11. `scripts/verify` green; rebase onto main, verify again; DONE mail (mention any core edits)

## Review resolutions (plan review bs-cra)

Decisions, each updated as the item lands.

1. Bindings drift: a `cargo test` (`bindings_are_up_to_date`) exports to a temp file, compares with the checked-in
   `app/src/ipc/bindings.ts` and fails with the regenerate command; regeneration is only
   `BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app bindings_are_up_to_date`. Path read at run time. The
   debug-startup export is dropped.
2. (a) The event is named explicitly `devices_changed` (`#[tauri_specta(event_name = ...)]`; the derive default is
   kebab-case). (b) `tauriBackend` unwraps `{status:"error"}` into a throw. (c) `mount_events` in setup,
   `#[specta::specta]`, and one `bindings_builder()` (`collect_commands!`/`collect_events!`) shared by runtime and export.
3. Final dependencies of `blankslate-app`: `blankslate-core` (path), `serde`, `specta =2.0.0-rc.25`,
   `specta-typescript 0.0.12`, `tauri-specta =2.0.0-rc.25` (`derive`, `typescript`), dev `serde_json`. All resolve;
   PRD §3.2 names "specta / tauri-specta"; specta-typescript is tauri-specta's exporter and `serde` is the PRD
   serialisation row.
4. `list_devices` is `#[tauri::command(async)]` (runs off the main thread).
5. `devices_changed` carries `{status:"ok", list} | {status:"error", message}`; the UI keeps the list and shows a "may be
   out of date" notice until the next `ok`. If `Platform::watch` fails at startup the app still starts and
   `DeviceList.updates_unavailable` carries the reason for a notice.
6. Card key: `fingerprint.sysfs_path` (`deviceKey`); empty slots key on `slot:<platform.kernel_name>` (`slotKey`). Tested
   with two identical no-serial sticks (display.spec.ts, live.spec.ts).
7. Scenarios are `.ts` modules built with `scenarioKit.ts` and `satisfies Scenario`, so `bun run check` type-checks
   them against the generated `DeviceList` (chosen over a Rust comparison). Final files: `empty`, `one-stick`, `mixed`
   (three removable of different kinds plus two protected; this is the "three mixed" scenario, no alias),
   `hotplug` (timed in and out), `read-only`, `reader-slot`, `updates-unavailable`, `error`. Playwright drives hotplug
   deterministically through `window.__blankslateMock.push`, which exists only on the mock backend.
8. Capability is exactly `core:event:allow-listen` and `core:event:allow-unlisten`; description fixed; regenerated
   `gen/schemas/capabilities.json` committed.
9. Fix text (keyed on the reason variant only, static): SystemDisk and NotRemovable and Virtual: "Nothing to fix"
   explanations; ReadOnly: "slide the lock switch to unlocked and plug the device in again; otherwise it cannot be
   erased" (says "device", not "card"); NoMedium: "Insert a card or stick." No safety decision is made and nothing reads
   `mount_points` to choose a badge (mounts are plain informational text). The PRD 9.1 amber *Unmount* block has no
   verdict in M0 by design; it arrives with the M1 gate.
10. The tauriBackend stub provides `transformCallback` (stores callbacks), `plugin:event|listen` (returns an event id),
    `__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener`, and fires `{event, id, payload}`. Tested: the list and
    the listen name `devices_changed`, an update without a reload, an `error` update, and a string rejection (Rust's
    `Err(String)`) becoming the error notice. Declined: "unmounting calls unlisten": `App` is mounted once for the
    window's lifetime and the e2e harness cannot unmount it; the cleanup is the library's `unlisten` returned by the
    generated binding.
11. The empty state still shows when a reader slot is present and no card is (a slot is not a device). Slots render in
    the removable grid after the cards, with accessible name "Empty card reader slot: <label>", never counted in
    Protected (n). Tested.
12. Leave layout: the outro keeps the card's grid cell until it finishes, then `animate:flip` glides the others into
    place. Each card sits in a plain wrapper `<div>` that is the direct child of the keyed each. The grid is always
    mounted (so the first stick animates in too). Cards in the collapsed Protected grid skip transitions
    (`animated={open}`). A motion-enabled test checks insert, outro and removal with no horizontal overflow; another
    checks no JS animation has a duration under reduce motion.

`build_list` stays in the app crate: L1 landed without a shared core helper (it only exposed `size_label` and
`WatchHandle::new`), and the CLI wire shape (`{schema, removable, protected}`) differs from the app's
(`entries` with verdicts, plus `empty_slots` and `updates_unavailable`) because the app regroups by verdict in the UI.
