---
plan_slug: m0-scaffold
phase: requirements
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
status: approved
created_at: '2026-10-16T16:40:00Z'
updated_at: '2026-10-16T16:55:00Z'
---

# Requirements: M0 Scaffold

## Problem Statement

`blankslate` is a git repository holding a PRD (`blankslate_prd.md` v0.2) and a licence. This machine has no Rust
toolchain and none of the system libraries Tauri 2 needs, so nothing can be built yet. Every later milestone needs the
cargo workspace, the one-command verify, the platform seam that keeps the Windows port possible (PRD §3.3), and the
Tauri + Svelte shell in place. M0 builds that foundation and proves it with one read-only feature: listing this
machine's block devices, with the system disk shown as protected (PRD §12, row M0).

## Solution

A cargo workspace with the three crates of PRD §3.1 (`blankslate-core`, `blankslate-helper`, `blankslate` CLI) and the
Tauri 2 app in `app/` with a Svelte 5 + TypeScript + Tailwind UI, all checked by one `verify` command. Device discovery
for Linux behind the `Platform` trait, with a **first, read-only classification** of each device (removable candidate,
or protected with a reason); the full safety gate of PRD §5 is M1. The CLI's `list` and the app's home screen show the
same list. Nothing in M0 opens a block device for reading or writing.

## User Stories

1. **As a developer agent, I build, lint and test everything with one command.**
   - A pinned Rust toolchain (`rust-toolchain.toml`) installed with rustup, without root.
   - `verify` runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, the frontend's
     `check` and `lint`, the frontend build and Playwright, stopping at the first failure; green on a clean checkout.
   - `CLAUDE.md` names the commands, the "done means" rule, and the invariants (`docs/invariants.md`), as taowu's does.

2. **As the project, the Windows port stays possible from the first commit.**
   - All Linux-specific code is behind the `Platform` trait in `blankslate-core` (PRD §3.3); the CLI and the app call
     only the trait; a test or lint fails if `#[cfg(target_os)]` appears outside the platform module.
   - Core's public types (device, fingerprint, transport, verdict) contain no Linux paths or concepts beyond optional
     platform detail fields.

3. **As a user, `blankslate list` shows my devices and which are safe to consider.**
   - Lists every whole block device: display tag (PRD §4.2), capacity, transport (USB, SD/MMC, SATA, NVMe, virtio, …),
     media type, partitions with labels and mount points.
   - Splits them into *Removable* and *Protected* (PRD §4.1); each protected device names its reason (system disk,
     not removable, virtual). On this machine the virtio system disk shows as protected: system disk.
   - `--all` includes protected devices in the human output; `--json` prints a versioned schema with both groups.
   - Read-only: discovery reads sysfs, udev and `/proc` only, runs unprivileged, and never opens `/dev/*`.

4. **As a user, the app window shows the same list, already looking like blankslate.**
   - The Tauri 2 window opens to the Devices screen: device cards for removable devices and a collapsed Protected group
     (PRD §9.1), fed by the same core call through typed IPC (generated TypeScript types).
   - Design tokens for light and dark themes on CSS custom properties, Inter and Lucide bundled (PRD §9.2, §13.6);
     contrast WCAG AA; *reduce motion* honoured from the start.
   - Playwright drives the UI in Chromium against a mocked backend (PRD §11), with screenshots of the Devices screen in
     both themes, viewed by the bead.

5. **As the operator, I can see hotplug before M1.** **(mayor; the operator may veto)**
   - The device list updates when a USB stick or SD card is plugged in or out (udev events), in the CLI with
     `list --watch` and in the app live.

## Out Of Scope

- The safety gate's hard refusals beyond the read-only classification (holders, swap, LUKS/LVM stacks, own-executable,
  fingerprint re-check): M1.
- The helper's privilege (polkit), its protocol beyond the types, and every write: M1. The helper crate exists as a
  stub that prints its version.
- Unmounting, wiping, verify, history, certificates: M1–M3.
- Packaging (`.deb`, AppImage): M3.
- Windows code of any kind: later (the trait only).

## Other Notes

- **Prerequisites the operator must provide (agents have no root):** the Tauri system libraries and enough disk; see
  the implementation plan's Rollout. Rust itself installs without root.
- **Testing on real devices:** M0 is read-only, so a USB stick passed through to this VM is safe to plug in and is the
  way to see a *Removable* card; agents test on fixture snapshots and this machine's own disks.
- **Conventions:** cite PRD sections in beads, commits and reviews; one concern per crate; `verify` green means done.
