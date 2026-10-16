# blankslate

A safe parallel wiper for removable storage. The spec is `blankslate_prd.md`; milestone plans are in `plans/`.
GPL-3.0-or-later.

## Layout

- `crates/core` (`blankslate-core`): device model, `Platform` trait, discovery, classification. OS code only in `src/platform/`.
- `crates/helper` (`blankslate-helper`): the only process that will write to block devices (M1; a stub now).
- `crates/cli` (`blankslate`): the command line.
- `app/src-tauri` (`blankslate-app`): Tauri 2 adapter. `app/` is the Svelte 5 + TypeScript + Vite + Tailwind frontend.
- `scripts/verify`, `docs/invariants.md`, `plans/`.

## Commands

- `scripts/verify`: everything below, in order, stopping at the first failure. **Done means this is green.**
- Frontend, from `app/`: `bun run check` (svelte-check), `bun run lint` (oxlint), `bun run build`, `bun run test:e2e` (Playwright).
- Rust, from the root: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `cargo` builds embed `app/dist`, so run `bun run build` in `app/` before cargo on a fresh checkout.

## Environment

- rustup lives in `~/.cargo` and is installed with `--no-modify-path`: put `~/.cargo/bin` on `PATH` in your shell
  (`scripts/verify` does it for itself). The toolchain is pinned in `rust-toolchain.toml`.
- **Shared cargo target dir:** `~/.cargo/config.toml` sets `[build] target-dir = "/home/noble-four/.cache/blankslate-target"`,
  so no worktree has a `target/` of its own (verify fails if one appears). Cargo may reuse a test binary built in
  another worktree, so tests must read `CARGO_MANIFEST_DIR` at run time (`std::env::var`), never `env!()`, which bakes in
  the first worktree's path. Concurrent cargo runs wait on the dir's build lock.
  Nothing prunes it: remove the dir when disk is tight.
- Playwright's Chromium is a one-time download (`cd app && bunx playwright install chromium`); verify fails with that
  hint rather than downloading. The e2e server uses a free port per run (`BLANKSLATE_E2E_PORT` overrides).

## Invariants (full reasons in `docs/invariants.md`)

1. Only `blankslate-helper` opens a block device for writing; nothing else opens `/dev/*`.
2. OS-specific code lives only in `core::platform`; `cfg(target_os)` elsewhere fails a test.
3. The UI never decides safety; it renders the core's verdicts.
4. Discovery is pure over a `SystemSnapshot`.
5. No network access (strict CSP; Tauri permissions only event listen/unlisten).

## Conventions

- Dependencies are the bead's own list; add none without the PRD or a plan saying so.
- No test opens `/dev/*` in M0.
- Commit messages cite the bead id and the PRD section.
