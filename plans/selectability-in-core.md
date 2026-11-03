# bs-vsvo: selectability decided in the core (M2; PRD §5.2, §6.1; invariant 3)

Feature: `isSelectable()` in `app/src/state/selection.svelte.ts` copies the helper's admit rule ("wipeable, or blocked
only by `large_needs_ack`"). The UI must render the core's answer, not decide it. Design context:
`plans/m2-desktop-app/implementation-plan.md` U1 ("only wipeable entries are selectable").

## Finding

The rule already exists in the core: `jobs::admission(&Verdict) -> Admission { Ready, NeedsLargeAck, Refused }`
(crates/core/src/jobs.rs), used by the CLI and `plan`. It only has to reach the wire. The helper's `gate::admit` stays
as its own exhaustive match, the safety net. Decision 7 (review): a new agreement test found it admitting an empty
`Blocked` with `ack_large` (vacuous `all`), which the core refuses; `admit` now requires a non-empty block list, so the
two rules are one. A one-line tightening of the only writer's gate, recorded here as a decision.

## Decisions

1. **Wire field, not a UI helper.** `DeviceEntry` (app/src-tauri/src/list.rs) gains `admission: Admission`, filled in
   `build_list` by `jobs::admission(&verdict)`. Chosen over a `selectable: bool` because the sheet also needs to know
   "needs the large-device acknowledgement" and a bool would lose that. `selectable` in the UI = `admission !== "refused"`.
2. **`Admission` becomes a wire type** in core: derive `Serialize, Deserialize, specta::Type`,
   `#[serde(rename_all = "snake_case")]` -> `"ready" | "needs_large_ack" | "refused"`. No new dependency (serde and
   specta are already core's). Protocol and snapshot formats are untouched (the field is in the app's list type only).
3. **Bindings regenerated** (`BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app bindings_are_up_to_date`);
   `bindings_are_up_to_date` pins them. No new command or permission (invariant 5).
4. **App renders it.** `isSelectable(entry)` becomes `entry.admission !== "refused"`; the rule text and the
   `large_needs_ack` knowledge leave `selection.svelte.ts`. `reconcile` keeps calling it.
5. **Mock backend stands in for the core.** `scenarioKit.entry()` and the mock's `unmount` (which edits a verdict) must
   produce `admission` too: one helper `admissionOf(verdict)` in the mock kit, commented as the mock's stand-in for
   `jobs::admission`, and used by the scenario entries, `unmount`, and `mockBatch`'s fallback entry. This is test
   scaffolding in the mock only, never reached by the real app.
6. **No behaviour change** to what is selectable; no screenshots needed (no visual change), existing e2e must pass.

## Tests

- core: `admission` serializes to the three snake_case strings (extend crates/core/tests/jobs.rs).
- app/src-tauri list.rs: `build_list` over fixtures: `admission` equals `jobs::admission(verdict)` for every entry of
  every fixture; `usb-hdd-6tb` (large) is `needs_large_ack`, the protected system disk is `refused`, the wire JSON carries
  `"admission"`; extend the round-trip test (already covers all fixtures).
- helper agreement: a test in crates/helper/tests/session.rs or gate tests asserting `gate::admit(v, true).is_ok()`
  iff `admission(v) != Refused` over the fixture verdicts plus hand-built ones (guards the two rules drifting).
- e2e: existing erase-sheet/blocked/display specs stay green; add one assertion in blocked or erase-sheet spec that a
  large disk card is selectable and a mounted one is not, if not already covered.
- `scripts/verify` green (run detached per decision 0010; load average printed beside timings).

## Risks

- Mock/real drift: mock computes `admission` itself. Mitigated by the single `admissionOf` and by naming it as a stand-in.
- Stale field: the mock's `unmount` mutates the verdict; it must recompute `admission` (decision 5).

## Progress

- [x] core: `Admission` derives serde + specta, snake_case; serialization test in tests/jobs.rs
- [x] app/src-tauri: `DeviceEntry.admission`, `build_list` fills it; list.rs tests; bindings regenerated
- [x] helper agreement test (`gate::admit` vs `jobs::admission`); it found `admit` accepting an empty `Blocked` with ack_large, fixed to match the core
- [x] app: `isSelectable` renders `admission`; mock kit `admissionOf` used by `entry()`, `unmount`, `mockBatch` fallback
- [x] e2e: erase-sheet.spec.ts already covers large selectable, mounted and protected not (no new spec)
- [ ] scripts/verify green (detached, log), result and wall time reported (re-run after review fixes)
- [ ] rebase onto origin/main, re-verify if commits arrived, push to main
