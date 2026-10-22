---
plan_slug: m1-safe-cli-wipes
phase: tasks
rig: blankslate
rig_root: /home/noble-four/projects/blankslate
artifact_root: /home/noble-four/projects/blankslate/plans
requirements_file: /home/noble-four/projects/blankslate/plans/m1-safe-cli-wipes/requirements.md
implementation_plan_file: /home/noble-four/projects/blankslate/plans/m1-safe-cli-wipes/implementation-plan.md
status: created
created_at: '2026-10-22T19:30:00Z'
updated_at: '2026-10-22T19:31:29Z'
created_beads_at: '2026-10-22T19:31:29Z'
---

# Tasks: M1 Safe CLI wipes

There is one convoy, **M1 — Safe CLI wipes**, with 9 beads. Each bead's design is in `implementation-plan.md`, under
the section with the same key. The six M0 follow-ups are folded in and closed when their beads are created:

| M0 follow-up | Folded into |
|---|---|
| bs-702 | G1 |
| bs-ae7 | G2, L2, N1 |
| bs-ynz | G2, L2 |
| bs-6nq | G1, G2 |
| bs-eeb | L2 |
| bs-5nl | L2 |

| Key | Bead | Depends on | Group |
|---|---|---|---|
| G1 | Gate: holder-stack walk and the hard refusals, snapshot v2, `test-devices` loop exception, `Fingerprint::matches` | — | 1 |
| E1 | Wipe engine: `RawDevice`, all methods, verify, bad ranges, cancel, progress, fakes | — | 1 |
| G2 | Verdict v2: Wipeable / Blocked / Protected, resolvable blocks, warnings, new reasons, display tag in MB | G1 | 2 |
| P1 | Helper protocol v1 and the helper's own gate, `spawn_helper`, polkit reference file | G1 | 2 |
| L2 | CLI `list`/`show` on schema 2, the device resolver, the exit-code table, the app renders the new verdicts | G2 | 3 |
| N1 | Unmount through UDisks2: core, `blankslate unmount`, the app's Unmount on the amber badge | L2 | 4 |
| J1 | `blankslate wipe`: plan, confirmation, grace, helper session, live output and `--json`, history, `history` | P1, E1, L2 | 4 |
| R1 | The loop-device suite in verify, and the release build check | J1 | 5 |
| X | The M1 exit review on loop devices | N1, R1 | 6 |

Every bead description carries these conventions:
- The PRD (`blankslate_prd.md`) is the spec, and the bead cites its sections. The approved requirements and plan are
  the design.
- `scripts/verify` green is the bar for done.
- The plan's cross-cutting rules hold:
  - invariants 1-5
  - `unsafe` only in `crates/helper/src/raw/linux.rs`
  - snapshot v2 fields with serde defaults
  - no test opens a real `/dev/*` except R1's suite
- A bead may refuse its own premise. Closing with a written finding is better than building the wrong thing.

## Bead Creation Payload

