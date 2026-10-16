---
plan_slug: m0-scaffold
phase: tasks
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m0-scaffold/requirements.md
implementation_plan_file: /home/noble-four/projects/blankslate/plans/m0-scaffold/implementation-plan.md
status: created
created_at: '2026-10-16T17:00:00Z'
updated_at: '2026-10-16T16:41:55Z'
created_beads_at: '2026-10-16T16:41:55Z'
---

# Tasks: M0 Scaffold

One convoy, **M0 — Scaffold**, with 6 beads. The design for each bead is in `implementation-plan.md`, under the section
with the same key. S1 is not dispatched until the operator has installed the system packages and freed disk space
(implementation plan, Rollout).

| Key | Bead | Depends on | Group |
|---|---|---|---|
| S1 | Scaffold: toolchain, workspace, app skeleton, verify, CLAUDE.md, invariants | — | 1 |
| C1 | Core: Platform trait, Linux discovery, read-only classification | S1 | 2 |
| U1 | App shell and design system, typed IPC with a mock backend | S1 | 2 |
| L1 | CLI `blankslate list` with `--all`, `--json`, `--watch` | C1 | 3 |
| U2 | Devices screen, live from the core | C1, U1 | 3 |
| X | Integration and the M0 exit review | L1, U2 | 4 |

Every bead description contains these conventions:
- the PRD (`blankslate_prd.md`) is the spec, and the bead cites its sections; the approved requirements and plan are the design
- `scripts/verify` green is the bar for done (from S1 on)
- nothing opens `/dev/*` in M0
- a bead may refuse its own premise: closing with a written finding is better than building the wrong thing

## Bead Creation Payload

