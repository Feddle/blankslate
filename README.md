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
# shared cargo target dir, so worktrees do not each build their own
printf '[build]\ntarget-dir = "%s/.cache/blankslate-target"\n' "$HOME" >> ~/.cargo/config.toml
cd app && bun install && bunx playwright install chromium
```

Bun and Node are required. Allow ~20 GB of free disk.

## Check

`scripts/verify` runs formatting, lints, type checks, builds and tests, and stops at the first failure.
See `CLAUDE.md` for the individual commands and `docs/invariants.md` for the rules the code keeps.
