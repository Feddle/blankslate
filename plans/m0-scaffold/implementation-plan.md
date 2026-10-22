---
plan_slug: m0-scaffold
phase: implementation-plan
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m0-scaffold/requirements.md
status: approved
created_at: '2026-10-16T16:40:00Z'
updated_at: '2026-10-16T16:55:00Z'
---

# Implementation Plan: M0 Scaffold

## Summary

Six beads in one convoy. A scaffold bead first (toolchain, workspace, verify, CLAUDE.md), then two in parallel — core
discovery and the app shell with its design system — then the CLI's `list` and the app's live device list, then the
exit review.

```
S1 scaffold ─┬─► C1 core: Platform trait, Linux discovery, classification ─┬─► L1 CLI list (+ --watch) ───┐
             │                                                             │                              ├─► X exit review
             └─► U1 app shell: Tauri 2 + Svelte 5, design tokens, mocks ───┴─► U2 Devices screen, live ───┘
```

## Current System

- `/home/noble-four/projects/blankslate` at `38217c8`: `blankslate_prd.md` (v0.2), `LICENSE` (GPL-3.0), `.gitignore`,
  `.beads/identity.toml`. Private remote `Feddle/blankslate`.
- This machine: Ubuntu 26.04 in a KVM VM; `build-essential`, `bun`, `node`, `pkexec`, `udisks2`, `exfatprogs`,
  `dosfstools` installed; **no rustup/cargo**; **missing** `pkg-config`, `libssl-dev`, `libudev-dev`,
  `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`, `libayatana-appindicator3-dev`, `libsoup-3.0-dev`,
  `libjavascriptcoregtk-4.1-dev`, `xvfb`. **3.4 GB free** on `/` (29 GB disk). Agents have no sudo. Block devices:
  `vda` (virtio, the system disk) and loop devices (snaps); no USB storage attached.

## Proposed Implementation

### Layout

```
Cargo.toml                 workspace (resolver 3, edition 2024), shared lints: clippy pedantic subset, unsafe_code = "deny"
rust-toolchain.toml        pinned stable, components rustfmt + clippy
crates/core/               blankslate-core (lib)
crates/helper/             blankslate-helper (bin, stub in M0)
crates/cli/                blankslate (bin)
app/                       Tauri 2: src-tauri/ (Rust adapter crate, in the workspace) + src/ (Svelte 5, TS, Vite, Tailwind)
fixtures/snapshots/        captured system snapshots (sysfs/udev/proc as JSON) for tests
scripts/verify             the one command
docs/invariants.md         the rules below, with their reasons
CLAUDE.md
```

### Invariants (docs/invariants.md, from M0)

