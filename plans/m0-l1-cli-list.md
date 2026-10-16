# L1 — CLI `blankslate list` (bead bs-a90, plan bead bs-5ak)

Feature: `blankslate list [--all] [--json] [--watch]`. Design: `plans/m0-scaffold/implementation-plan.md` §L1; spec PRD §4.1, §4.3,
§8 and requirements stories 3 and 5. This file adds only what that design leaves open. Scope: `crates/cli` (plus at most a
tiny additive change in `crates/core`); `app/` is untouched (U2 runs in parallel).

## Decisions

- **Structure.** `crates/cli/src/list.rs` holds pure code: `build(&SystemSnapshot) -> DeviceList`
  (`discover` + `classify`, split into `removable` / `protected`, plus `empty_slots`), `render_human(&DeviceList, all) -> String`,
  `render_json(&DeviceList) -> String`. `main.rs` only parses args, calls `Platform::snapshot`, prints, and maps errors to exit
  codes. The types are CLI-local (`Serialize` only) so the parallel U2 run cannot conflict in core; core gets no change unless
  a compile need appears (then additive and noted in the DONE mail).
- **Grouping.** `removable` = devices with `Verdict::Candidate`; `protected` = the rest, each with its `Reason`. Without `--all`
  human output omits the protected group and prints a one-line hint when some exist ("N protected devices hidden, --all shows them").
  `--json` always carries both groups, regardless of `--all` (a machine consumer should not need a flag to see the gate's verdicts).
- **JSON schema 1.** `{ "schema": 1, "removable": [Entry], "protected": [Entry], "empty_slots": [EmptySlot] }`.
  `Entry` = the core `Device` fields flattened (via a `#[serde(flatten)]` wrapper) plus `verdict` object (`Candidate` entries
  carry `{"verdict":"candidate"}`; protected ones `{"verdict":"protected","reason":"system_disk","mounts":[..]}` — i.e. the core
  `Verdict`'s own serde shape). `empty_slots` is additive (PRD §4.3: a slot is shown, never selectable); the two required groups are as specified.
- **Human output.** One block per device, no table dependency (no new crates):
  `display_tag`, then indented lines: capacity/connection (e.g. `USB 3 (5000 Mbit/s)`, `SD reader`), media type, write-protect
  state if read-only, partitions as `name  label  fs  size  mounted at ...`, and `Status: Candidate` or
  `Status: Protected — <reason text>`. Empty slots print `Empty slot: <label> (USB card reader)`. No colours, no ANSI (stable snapshots,
  works piped). Reason texts are written in the CLI from `Reason` (rendering, not deciding — invariant 3).
- **`--watch`.** Print once, then `Platform::watch(tx)`; on each `PlatformEvent::Changed` take a fresh `snapshot()` and print again, separated by a blank
  line. Runs until SIGINT, whose default action ends the process; no `ctrlc` dependency (not named by the PRD/plan). If the watch channel
  disconnects the command exits with 4. With `--json --watch` each print is one compact JSON object per line (NDJSON); without `--watch`, pretty-printed.
  A snapshot failure after the first print is reported on stderr and the loop continues (the first failure exits 4).
- **Exit codes.** 0 ok; 4 discovery failed (snapshot or watch setup error), message `blankslate: <error>` on stderr. This follows the bead and
  C1's `capture-snapshot`; note PRD §8 lists 4 as "not authorised" for later commands — the clash is M1's to settle when the full list arrives.
  clap usage errors keep clap's own exit 2.
- **Dependencies.** Add only `insta` (dev-dependency, features `json` not needed; plain string snapshots) — named by the PRD stack table and the plan. Nothing else.

## Testing

- `crates/cli/tests/list.rs` (or unit tests in `list.rs`): load every `fixtures/snapshots/*.json` (path from `CARGO_MANIFEST_DIR` read at
  run time), `build` and render; `insta::assert_snapshot!` of the human output (with `--all` and without) and the JSON for each fixture.
  Snapshots committed under `crates/cli/tests/snapshots/`.
- Asserts: JSON `schema == 1`, both `removable` and `protected` keys exist (arrays) in every fixture; `vm-virtio-root` shows `vda` protected as system disk
  with `--all` and is absent without it; the `luks-root-on-usb` fixture stays Candidate (known M0 gap, pinned).
- A binary-level test with `std::process::Command` on `CARGO_BIN_EXE_blankslate` is avoided where it would read the real machine; one test runs
  `blankslate list --json` and `--all` on this machine only to check exit 0 and valid schema-1 JSON (reads sysfs, opens no `/dev/*`).
- Manual: `blankslate list --all` here shows `vda` protected as the system disk (acceptance); `--watch` briefly run and killed.
- Finish with `scripts/verify` green (run before pushing and again after the land rebase).

## Risks

- Parallel U2 + shared cargo target: lock waits expected; Cargo.lock/bun.lock conflict at rebase is resolved by regenerating.
- Snapshot instability: device order follows snapshot order; partitions already sorted by core. No timestamps or machine paths in output.
- The known LUKS-on-USB gap is displayed as Candidate; not fixed here (M1 bead bs-702).

## Progress

- [ ] Add `insta` dev-dependency; `crates/cli/src/list.rs` with `DeviceList` types and `build`
- [ ] Human renderer (`render_human`, `--all` handling, empty slots, reason texts)
- [ ] JSON renderer (schema 1, both groups, `empty_slots`)
- [ ] CLI wiring: `list` subcommand, flags, exit code 4, `--watch` loop (human and NDJSON)
- [ ] insta snapshot tests over every fixture (human, human `--all`, JSON) plus schema/vda/LUKS-gap assertions
- [ ] Live check on this machine (`--all` shows vda protected as system disk), `--watch` smoke run
- [ ] `scripts/verify` green; commit citing bs-a90 and PRD §4.1, §8