```yaml
target_rig: blankslate
labels: [m1]
convoys:
  - key: M1
    title: "M1 — Safe CLI wipes: the full safety gate, the helper and protocol, the wipe engine, parallel jobs, history"
    description: |
      PRD blankslate_prd.md section 12 row M1 (real sticks moved to M2's exit, operator 2026-10-22). Requirements:
      plans/m1-safe-cli-wipes/requirements.md (stories 1-9). Plan: plans/m1-safe-cli-wipes/implementation-plan.md
      (approved 2026-10-22). Exit: several loop devices (test build) wipe in parallel from the CLI with full verify;
      every hard refusal is proven by a fixture; the helper refuses a stale fingerprint. Folds in the M0 follow-ups
      bs-702, bs-5nl, bs-ae7, bs-eeb, bs-6nq and bs-ynz.
    beads:
      - key: G1
        title: "Gate — holder-stack walk (dm/LVM/LUKS/md), swap/holders/running-from refusals, snapshot v2, test-devices loop exception, Fingerprint::matches"
        type: feature
        priority: 1
        description: |
          Never the wrong disk, however it is layered. The design is in plans/m1-safe-cli-wipes/implementation-plan.md
          sections "Cross-cutting rules" and "G1". The spec is PRD §4.2, §5.1 (rules 2-5 and 7), §11 and requirements
          stories 1, 2 and 5. Supersedes bs-702, and bs-6nq's fingerprint part.

          - Snapshot v2 (SNAPSHOT_VERSION 2, serde defaults so the 9 fixtures still parse):
            - running_from
            - dm name, uuid and kind
            - md level and members
            - swaps resolved to major:minor
            - the scrub rules extended to the new identifying values
          - classify walks every essential mount's source down through slaves to its whole disks: SystemDisk. Then
            the new reasons: Swap, InUse { holders } naming the holder kind, and RunningFrom. Virtual stays as today
            (G2 splits off Optical).
          - The test-devices cargo feature (core, cli, helper; off by default): only loops backed by a file under
            /var/lib/blankslate-loop/ are treated as a USB stick. Every other loop stays Virtual, tested with the
            feature on.
          - Fingerprint::matches(&other) -> Result<(), FingerprintDiff> compares every field, never the tag.
          - Fixtures, each with a near miss:
            - md member stick
            - swap on stick
            - LVM PV in an active VG
            - an open non-essential LUKS mapping
            - running-from stick
            - two serial-less sticks on one bus path
          - Flip crates/core/tests/fixtures.rs::luks_root_on_usb_is_a_candidate_until_m1 to Protected(SystemDisk).
          - Extend tests/property.rs with dm, LVM and md layers between essential mounts and disks.

          No dependencies. Nothing opens /dev/*. Commit messages cite the bead id and the PRD section.
        acceptance_criteria:
          - "luks-root-on-usb is Protected(SystemDisk); every new refusal has a triggering fixture and a near miss that stays wipeable"
          - "the property test with dm/LVM/md layers: no disk reached from an essential mount is ever Candidate"
          - "with test-devices on, a wrapper loop is a candidate and a snap loop is still Virtual; with it off, both are Virtual"
          - "Fingerprint::matches names the first differing field; two serial-less sticks on one bus path do not match each other"
          - "the 9 existing fixtures parse unchanged; scripts/verify is green"
        files: [crates/core/src/snapshot.rs, crates/core/src/classify.rs, crates/core/src/model.rs, crates/core/src/platform/linux.rs, crates/core/src/scrub.rs, crates/core/tests/, fixtures/snapshots/]
        verification: ["cargo test -p blankslate-core", "scripts/verify"]

      - key: E1
        title: "Wipe engine — RawDevice trait and Linux impl, quick/zero/random/multipass/discard, full and sampled verify, bad ranges, cancel, progress, fakes"
        type: feature
        priority: 1
        description: |
          Write every byte, prove it, and never step outside the device. The design is in
          plans/m1-safe-cli-wipes/implementation-plan.md sections "Cross-cutting rules" and "E1". The spec is PRD §3.3,
          §3.4 (memory), §5.4, §6.1, §6.2 and requirements story 6.

          - crates/helper/src/raw/mod.rs: the RawDevice trait.
          - crates/helper/src/raw/linux.rs is the only file allowed unsafe code: #![allow(unsafe_code)], a SAFETY
            comment per block. It holds:
            - O_RDWR|O_EXCL|O_DIRECT|O_CLOEXEC
            - BLKGETSIZE64, BLKSSZGET, BLKPBSZGET
            - BLKSECDISCARD then BLKDISCARD
            - BLKFLSBUF, fdatasync
            - aligned 4 MiB buffers
          - crates/core/tests/cfg_guard.rs: allow crates/helper/src/raw/, and fail on allow(unsafe_code) anywhere else.
          - crates/helper/src/engine/: run_job(dev, job, cancel, progress) with the five methods, ChaCha20 keystreams
            from per-job OS seeds, and full / sampled / none verify (random verify regenerates the stream). Also:
            - checked_range on every read and write
            - 3 retries, then sector split, bad-range merge, continue
            - stall timeout gives Unresponsive; device gone gives Removed
            - progress at least every 250 ms and at each phase change
            - cancel between blocks gives Cancelled { bytes_done }
          - One OS thread per job, with no shared lock in the I/O path.
          - Fakes: FileDevice and a scriptable MemDevice (fail at offset N times, short writes, stall, vanish after N
            bytes, records write ranges).

          Dependencies (approved 2026-10-22): libc, rand_chacha, rand_core, getrandom, all in the helper only. The
          engine is not wired to any CLI yet (P1 and J1 do that). No test opens /dev/*.
        acceptance_criteria:
          - "every method with full and sampled verify passes on MemDevice and FileDevice; random verify catches one flipped byte"
          - "bad ranges are retried, split, merged and listed; stall becomes Unresponsive; vanish becomes Removed; short writes complete; cancel stops between blocks"
          - "a property test: no script ever makes the engine write or read outside [0, size)"
          - "8 parallel jobs where one fails and one is cancelled: the others produce the same result as alone"
          - "buffers stay within 16 MiB per job; unsafe appears only in raw/linux.rs (guard test); scripts/verify is green"
        files: [crates/helper/, crates/core/tests/cfg_guard.rs, Cargo.toml]
        verification: ["cargo test -p blankslate-helper", "scripts/verify"]

      - key: G2
        title: "Verdict v2 — Wipeable/Blocked/Protected, Mounted/OpenBy/LargeNeedsAck blocks, bootable warnings, TooLarge and Optical reasons, display tag in MB"
        type: feature
        priority: 1
        dependencies: [G1]
        description: |
          Say what is wrong and whether the user can fix it. The design is in
          plans/m1-safe-cli-wipes/implementation-plan.md section "G2". The spec is PRD §4.1, §4.2, §5.1.5, §5.2 and
          requirements stories 2, 3 and 8. Supersedes the core parts of bs-ae7 and bs-ynz, and bs-6nq's size part.

          - Verdict { Wipeable { warnings }, Blocked { blocks, warnings }, Protected { reason } }. Candidate is renamed
            Wipeable everywhere in the core.
          - Block: Mounted { mount_points }, OpenBy { processes }, LargeNeedsAck (over 512 GB).
          - Reason gains TooLarge (over 4 TB) and Optical (out of Virtual).
          - Warning: EfiSystemPartition, IsoHybrid, LinuxRoot { fs }.
          - Snapshot fields:
            - open_by, from the /proc/*/fd links the user can read
            - udev allowlist plus ID_PART_ENTRY_TYPE and ID_PART_TABLE_TYPE
          - Rule order: protected rules first, then blocks, then warnings.
          - size_label reads MB below 1 GB, and the display tag uses it.
          - Keep the CLI and the app compiling, with the smallest rename there. L2 owns the schema 2 output and the UI.

          No dependencies. Nothing opens /dev/*.
        acceptance_criteria:
          - "a table test per new block, reason and warning over fixtures or builders; protected always wins over blocked"
          - "a mounted non-essential stick is Blocked(Mounted) with its mount points; a 600 GB USB disk is Blocked(LargeNeedsAck); a 6 TB one is Protected(TooLarge)"
          - "sr0 is Protected(Optical), not Virtual"
          - "the property test counts Blocked as not wipeable and still holds; a 4096-byte device's tag reads in MB"
          - "scripts/verify is green"
        files: [crates/core/, fixtures/snapshots/]
        verification: ["cargo test -p blankslate-core", "scripts/verify"]

      - key: P1
        title: "Helper protocol v1 (JSON lines) and the helper's own gate — fresh snapshot, fingerprint re-check at Plan and at Start, spawn_helper via pkexec, polkit reference file"
        type: feature
        priority: 1
        dependencies: [G1]
        description: |
          The helper never trusts its caller. The design is in plans/m1-safe-cli-wipes/implementation-plan.md section
          "P1". The spec is PRD §3.1, §4.2, §5.1.7, §11 and requirements story 5.

          - blankslate-core::protocol: the caller and helper messages of the plan, "v": 1 on every message,
            deny_unknown_fields, 64 KiB per line.
          - crates/helper session:
            - On Plan: its own Platform::snapshot, discover, classify, and match by Fingerprint::matches. It never
              takes a path from the caller.
            - Refuse anything not Wipeable, or Blocked other than LargeNeedsAck with ack_large.
            - On Start: a second fresh snapshot, the match and gate repeated per job, then open via E1's RawDevice and
              run E1's engine.
            - Logs nothing to disk.
          - spawn_helper in core::platform:
            - pkexec /usr/libexec/blankslate/blankslate-helper; pkexec 126/127 maps to not authorised.
            - test-devices builds only: a direct spawn as the user (the helper beside the CLI, or $BLANKSLATE_HELPER).
              A test checks the release build has no such path.
          - packaging/polkit/org.blankslate.wipe.policy (auth_admin_keep), a reference file only; nothing installs it.
          - Tests:
            - golden JSON per message under crates/core/tests/protocol/, and round trips
            - a std-only mutation fuzz test: 20,000 cases, fixed seed; it never panics and never turns a mutation into
              a different valid message
            - session tests with a fake platform and MemDevice: stale fingerprint (replug between Plan and Start),
              mounted, new swap at Start, out-of-order Start, Cancel of one job

          If E1 has not landed, build against the RawDevice trait with a local fake and wire the engine when it lands.
          Say which in the report. Dependencies: serde_json in core and the helper. Nothing opens /dev/*.
        acceptance_criteria:
          - "the helper refuses a stale fingerprint (replug between Plan and Start) and names the differing field"
          - "the helper opens only a device it found in its own snapshot; no message carries a path it would open"
          - "golden tests for every message; the mutation fuzz test runs in cargo test with no panic"
          - "a release build has no direct-spawn path; pkexec 126/127 maps to not authorised"
          - "scripts/verify is green"
        files: [crates/core/src/protocol.rs, crates/core/src/platform/, crates/core/tests/protocol/, crates/helper/, packaging/polkit/]
        verification: ["cargo test -p blankslate-core -p blankslate-helper", "scripts/verify"]

      - key: L2
        title: "CLI list/show on JSON schema 2, the device resolver, the exit-code table (5 = discovery/system), PRD §8 update; app renders Blocked, greyed read-only/no-medium, Optical"
        type: feature
        priority: 1
        dependencies: [G2]
        description: |
          Show the new verdicts everywhere, the same way. The design is in
          plans/m1-safe-cli-wipes/implementation-plan.md section "L2". The spec is PRD §4.1, §8, §9.1, §9.2 and
          requirements stories 3 and 8. Supersedes bs-eeb, bs-5nl, and the display parts of bs-ae7 and bs-ynz.

          - list:
            - The default shows wipeable and blocked removable devices, plus removable-transport devices protected only
              for ReadOnly or NoMedium, greyed with their reason.
            - --all adds the rest.
            - --json is schema 2, with each verdict, its blocks and its warnings.
          - show <device> [--json] gives full details with every reason, block and warning.
          - crates/cli/src/resolve.rs resolves by-id, tag suffix, serial or kernel name. An ambiguous match is a usage
            error listing the matches. J1 reuses it.
          - crates/cli/src/exit.rs has one enum: 0 ok, 1 failed or cancelled, 2 usage, 3 refused, 4 not authorised,
            5 discovery or system error. --help prints it per command. list's discovery failure moves from 4 to 5.
          - Update PRD §8 with show's output, schema 2, exit code 5 and --ack-large (settled 2026-10-22).
          - App:
            - Regenerate the bindings.
            - DeviceCard renders Blocked as the amber badge with each block's text (no action yet; N1 adds Unmount).
            - DeviceGrid shows read-only and no-medium removable devices greyed in the main grid.
            - The Optical reason gets its own text.
            - Update the mock scenarios and Playwright. Screenshots in both themes, viewed and noted in the bead.

          No dependencies.
        acceptance_criteria:
          - "insta snapshots of list and show, human and JSON schema 2, over every fixture; the schema version asserted"
          - "a test per exit code; list's discovery failure exits 5"
          - "the resolver matches by by-id, suffix, serial and kernel name, and reports ambiguity as exit 2 with the matches"
          - "Playwright: amber blocked badge, greyed read-only and no-medium cards, optical reason, light and dark, screenshots viewed"
          - "PRD §8 matches the CLI; scripts/verify is green"
        files: [crates/cli/, app/, blankslate_prd.md]
        verification: ["cargo test -p blankslate", "bun run test:e2e", "scripts/verify"]

      - key: N1
        title: "Unmount through UDisks2 — Platform::unmount (zbus), blankslate unmount, the app's Unmount on the amber badge"
        type: feature
        priority: 2
        dependencies: [L2]
        description: |
          Fix the commonest block without root. The design is in plans/m1-safe-cli-wipes/implementation-plan.md section
          "N1". The spec is PRD §3.2, §5.2, §8, §9.1 and requirements story 3. Supersedes bs-ae7's Unmount action.

          - Platform::unmount(&Device) -> Result<Vec<String>> calls UDisks2 Filesystem.Unmount per mounted partition,
            as the user, with zbus's blocking API.
          - blankslate unmount <device>: 0 when all are unmounted; a polkit or UDisks refusal is 4; other errors are 5.
          - App:
            - A Tauri command unmount(by_id). Add only that command to the capabilities.
            - An Unmount button in the amber badge's popover.
            - The list refreshes on the udev event.
            - A Playwright scenario: mounted, Unmount, refreshed. Screenshots viewed.
          - Tests: a zbus object server on a private bus in the test, exposing the one method. Object-path resolution
            per partition. No real UDisks in cargo test.

          Dependency (approved 2026-10-22): zbus, core only.
        acceptance_criteria:
          - "unmount calls Filesystem.Unmount for every mounted partition and nothing else (fake bus test)"
          - "blankslate unmount exit codes 0, 4 and 5 are tested"
          - "Playwright: the amber badge's Unmount clears the block in the mock; screenshots viewed"
          - "Tauri capabilities gain only the unmount command; scripts/verify is green"
        files: [crates/core/src/platform/, crates/cli/, app/, crates/core/Cargo.toml]
        verification: ["cargo test --workspace", "bun run test:e2e", "scripts/verify"]

      - key: J1
        title: "blankslate wipe — job plan, confirmation (count/suffix, --yes --confirm, --ack-large), 5 s grace, helper session, live lines and --json, history.jsonl and blankslate history"
        type: feature
        priority: 1
        dependencies: [P1, E1, L2]
        description: |
          The command M1 exists for. The design is in plans/m1-safe-cli-wipes/implementation-plan.md section "J1". The
          spec is PRD §5.3, §5.4, §6.1, §6.3, §7, §8 and requirements stories 4, 7 and 8.

          - blankslate-core::jobs: plan(devices, method, verify), with discard only where supported and the large
            acknowledgements.
          - blankslate-core::history: appends one line per job to $XDG_DATA_HOME/blankslate/history.jsonl (schema 1,
            O_APPEND, one write per line) for every outcome except a dry run.
          - crates/cli/src/wipe.rs, the steps in order:
            1. Resolve, snapshot and classify. Exit 3 before confirmation if any device is not wipeable.
            2. Print the confirmation list. Interactive: the count, or the tag suffix for one device, plus `large` per
               device over 512 GB. Non-interactive: --yes, a --confirm <suffix> per device, and --ack-large <suffix>
               per large device. Any mismatch is exit 2 before anything starts.
            3. --dry-run stops here.
            4. Helper Hello, then Plan. Refused jobs are reported and recorded.
            5. A 5 s countdown; Ctrl-C cancels all.
            6. Start. Live lines at 4 Hz on a TTY, one line per phase off a TTY, or {"schema":1,"event":...} with
               --json.
            7. Ctrl-C mid-wipe sends Cancel all.
            8. The summary, with the PRD §6.3 flash note.
            9. Exit 0 or 1.
          - blankslate history [--json] [--device <tag|serial>].
          - Tests:
            - the confirmation parser
            - the CLI against a fake helper binary speaking the protocol from a script: every outcome and exit code,
              Ctrl-C in the grace period and mid-wipe via a test hook, the --json golden, history lines per outcome in
              a temp XDG_DATA_HOME
            - insta snapshots of the human output

          Dependencies: none, or ctrlc only if std cannot handle SIGINT cleanly (approved 2026-10-22; say which in the
          report). No test opens /dev/* (R1 does that).
        acceptance_criteria:
          - "a mismatch in --confirm or a missing --ack-large aborts with exit 2 before the helper is started"
          - "against the fake helper: completed, bad ranges, failed, cancelled, removed and helper-refused jobs each print, record and exit as specified"
          - "Ctrl-C in the grace period starts no write; mid-wipe it cancels every job and waits for them"
          - "history.jsonl gets one schema-1 line per job; blankslate history filters by tag and serial"
          - "scripts/verify is green"
        files: [crates/core/src/jobs.rs, crates/core/src/history.rs, crates/cli/]
        verification: ["cargo test --workspace", "scripts/verify"]

      - key: R1
        title: "Loop-device suite in verify (BLANKSLATE_LOOP_TESTS=1, test-devices) via the blankslate-loop wrapper, and the release build check"
        type: task
        priority: 1
        dependencies: [J1]
        description: |
          The real-device path, on every verify. The design is in plans/m1-safe-cli-wipes/implementation-plan.md section
          "R1". The spec is PRD §11, §12 (M1 exit), §13.4 and requirements story 9.

          - crates/cli/tests/loop_devices.rs: #[cfg(feature = "test-devices")], and it runs only with
            BLANKSLATE_LOOP_TESTS=1.
          - A LoopDev guard over `sudo -n /usr/local/sbin/blankslate-loop attach N`. It detaches on drop, and leftovers
            are cleared at suite start.
          - The cases:
            - 4 loops in parallel with zero, random and multipass and full verify, read back by the test
            - quick on a loop with GPT and FAT signatures
            - discard and sampled verify where BLKDISCARD works
            - a stale fingerprint (detach and re-attach before Start) refused
            - a detach mid-wipe, which is Removed or completed and nothing else, with the others completing
            - a snap loop refused in the test build
            - one history line per job
          - scripts/verify gains the step after cargo test. It fails with the scripts/host/ hint if the wrapper is
            missing, and never skips:
            `BLANKSLATE_LOOP_TESTS=1 cargo test -p blankslate --features test-devices --test loop_devices`
          - The release check, also in verify:
            - `cargo build --release -p blankslate -p blankslate-helper`
            - a test that the binaries hold no BLANKSLATE_TEST_DEVICES_BUILD marker
          - Print MB/s per job beside a `dd bs=4M oflag=direct` figure to the same loop. Report it, do not assert it.

          The wrapper is the only root anything here gets. The helper and the tests run as the user. Do not change
          scripts/host/: changes there need the operator to reinstall.
        acceptance_criteria:
          - "scripts/verify runs the loop suite and it passes on this machine; with the wrapper absent, verify fails with the hint"
          - "4 loops wipe in parallel with full verify; the stale-fingerprint case is refused by the helper"
          - "a detach mid-wipe never stops the other jobs; a snap loop is refused in the test build"
          - "the release binaries contain no test-devices marker; no loop is left attached after the suite"
          - "throughput per job and the dd figure are in the bead notes"
        files: [crates/cli/tests/loop_devices.rs, crates/cli/Cargo.toml, scripts/verify, README.md]
        verification: ["scripts/verify"]

      - key: X
        title: "M1 exit review on loop devices — stories 1-9 and every §5.1 refusal with its fixture, measurements, findings filed for M2"
        type: task
        priority: 1
        dependencies: [N1, R1]
        description: |
          Close M1. The design is in plans/m1-safe-cli-wipes/implementation-plan.md section "X". The spec is PRD §12
          row M1 and requirements stories 1-9. There are no real sticks and no operator steps in M1 (real sticks are
          at M2's exit).

          - On this machine, test build, with wrapper loops:
            - list --all, show and --json
            - a dry run
            - 4 loops wiped in parallel with zero and full verify, then random and sampled verify on one
            - a stale fingerprint by detach and re-attach in the grace period, which must be refused
            - a detach mid-wipe
            - history
          - The release build: wipe --dry-run against a wrapper loop is refused, and the helper spawn would use pkexec.
          - Record throughput against dd per loop (page-cache backed, so a sanity figure only) and helper RSS per
            active device (16 MiB or less).
          - The review in the bead notes:
            - stories 1-9 item by item, pass or miss with evidence (test name, commit, command output)
            - a table of every PRD §5.1 refusal with its triggering fixture and its near miss
          - Mark M1 done in PRD §12 only if nothing new misses. File findings with the m2 label
            (gc bd --rig blankslate create ... -l m2) and name them in the report.
        acceptance_criteria:
          - "the review is in the bead notes, story by story, with the §5.1 refusal table"
          - "the parallel loop wipe with full verify and the stale-fingerprint refusal were run and their output is in the notes"
          - "M1 is marked done in PRD §12 only if nothing new misses; findings are filed with -l m2"
          - "scripts/verify is green"
        files: [blankslate_prd.md, README.md]
        verification: ["scripts/verify"]
```