1. Only `blankslate-helper` ever opens a block device for writing (M1). Nothing else opens `/dev/*` at all.
2. All OS-specific code lives in `core::platform` (and the helper's `RawDevice`, M1); `#[cfg(target_os)]` anywhere else
   fails a test.
3. The UI never decides safety: it renders the core's verdicts and sends commands.
4. Discovery is a pure function of a **snapshot**: `Platform::snapshot() -> SystemSnapshot` reads the OS; everything
   after it (`discover(&SystemSnapshot) -> Vec<Device>`, `classify`) is pure and tested on fixtures.
5. No network access anywhere (PRD §2.2).

### S1. Scaffold

- rustup into `~/.cargo` (no root), `rust-toolchain.toml` pinned to the current stable.
- The workspace and the four crates (core, helper stub, CLI stub, `app/src-tauri`), shared lints, `rustfmt.toml`.
- `app/`: Tauri 2 (`create-tauri-app` layout by hand, no template network fetch beyond crates and npm), Svelte 5, TS
  strict, Vite, Tailwind, oxlint, `svelte-check`, Playwright (Chromium) with Bun as the package runner.
- `scripts/verify`: fmt → clippy → `cargo test` → `bun run check` → `bun run lint` → `bun run build` (frontend) →
  `bun run test:e2e`, stopping at the first failure. A full `cargo tauri build` is **not** in verify (slow, needs the
  WebKit libraries); `cargo check -p blankslate-app` is.
- **Disk:** `~/.cargo/config.toml` sets `[build] target-dir = "/home/noble-four/.cache/blankslate-target"` (Open
  Question 3), documented in CLAUDE.md, so worktrees do not each build a multi-GB `target/`. (Superseded by bs-6ly3:
  verify uses a target dir per checkout; this stays the default for ad-hoc runs.)
- `CLAUDE.md`, `docs/invariants.md`, a README with build steps and the system packages.

### C1. Core: Platform trait, Linux discovery, classification

- Types (`core::model`): `Device { fingerprint, display_tag, capacity, logical_sector, physical_sector, transport,
  media, removable_hint, read_only, partitions: Vec<Partition>, platform: PlatformDetail }`, `Fingerprint` (PRD §4.2),
  `Transport { Usb { speed }, SdMmc, Sata, Nvme, Virtio, Scsi, Virtual(kind), Other }`, `Verdict { Candidate,
  Protected(Reason) }`, `Reason { SystemDisk { mounts }, NotRemovable { transport }, Virtual { kind }, ReadOnly }`.
  All `serde` and `specta::Type`.
- `trait Platform { fn snapshot(&self) -> Result<SystemSnapshot>; fn watch(&self, tx) -> Result<WatchHandle>; }` with
  `LinuxPlatform` reading `/sys/block`, `/sys/class/block`, udev properties (`udev` crate), `/proc/self/mountinfo`,
  `/proc/swaps`. `SystemSnapshot` is plain data and serialisable, so fixtures are captured snapshots.
- `discover(&SystemSnapshot) -> Vec<Device>` and `classify(&SystemSnapshot, &Device) -> Verdict`: the read-only first
  version of the gate (system disk through mounts of `/`, `/boot`, `/boot/efi`, `/usr`, `/var`, `/home` and their
  partitions; non-removable transports; virtual devices; read-only). The full stack walk (dm/LVM/LUKS/md holders) is M1.
- A `capture-snapshot` dev subcommand (CLI, hidden) writes the current machine's snapshot as a fixture.
- **Tests:** fixtures for this VM (virtio root), a laptop with NVMe + LUKS root, a USB stick mounted, an SD card in a
  built-in reader, an empty card reader slot, root on a USB stick (live session); the system disk is always protected;
  a property test that no device holding `/` is ever a candidate.

### U1. App shell and design system

- Tauri 2 window (title, min size, no menu clutter), Svelte 5 app with a router-less screen state, the Devices screen
  layout with placeholder cards, the collapsed Protected group, the empty state ("Plug in a USB stick or SD card").
- Design tokens (`app/src/styles/tokens.css`): colour, spacing, radius, shadow, motion durations, light and dark; the
  destructive red token exists and is unused in M0. Inter (variable, bundled) and Lucide (`lucide-svelte`).
- The IPC layer: `tauri-specta` generates `bindings.ts`; a `backend.ts` interface with a real implementation (Tauri
  `invoke`/events) and a **mock** implementation driven by scenario JSON for Playwright and the Vite dev server.
- Playwright: the Devices screen in both themes, empty and populated (mock), reduce-motion on; screenshots viewed and
  noted in the bead.

### L1. CLI `list`

- `blankslate list [--all] [--json] [--watch]` over `Platform::snapshot` + `discover` + `classify`. Human output: a table
  of removable devices with their status, protected devices under `--all` with reasons; `--json`: `{ "schema": 1,
  "removable": [...], "protected": [...] }`. `--watch` re-prints on udev events. Exit code 0; 4 if discovery fails.
- **Tests:** `insta` snapshots of the human and JSON output over the fixtures; the JSON schema version is asserted.

### U2. Devices screen, live

- The Tauri side: commands `list_devices() -> DeviceList` and an event stream `devices_changed` from `Platform::watch`.
- Device cards per PRD §9.1 (tag, media illustration by type, capacity, connection, partition labels, status badge),
  the Protected group with reasons, enter/leave transitions (respecting reduce motion).
- **Tests:** Playwright with mock scenarios (none, one stick, three mixed, hotplug in and out, a read-only card);
  screenshots in both themes viewed; `cargo check -p blankslate-app`.

### X. Exit review

Run `blankslate list --all` and `--json` on this machine (vda protected: system disk); the app's Devices screen through
the mock in Playwright; the operator opens the real window on the VM desktop (and plugs a stick in, if one is passed
through). The review against requirements stories 1–5 in the bead notes; anything found filed for M1.

## Testing

- `scripts/verify` green after every bead.
- Core: fixture snapshots for every classification rule, and the "no device holding `/` is a candidate" property.
- UI: Playwright against the mock backend; screenshots viewed by the bead that changes them.
- No test opens `/dev/*`.

## Rollout

- **Before S1, the operator (needs root):**
  1. `sudo apt install pkg-config libssl-dev libudev-dev libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev
     libayatana-appindicator3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev xvfb`
  2. **Disk:** grow the VM disk or free space so `/` has **at least 20 GB free** (the Rust toolchain ~1.5 GB, one shared
     cargo target ~4–6 GB, Playwright's Chromium ~0.5 GB, plus taowu's runs); 3.4 GB is not enough.
- Dispatch: S1 alone; then C1 and U1 in parallel; then L1 (after C1) and U2 (after C1 and U1); then X. Each through
  feddle-flow; plan review on for S1, C1 and U2.

## Open Questions

1. **The prerequisites** (packages and disk): the operator does both before S1 is dispatched (operator, 2026-10-16:
   beads created now, S1 dispatched on the operator's go).
2. ~~Hotplug in M0.~~ **Kept by the operator at approval, 2026-10-16** (story 5).
3. ~~Shared cargo target.~~ **Kept by the operator at approval, 2026-10-16**: one target dir at
   `~/.cache/blankslate-target`, set as `[build] target-dir` in the user-level `~/.cargo/config.toml` that S1 writes
   with the rustup install, so every cargo run on the machine (all worktrees) shares it; CLAUDE.md says so.
   **Superseded 2026-10-23 by bs-6ly3:** the shared dir let cargo reuse a test binary built from another worktree's
   sources, so `scripts/verify` now uses a target dir per checkout (`~/.cache/blankslate-targets/`); the shared dir
   remains only as the `~/.cargo/config.toml` default for ad-hoc runs.
