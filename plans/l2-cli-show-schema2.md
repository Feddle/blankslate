# L2: CLI `list`/`show` on schema 2, resolver, exit codes, PRD §8, app verdict rendering (bs-1c6)

Design: `plans/m1-safe-cli-wipes/implementation-plan.md`, section "L2" (approved 2026-10-22). Spec: PRD §4.1, §8, §9.1,
§9.2; requirements stories 3 and 8. This file adds only what that section leaves open. Stay out of core `snapshot.rs`,
`walk.rs`, `classify.rs` (bs-7h8 runs beside this). No new dependencies.

## Decisions

- **Schema 2 JSON shape:** `list --json` is `{ "schema": 2, "removable", "protected", "empty_slots" }` (`SCHEMA = 2`).
  A device's entry is the device fields plus the core's serialised verdict (`verdict`, `blocks`, `warnings`/`reason`),
  as G2 already emits. Read-only / no-medium devices stay in `protected` in JSON; greying is a rendering rule only.
- **Default view rule (human `list`, and the app grid):** `removable` entries, plus `protected` entries whose reason is
  `ReadOnly` or `NoMedium` and whose transport is USB or SD/MMC, shown greyed with their reason. `--all` adds the rest.
  The rule reads the core's reason and the transport only; it never derives safety. Implemented once in `cli::list`
  and once in `app/src/lib/display.ts` (`groupDevices`), both tested on the `read-only-stick` fixture.
- **`show <device>`:** human output is the `list` block for the device plus every reason, block and warning on its own
  line (warnings were not rendered by `list` before); `--json` prints `{ "schema": 2, "device": Entry }`. Unknown
  device: exit 2 (usage) with "no device matches".
- **Resolver (`cli/src/resolve.rs`):** `resolve(&[Entry], query) -> Result<&Entry, ResolveError>`, pure over a
  `DeviceList`. A query matches, in one pass over all entries: a `/dev/disk/by-id/...` path (exact), a display-tag
  suffix (the tail after `…`, case-insensitive), the serial (exact), or the kernel name (`sdb` or `/dev/sdb`, lookup
  only). Zero matches: `NotFound`. More than one distinct device: `Ambiguous(Vec<display_tag>)`, a usage error (exit 2)
  that lists the matches. Several keys hitting the same device count once. J1 reuses it unchanged.
- **Exit codes (`cli/src/exit.rs`):** one `enum Exit { Ok=0, Failed=1, Usage=2, Refused=3, NotAuthorised=4,
  Discovery=5 }` with `code()`, and a `TABLE` string used by `after_help` on every command (also top-level). `run.rs`'s
  `EXIT_*` constants and `CliError::exit_code` move onto it; list's discovery failure becomes 5. clap's own usage
  errors already exit 2; a test pins that. A broken pipe stays exit 0.
- **PRD §8:** replace the exit-code line with the six codes; add `show` output and `--json` schema 2 notes (the
  `{schema, removable, protected, empty_slots}` list and `{schema, device}` show shapes) and `wipe --ack-large
  <tag-suffix>`; kernel names are lookup-only. Edit only §8.
- **App:** regenerate `bindings.ts` (`BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app
  bindings_are_up_to_date`) if the specta types changed (they may not have; then say so). `verdictBadge` returns an
  amber tone for `blocked` (new `amber` badge class, using an amber token pair in both themes, added to the theme CSS
  and `tokens.spec.ts`); `DeviceCard` shows each block's text as its own list item under the badge, no action button.
  `groupDevices` puts read-only / no-medium removable-transport entries into the main grid, rendered greyed (card
  class with reduced emphasis, reason shown). Optical gets its own reason text instead of the generic virtual one
  (`reasonText`, `fixText`). Mock scenarios: add `blocked` (mounted, open_by, large) and an `optical` scenario;
  `read-only` scenario updated for the grid move.
- **Tests:** insta snapshots for `list` and `show`, human and JSON, over every fixture in `fixtures/snapshots/` (schema
  asserted); resolver unit tests (by-id, suffix, serial, kernel name, ambiguity, not found); one test per exit code
  (0 list, 1 unwritable stdout, 2 bad usage and ambiguity, 3 and 4 asserted on the enum values since no command
  produces them yet, 5 discovery failure); Playwright for the amber badge, greyed cards, optical text, light and dark,
  screenshots viewed and noted on the bead.

## Risks

- Existing `list` snapshots change (schema number, greyed rows): review each diff, do not blanket-accept.
- The default-view rule exists in two languages; the shared fixture tests are the guard. If it grows, move it into the
  core as a function (needs a bead; not touching classify.rs here).
- Amber tokens need contrast checks in both themes (tokens.spec.ts already tests contrast for the others).

## Progress

- [ ] 1. `exit.rs` enum and table, `--help` text on every command, list discovery failure -> 5, exit code tests
- [ ] 2. `list` schema 2, default-view rule (greyed read-only/no-medium), warnings in human output, snapshots re-reviewed
- [ ] 3. `resolve.rs` with unit tests
- [ ] 4. `show` (human and `--json`) with snapshots over every fixture
- [ ] 5. PRD §8 update
- [ ] 6. App: bindings check, amber Blocked badge and block list, greyed read-only/no-medium in the grid, Optical text
- [ ] 7. App: mock scenarios, Playwright (light and dark), screenshots viewed and noted on the bead
- [ ] 8. `scripts/verify` green; rebase onto origin/main, push