## Created Beads

| Key | Kind | Bead ID | Title |
|---|---|---|---|
| M1 | convoy | bs-896 | M1 — Safe CLI wipes: the full safety gate, the helper and protocol, the wipe engine, parallel jobs, history |
| G1 | bead | bs-56o | Gate — holder-stack walk (dm/LVM/LUKS/md), swap/holders/running-from refusals, snapshot v2, test-devices loop exception, Fingerprint::matches |
| E1 | bead | bs-skh | Wipe engine — RawDevice trait and Linux impl, quick/zero/random/multipass/discard, full and sampled verify, bad ranges, cancel, progress, fakes |
| G2 | bead | bs-wa7 | Verdict v2 — Wipeable/Blocked/Protected, Mounted/OpenBy/LargeNeedsAck blocks, bootable warnings, TooLarge and Optical reasons, display tag in MB |
| P1 | bead | bs-54t | Helper protocol v1 (JSON lines) and the helper's own gate — fresh snapshot, fingerprint re-check at Plan and at Start, spawn_helper via pkexec, polkit reference file |
| L2 | bead | bs-1c6 | CLI list/show on JSON schema 2, the device resolver, the exit-code table (5 = discovery/system), PRD §8 update; app renders Blocked, greyed read-only/no-medium, Optical |
| N1 | bead | bs-shn | Unmount through UDisks2 — Platform::unmount (zbus), blankslate unmount, the app's Unmount on the amber badge |
| J1 | bead | bs-9fa | blankslate wipe — job plan, confirmation (count/suffix, --yes --confirm, --ack-large), 5 s grace, helper session, live lines and --json, history.jsonl and blankslate history |
| R1 | bead | bs-g81 | Loop-device suite in verify (BLANKSLATE_LOOP_TESTS=1, test-devices) via the blankslate-loop wrapper, and the release build check |
| X | bead | bs-dbh | M1 exit review on loop devices — stories 1-9 and every §5.1 refusal with its fixture, measurements, findings filed for M2 |
