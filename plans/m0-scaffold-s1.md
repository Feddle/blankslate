# Plan: M0 scaffold, S1 (work bead bs-3po, flow plan step bs-llt)

Design: `plans/m0-scaffold/implementation-plan.md` sections "Layout", "Invariants" and "S1" (approved 2026-10-16). Spec:
PRD §3.1, §3.2, §3.3, §11 and requirements stories 1 and 2. Not restated here; this file records what the design leaves
open, the decisions, and the Progress checklist. Work happens in `worktrees/bs-3po` on branch `flow/bs-3po`.

## Starting state (checked 2026-10-17)

- All Tauri system packages and `xvfb` are installed; `/` has 23 GB free (>= 20 GB prerequisite met).
- No `~/.cargo` and no `rustup`/`cargo` yet; `bun` (linuxbrew) and `node` exist.
- Repo holds only the PRD, LICENSE, plans and `.gitignore`.

## Decisions

1. **Toolchain:** install rustup with `--default-toolchain stable --profile minimal -c rustfmt -c clippy --no-modify-path`,
   then pin `rust-toolchain.toml` to the concrete version that `rustc --version` reports (not the `stable` channel name).
2. **Shared target dir:** write `~/.cargo/config.toml` with `[build] target-dir`. Because it is user-level, also export
   nothing in the repo; `scripts/verify` asserts `cargo metadata` reports that target dir and fails if a `target/`
   directory exists in the worktree.
3. **Lints:** `[workspace.lints]` with `unsafe_code = "deny"` and a clippy set of `all` + a pedantic subset
   (`pedantic` at warn priority -1, then allow `module_name_repetitions`, `missing_errors_doc`, `missing_panics_doc`);
   every crate sets `[lints] workspace = true`.
4. **Crate names:** `blankslate-core`, `blankslate-helper`, `blankslate` (cli), `blankslate-app` (`app/src-tauri`). Binaries
   print `<name> <CARGO_PKG_VERSION>`. No dependencies beyond what the Tauri skeleton needs; core stays dependency-free
   in S1 (the `udev`, `serde`, `specta` crates arrive with C1).
5. **App skeleton:** hand-written Tauri 2 layout (`tauri.conf.json`, `capabilities/default.json`, `build.rs`,
   `main.rs`/`lib.rs`) with one placeholder window; frontend is Vite + Svelte 5 + TS strict + Tailwind, `oxlint`,
   `svelte-check`, Playwright with a single smoke test against `vite preview` (no Tauri needed). Pin exact dependency
   versions in `bun.lock` / `Cargo.lock`, both committed.
6. **cfg guard test:** an integration test in `crates/core/tests/cfg_guard.rs` walks `crates/**/*.rs` and `app/src-tauri/**/*.rs`,
   skipping `crates/core/src/platform/`, and fails on any `cfg(target_os`, `cfg(unix`, `cfg(windows` or `target_os =`. It
   needs `crates/core/src/platform/mod.rs` to exist (empty module, documented). Unit-tested against a temp tree so the
   "fails when a line is added" criterion is proven by a test, not only by hand.
7. **scripts/verify:** bash, `set -euo pipefail`, runs steps in the order of the bead, prints a banner per step, stops at the
   first failure. Runs from repo root regardless of cwd. Playwright needs Chromium: `bunx playwright install chromium`
   is a documented one-time setup step in the README and a pre-step in verify only if the browser is missing.
8. **Docs:** `docs/invariants.md` carries the five invariants each with a "Why" line; `CLAUDE.md` links it, lists commands,
   states "done = scripts/verify green", notes the shared target dir, and names the PRD as the spec; README lists system
   packages and the one-time setup.

## Risks

- Network at install time (rustup, crates, npm, Chromium download) is the only network use and is build-time only
  (invariant 5 concerns the product). If the sandbox blocks it, stop BLOCKED and say so.
- Tauri `cargo check` pulls a large crate graph; first build is slow but shares the cache dir.
- Playwright Chromium under headless/xvfb may need `--no-sandbox` in a VM; configure in `playwright.config.ts` only if needed.
- If `rust-toolchain.toml` pin differs from rustup's stable at the time, the pin wins.

## Testing

`scripts/verify` green on a clean checkout (run twice: once warm, once after `rm -rf` of the worktree's `node_modules`);
cfg guard test red/green demonstrated by adding then removing a `#[cfg(target_os = "linux")]` line outside the platform
module; `ls target` in the worktree must not exist.

## Plan-review decisions (bs-3um)

1. Frontend steps run before cargo in verify, so `app/dist` exists when `tauri::generate_context!` compiles; a committed
   `icons/icon.png` exists. `cargo check -p blankslate-app` stays as an explicit (cheap) step.
2. verify prepends `~/.cargo/bin` itself; CLAUDE.md documents it for shells.
3. The guard is a scanner function in `cfg_guard.rs` (skips itself by path, blanks comments and strings, ignores
   whitespace, loose matcher incl. `target_family`, `cfg_attr`, `all(unix`), rooted at `CARGO_MANIFEST_DIR`, unit-tested red and green.
4. verify only asserts the target dir is outside the worktree and no `target/` exists; warns if it is not the shared path.
   Per-worktree artifacts, build-lock serialisation and no pruning are in CLAUDE.md.
5. Chromium installed and launched headless in this VM (no missing libs). verify fails with a README pointer instead of
   downloading; the e2e port is free per run (`BLANKSLATE_E2E_PORT`).
6. Clean-checkout proof is a fresh `git worktree add` of the committed HEAD; `.gitignore` extended.
7. Only the bead's own dependencies; strict CSP and empty capabilities; recorded in docs/invariants.md.

## Progress

- [x] rustup installed, `~/.cargo/config.toml` shared target dir, `rust-toolchain.toml` pinned
- [x] Cargo workspace, shared lints, `rustfmt.toml`, the four crates (core, helper, cli, app/src-tauri) building
- [x] `app/` frontend skeleton: Svelte 5, TS strict, Vite, Tailwind, oxlint, svelte-check, Playwright smoke test
- [x] cfg(target_os) guard test (with platform module stub) and its red/green proof
- [x] `scripts/verify` with all eight steps and the target-dir check
- [x] `.gitignore` for build output and test artefacts
- [x] `CLAUDE.md`, `docs/invariants.md`, `README.md`
- [ ] `scripts/verify` green on a fresh checkout of the committed HEAD; acceptance criteria checked one by one
