# bs-6ly3: a cargo target dir per checkout in scripts/verify

Bug: with one `[build] target-dir` shared by every worktree, cargo reused a test binary compiled from another
worktree's sources, so a verify result could be about a different tree (bs-1c6, bs-yo63, and the failure the mayor saw
at ad48fab). Spec: PRD §11 ("Done means verify is green"), CLAUDE.md Environment. No dependencies.

## Decisions

- **Location.** `$HOME/.cache/blankslate-targets/<checkout dir name>-<8 hex of sha256 of its absolute path>`. A new
  parent (plural) so it never nests inside the old shared `~/.cache/blankslate-target`, which stays only as the
  `~/.cargo/config.toml` default for ad-hoc cargo runs. The hash keeps two checkouts with the same name apart; the name
  keeps `ls` readable.
- **Owner marker.** Each such dir holds a file `.blankslate-checkout` with the absolute checkout path. It serves the
  guard (a dir belongs to exactly one checkout) and pruning (owner gone, dir goes).
- **Explicit override.** `CARGO_TARGET_DIR` already set is honoured, but the guard applies to it too: it must not be
  inside the checkout, must not be the config.toml shared dir, and must not carry a marker naming another checkout.
  An unmarked dir that is empty or absent gets this checkout's marker; a non-empty unmarked dir is refused (it may be
  shared with someone and we cannot tell).
- **Script split.** The logic lives in `scripts/target-dir` (bash, `resolve` / `guard` / `prune` subcommands) so a test
  can drive it with temp dirs without running the whole verify. `scripts/verify` calls `resolve`, exports the result,
  prints it, runs `guard` early (before any cargo work) and keeps the existing no-`target/`-in-worktree check, now
  against the resolved dir. `scripts/prune-targets` is a thin wrapper: `prune [--dry-run]` removes marked dirs under
  `blankslate-targets/` whose recorded checkout path no longer exists (also asks git: a path that is no longer a
  worktree counts as gone). Verify runs prune quietly at its start, never touching a dir whose owner exists.
- **Old dirs.** `~/.cache/blankslate-target` and `blankslate-target-<bead>` dirs (workers' interim workaround) are not
  touched by prune (no marker); README says to `rm -rf` them.
- **Guard test.** `crates/core/tests/target_dir.rs` runs `scripts/target-dir` through `std::process::Command` (path from
  `CARGO_MANIFEST_DIR` at run time): two distinct checkout paths resolve to distinct dirs; one path resolves the same
  twice; guard fails for an explicit dir marked by another checkout, for the config-shared dir, for a dir inside the
  checkout, for a non-empty unmarked dir; passes for an own-marked or empty dir; prune removes only dirs whose owner is
  missing and keeps one whose owner exists. It sets HOME to a temp dir. It never runs cargo or touches `/dev`.
- **Docs.** CLAUDE.md: replace the shared-target paragraph (keep the CARGO_MANIFEST_DIR-at-run-time rule); say how a
  manual check finds its binary (`scripts/target-dir resolve` prints the dir, binaries are in `<dir>/debug/`; export
  `CARGO_TARGET_DIR=$(scripts/target-dir resolve)` for ad-hoc cargo). README: Setup (drop "shared target" as the
  mechanism, keep config.toml line as ad-hoc default, say it's optional), Run section path, disk per checkout (measured
  with `du`; about 9 GB each (8.8 GB measured after a full verify), 77 GB free on /), pruning. M0 plan Open Question 3: add a
  line, not a rewrite: superseded by bs-6ly3.
- **Out of scope.** `scripts/host/` (operator's), crates other than the one new test file.

## Risks

- First verify in each worktree is a cold build (many minutes, GBs). Accepted by the bead.
- Marker race when two verifies start together in one checkout: same path, same owner, harmless.
- bash/sha256sum availability: coreutils; fall back to `cksum` is not worth it.

## Test plan

New test file as above; `scripts/verify` green in this worktree (it exercises resolve, guard and the new test); a manual
run with `CARGO_TARGET_DIR` pointing at a dir marked by another checkout, expecting the refusal.

## Progress

- [x] scripts/target-dir (resolve, guard, prune) and scripts/prune-targets
- [x] scripts/verify uses it: export, print, early guard, prune, post-run no-target/ check on the resolved dir
- [x] crates/core/tests/target_dir.rs
- [x] CLAUDE.md and README
- [x] M0 plan Open Question 3 superseded line
- [x] scripts/verify green (9m03s wall, bs-6ly3 target dir)