```yaml
target_rig: blankslate
labels: [m0]
convoys:
  - key: M0
    title: "M0 — Scaffold: toolchain, workspace, read-only device list in the CLI and the app"
    description: |
      PRD blankslate_prd.md section 12 row M0. Requirements: plans/m0-scaffold/requirements.md (stories 1-5). Plan:
      plans/m0-scaffold/implementation-plan.md (approved 2026-10-16). Exit: scripts/verify green; `blankslate list`
      prints this machine's devices read-only with the system disk protected; the app window shows the same list.
      Prerequisite before S1: the operator installs the Tauri system packages and frees >= 20 GB.
    beads:
      - key: S1
        title: "Scaffold — rustup toolchain, cargo workspace (core, helper, cli, app), Tauri 2 + Svelte 5 skeleton, scripts/verify, CLAUDE.md"
        type: task
        priority: 1
        description: |
          Lay the foundation. The design is in plans/m0-scaffold/implementation-plan.md sections "Layout",
          "Invariants" and "S1"; the spec is PRD §3.1, §3.2, §3.3, §11 and requirements stories 1 and 2.

          - rustup into ~/.cargo without root; rust-toolchain.toml pinned to current stable with rustfmt and clippy.
          - ~/.cargo/config.toml with [build] target-dir = "/home/noble-four/.cache/blankslate-target" (shared by every
            worktree; plan Open Question 3); say so in CLAUDE.md.
          - Workspace (resolver 3, edition 2024, unsafe_code deny, a clippy lint set) with crates/core, crates/helper
            (prints its version), crates/cli (prints its version), app/src-tauri; app/ with Svelte 5, TS strict, Vite,
            Tailwind, oxlint, svelte-check, Playwright (Chromium), Bun as the runner.
          - scripts/verify: cargo fmt --check, cargo clippy --all-targets -- -D warnings, cargo test,
            cargo check -p the app crate, bun run check, bun run lint, bun run build, bun run test:e2e; first failure stops.
          - A test that fails on #[cfg(target_os)] outside crates/core/src/platform (invariant 2).
          - CLAUDE.md (commands, done means, invariants, the PRD as spec), docs/invariants.md, README with system packages.

          Needs the operator's prerequisites (Tauri system packages, disk); if a package is missing, stop BLOCKED and
          name it rather than working around it.
        acceptance_criteria:
          - "scripts/verify is green on a clean checkout"
          - "cargo uses the shared target dir; no target/ directory appears in the worktree"
          - "the cfg(target_os) guard test fails when such a line is added outside the platform module"
          - "CLAUDE.md and docs/invariants.md state the five invariants with reasons"
        files: [Cargo.toml, rust-toolchain.toml, crates/, app/, scripts/verify, CLAUDE.md, docs/invariants.md, README.md]
        verification: ["scripts/verify"]

      - key: C1
        title: "Core — Platform trait, Linux discovery from a snapshot, read-only classification, fixture snapshots"
        type: feature
        priority: 1
        dependencies: [S1]
        description: |
          Find the devices and say which are candidates. The design is in plans/m0-scaffold/implementation-plan.md
          section "C1"; the spec is PRD §3.3, §4, §5.1 (read-only subset) and requirements stories 2, 3 and 5.

          - core::model types (Device, Fingerprint, display tag, Transport, Verdict, Reason), serde + specta::Type.
          - trait Platform { snapshot, watch } and LinuxPlatform reading /sys/block, /sys/class/block, udev properties,
            /proc/self/mountinfo, /proc/swaps; SystemSnapshot is plain serialisable data.
          - Pure discover(&SystemSnapshot) and classify(&SystemSnapshot, &Device): system disk via the mounts of /,
            /boot, /boot/efi, /usr, /var, /home and their partitions; non-removable transports; virtual devices;
            read-only. The holder-stack walk (dm/LVM/LUKS/md) is M1.
          - watch(): udev add/remove/change events for hotplug (story 5).
          - A hidden `capture-snapshot` dev command writes this machine's snapshot as a fixture.
          - Fixtures: this VM (virtio root), NVMe + LUKS laptop, a mounted USB stick, an SD card in a built-in reader,
            an empty reader slot, root on a USB stick (live session).

          Nothing opens /dev/*.
        acceptance_criteria:
          - "every fixture classifies as expected, with the reason for each protected device"
          - "a property test: no device that holds / is ever a candidate"
          - "this machine's vda is protected as the system disk when run live"
          - "no #[cfg(target_os)] outside core::platform; scripts/verify is green"
        files: [crates/core/, fixtures/snapshots/, crates/cli/]
        verification: ["cargo test -p blankslate-core", "scripts/verify"]

      - key: U1
        title: "App shell and design system — Tauri window, Devices layout, light/dark tokens, Inter + Lucide, typed IPC with a mock backend"
        type: feature
        priority: 1
        dependencies: [S1]
        description: |
          Make it look like blankslate from day one. The design is in plans/m0-scaffold/implementation-plan.md section
          "U1"; the spec is PRD §9.1, §9.2, §11 and requirements story 4.

          - Tauri 2 window settings; Svelte 5 screen state; the Devices layout with placeholder cards, a collapsed
            Protected group and an empty state.
          - app/src/styles/tokens.css: colour, spacing, radius, shadow, motion, light and dark; a destructive red token
            reserved and unused; Inter (variable) and lucide-svelte bundled; WCAG AA contrast; reduce motion honoured.
          - IPC: tauri-specta generated bindings; backend.ts with a real (invoke/events) and a mock implementation driven
            by scenario JSON for Playwright and the Vite dev server. Until C1 lands, the types are a local stand-in that
            U2 replaces with the generated ones.
          - Playwright: the Devices screen empty and populated (mock), light and dark, reduce motion on; screenshots
            viewed and noted in the bead.
        acceptance_criteria:
          - "the Devices screen renders from the mock in both themes; screenshots viewed and noted"
          - "no colour pair below WCAG AA (a test over the token pairs)"
          - "the mock and the real backend implement one interface"
          - "scripts/verify is green"
        files: [app/]
        verification: ["bun run test:e2e", "scripts/verify"]

      - key: L1
        title: "CLI — blankslate list with --all, --json (schema 1) and --watch"
        type: feature
        priority: 1
        dependencies: [C1]
        description: |
          The first user-facing command. The design is in plans/m0-scaffold/implementation-plan.md section "L1"; the
          spec is PRD §4.1, §8 and requirements stories 3 and 5.

          - Human output: removable devices with display tag, capacity, connection, partitions/labels/mounts and status;
            --all adds protected devices with their reasons.
          - --json: { "schema": 1, "removable": [...], "protected": [...] }.
          - --watch: re-print on hotplug events until Ctrl-C.
          - Exit codes: 0 ok, 4 discovery failed (PRD §8's list, the rest arrive in M1).
        acceptance_criteria:
          - "insta snapshots of the human and JSON output over every fixture"
          - "the JSON carries schema 1 and both groups"
          - "run on this machine, --all shows vda protected as the system disk"
          - "scripts/verify is green"
        files: [crates/cli/]
        verification: ["cargo test -p blankslate", "scripts/verify"]

      - key: U2
        title: "Devices screen, live — list_devices and devices_changed from the core, device cards, hotplug transitions"
        type: feature
        priority: 1
        dependencies: [C1, U1]
        description: |
          Wire the app to the core. The design is in plans/m0-scaffold/implementation-plan.md section "U2"; the spec is
          PRD §4.1, §4.3, §9.1 and requirements stories 4 and 5.

          - Tauri commands list_devices() and the devices_changed event from Platform::watch; generated bindings
            replace U1's stand-in types.
          - Device cards: tag, media illustration by type, capacity, connection, partition labels, status badge (icon +
            colour, never colour alone); Protected group with reasons; enter/leave transitions honouring reduce motion.
          - Playwright mock scenarios: none, one stick, three mixed, hotplug in and out, a read-only card; screenshots in
            both themes viewed and noted.
        acceptance_criteria:
          - "the screen updates on a mock hotplug in and out without a reload"
          - "every scenario renders; screenshots viewed and noted"
          - "the app crate checks against the generated bindings"
          - "scripts/verify is green"
        files: [app/]
        verification: ["bun run test:e2e", "scripts/verify"]

      - key: X
        title: "Integration and the M0 exit review — list on this machine, the app through the mock, the operator opens the window"
        type: task
        priority: 1
        dependencies: [L1, U2]
        description: |
          Close M0. The design is in plans/m0-scaffold/implementation-plan.md section "X"; the spec is PRD §12 row M0 and
          requirements stories 1-5.

          - Run blankslate list --all and --json on this machine; record the output in the notes.
          - Playwright over the Devices screen through the mock, both themes.
          - Ask the operator (mail the mayor) to open the real window on the VM desktop, and to plug in a passed-through
            stick if one is available; record what they saw.
          - The exit review against stories 1-5 in the bead notes; anything found filed with the m1 label.
        acceptance_criteria:
          - "the exit review covers stories 1-5 with evidence"
          - "the operator's window check is recorded"
          - "scripts/verify is green"
        files: [README.md]
        verification: ["scripts/verify"]
```

## Created Beads

| Key | Kind | Bead ID | Title |
|---|---|---|---|
| M0 | convoy | bs-cdm | M0 — Scaffold: toolchain, workspace, read-only device list in the CLI and the app |
| S1 | bead | bs-3po | Scaffold — rustup toolchain, cargo workspace (core, helper, cli, app), Tauri 2 + Svelte 5 skeleton, scripts/verify, CLAUDE.md |
| C1 | bead | bs-hov | Core — Platform trait, Linux discovery from a snapshot, read-only classification, fixture snapshots |
| U1 | bead | bs-6b5 | App shell and design system — Tauri window, Devices layout, light/dark tokens, Inter + Lucide, typed IPC with a mock backend |
| L1 | bead | bs-a90 | CLI — blankslate list with --all, --json (schema 1) and --watch |
| U2 | bead | bs-hfg | Devices screen, live — list_devices and devices_changed from the core, device cards, hotplug transitions |
| X | bead | bs-5jy | Integration and the M0 exit review — list on this machine, the app through the mock, the operator opens the window |
