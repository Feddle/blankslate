# blankslate

A safe parallel wiper for removable storage (work in progress; see `blankslate_prd.md`). GPL-3.0-or-later.

## Setup (Ubuntu)

System packages:

```
sudo apt install build-essential pkg-config libssl-dev libudev-dev libwebkit2gtk-4.1-dev libgtk-3-dev \
  librsvg2-dev libayatana-appindicator3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev xvfb
```

Toolchains (no root):

```
curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal -c rustfmt -c clippy --no-modify-path
export PATH="$HOME/.cargo/bin:$PATH"
# optional: a default target dir for cargo runs outside scripts/verify (verify gives each checkout its own, see Check)
printf '[build]\ntarget-dir = "%s/.cache/blankslate-target"\n' "$HOME" >> ~/.cargo/config.toml
cd app && bun install && bunx playwright install chromium
```

Bun and Node are required. Allow ~20 GB of free disk.

Loop-device tests (the operator does this once; agents never install it, see `scripts/host/README.md`):

```
sudo install -o root -g root -m 0755 scripts/host/blankslate-loop /usr/local/sbin/blankslate-loop
sudo install -o root -g root -m 0440 scripts/host/sudoers-blankslate-loop /etc/sudoers.d/blankslate-loop
```

`scripts/verify` fails at the start, with this hint, if the wrapper is missing or differs from `scripts/host/`.

## Run (Linux)

The list, from the repository root (read-only, unprivileged; it never opens `/dev/*`):

```
cargo run -p blankslate -- list --all     # also: --json, --watch
```

The app window (needs a desktop session; `cargo` embeds `app/dist`, so build the frontend first):

```
cd app && bun run build && cd ..
export CARGO_TARGET_DIR="$(scripts/target-dir resolve)"
cargo build -p blankslate-app --features custom-protocol
"$CARGO_TARGET_DIR"/debug/blankslate-app
```

A plain `cargo build -p blankslate-app` (no `custom-protocol`) loads `http://localhost:1420` instead of the embedded
frontend, so the window is blank unless `cd app && bun run dev` is running.

The binary lands in the checkout's own cargo target dir, `scripts/target-dir resolve` (see Check), which the `export`
above makes the `cargo build` use. Without a desktop, `xvfb-run` gives it a virtual display
(Mesa prints EGL/ZINK warnings there; they are harmless).
Plugging a USB stick or SD card in or out updates the window live.

## Check

`scripts/verify` runs formatting, lints, type checks, builds and tests, and stops at the first failure.
Each checkout builds into its own cargo target dir, `~/.cache/blankslate-targets/<checkout name>-<hash>` (verify prints
it), so a worktree never runs test binaries built from another's sources. A dir takes about 9 GB after a full verify (8.8 GB measured; check with `du -sh ~/.cache/blankslate-targets/*`), and the first verify in a new checkout is a cold build.
Verify removes dirs whose checkout no longer exists; `scripts/prune-targets --dry-run` lists them, `scripts/prune-targets`
removes them. The old shared `~/.cache/blankslate-target` and any `blankslate-target-<bead>` dirs are not pruned: delete
them by hand once nothing uses them.

Verify also builds the release binaries (`cargo build --release -p blankslate -p blankslate-helper`) and
`crates/cli/tests/release_build.rs` checks they hold no `test-devices` marker. After the unit tests it runs the
loop-device suite (`BLANKSLATE_LOOP_TESTS=1 cargo test -p blankslate --features test-devices --test loop_devices`,
about three minutes; the helper is a debug build, so `random` is slow). Wipes of real loops from the wrapper run in
parallel, a stale device and a detach mid-wipe are refused or survived, and the MB/s per job and a `dd` figure print.
Several worktrees can run verify at once: the suite takes a lock file, so only one runs the loops at a time.

See `AGENTS.md` for the individual commands and `docs/invariants.md` for the rules the code keeps.
