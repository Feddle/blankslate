# G2: Verdict v2 (bs-wa7; PRD §4.1, §4.2, §5.1.5, §5.2)

Design: `plans/m1-safe-cli-wipes/implementation-plan.md` section "G2" (not restated). Spec bead: bs-wa7. Plan bead: bs-0jx.
Scope guard: stay out of `crates/helper`, `tests/cfg_guard.rs` and the workspace `Cargo.toml` (E1 bs-skh runs beside this).
No new dependencies.

## Decisions the design leaves open

- **Model** (`model.rs`): `Verdict { Wipeable { warnings }, Blocked { blocks, warnings }, Protected { reason } }`, internally
  tagged `verdict`, snake_case. `Block { Mounted { mount_points }, OpenBy { processes }, LargeNeedsAck { capacity_bytes } }`
  (tag `block`), `Warning { EfiSystemPartition, IsoHybrid, LinuxRoot { fs } }` (tag `warning`), `OpenProcess { pid, comm }`.
  `Reason` gains `SystemUntraceable { mounts }`, `TooLarge { capacity_bytes }`, `Optical`. `Candidate` is renamed `Wipeable`
  everywhere in core, CLI, app (Rust, bindings, TS).
- **Rule order in `classify`** (protected always wins, then blocks, then warnings):
  1. `SystemDisk { mounts }` if the disk is in an essential chain.
  2. `SystemUntraceable { mounts }` if any essential chain is unresolved (review 3): still refuses every device, but the text is true.
  3. `RunningFrom`, `Swap` (as G1).
  4. Non-removable transport (review 4): `Optical` for `Virtual(Optical)`, else `Virtual`, else `NotRemovable`, all before `InUse`.
  5. `InUse` (holders), `NoMedium`, `ReadOnly`, then `TooLarge` (> 4 TB, decimal: 4e12 bytes; exactly 4 TB is not too large).
  6. Blocks: `Mounted` (any mount of the disk or a partition; the essential ones were already refused above),
     `OpenBy` (processes with an fd on the disk or a partition), `LargeNeedsAck` (> 512 GB, decimal, and <= 4 TB).
  7. Warnings, collected for both Wipeable and Blocked: `EfiSystemPartition` (a partition with `ID_PART_ENTRY_TYPE`
     c12a7328-f81f-11d2-ba4b-00a0c93ec93b), `IsoHybrid` (disk `ID_FS_TYPE` iso9660 with a partition table, `ID_PART_TABLE_TYPE` set),
     `LinuxRoot { fs }` (a partition whose `ID_PART_ENTRY_TYPE` is a Linux root GUID, with its `ID_FS_TYPE` as `fs`;
  a plain ext4 data partition does not qualify).
  Blocks and warnings are sorted and deduplicated for stable output.
- **Snapshot** (`snapshot.rs`): still version 2 (G1 has not shipped a release; fields are serde-defaulted and skipped when empty,
  so every fixture re-serialises unchanged). New `open_by: Vec<OpenBy { major_minor, pid, comm }>`; `UDEV_ALLOWLIST` gains
  `ID_PART_ENTRY_TYPE` and `ID_PART_TABLE_TYPE`. `scrub.rs` keeps them (no identifying value).
- **Linux capture** (`platform/linux.rs`): `open_by` from `/proc/<pid>/fd/*`: `fs::metadata` on each link (a stat, not an open;
  `rdev` of block-device targets) and `comm` from `/proc/<pid>/comm`. Unreadable `/proc/<pid>/fd` (other users) is skipped:
  not visible means not listed (design). Nothing opens `/dev/*`.
- **Display tag**: `size_label` prints decimal MB below 1 GB (one decimal under 9.95 MB, whole MB above; 4096 bytes reads
  `0.0 MB`, never `0.0 GB`). The tag already calls `size_label`; snapshot tests cover it.
- **CLI and app**: smallest compile-keeping change. CLI `list` puts `Wipeable` in `removable`, `Blocked` and `Protected` in
  `protected` (L2 reshapes this for schema 2); text output prints `Wipeable` / `Blocked`. App: bindings regenerate, TS `candidate`
  becomes `wipeable`, `blocked` is rendered as a protected row with its first block as the reason text. insta snapshots are
  re-accepted and reviewed.

## Tests

- Table tests in `classify.rs` or `tests/fixtures.rs`, one row per new block, reason and warning, over `tests/common` builders;
  new fixtures only through the builders (mounted stick, 600 GB, 6 TB, sr0, open-by, EFI/ISO/root stick, untraceable chain,
  non-removable with LVM holders).
- Protected-wins-over-blocked table (a mounted stick with swap, a 6 TB mounted disk, etc).
- `tests/property.rs`: counts `Blocked` as not wipeable; invariant unchanged.
- Unit tests: `size_label` MB, `Fingerprint`/tag for a 4096-byte device; `parse` of the open-by capture helper on a temp dir tree.
- `scripts/verify` green.

## Risks

- Existing fixture expectations change (a mounted stick was `Candidate`; a virtual disk with holders was `InUse`): update with a
  one-line reason each, no weakening of protected cases.
- `LinuxRoot` detection must not fire on an ordinary data stick formatted ext4; it needs the GPT root GUID.
- The JSON shape of schema 1 changes under the rename; documented in the commit, L2 owns the final schema.

## Resume (flow run bs-e51, 2026-10-22)

The first run's work is kept (82d71b7, 012a00a, 95840a9 on 25169d3, verify green). This run starts from it and adds:

- **Rebase onto origin/main 29dd169** (P1 landed). `crates/helper/src/gate.rs` `admit` is an exhaustive match on `Verdict`: `Wipeable` passes,
  `Blocked` passes only when every block is `LargeNeedsAck` and `ack_large` is true, `Protected` is refused (a refusal carries the
  helper's own verdict). Rename `Candidate` in the helper and its tests. Add `tests/session.rs` cases: `Blocked(Mounted)` refused,
  `Blocked(LargeNeedsAck)` refused without `ack_large` and admitted with it (via builders; no `/dev/*`). The earlier "stay out of
  crates/helper" guard no longer applies (E1 and P1 are landed).
- **Review findings from bs-xro (answer each by number in the report):**
  1. LinuxRoot: decision is to accept and document. The root-GUID rule stays so a plain ext4 data stick never warns; a doc comment on
     the rule and a line in the plan say the generic Linux-data GUID and MBR 0x83 are not signals; EfiSystemPartition covers most
     bootable sticks. Filed as a note for L2/M2 if a looser signal is wanted.
  2. Make the yielding path testable: split the stat-to-`OpenBy` step into a function over `(is_block, rdev, comm)` and unit-test
     `split_dev` against known `makedev` values (8:16, 259:1, large minors) and the block/non-block branch.
  3. Add Playwright cases in `app/e2e/display.spec.ts` for `verdictBadge` blocked, `blockText`, the three new reason texts and
     `groupDevices` placing Blocked in removable.
  4. `DeviceCard.svelte`: per-block hint (LargeNeedsAck says it needs an acknowledgement, not a refresh); `blockText` renders
     `capacity_bytes` instead of "512 GB". L2 (bs-1c6) owns the real treatment; note it there.
  5. Correct the usb-hdd-6tb note in `tests/common/mod.rs` and `fixtures/snapshots/usb-hdd-6tb.json` (Protected(TooLarge)).
  6. Remove the dead `mb.round() < 1000.0` branch in `size_label` and fix its comment; keep the 999.5-999.9 MB boundary test.

## Progress

- [x] Model: Verdict, Block, Warning, OpenProcess, new Reasons; rename Candidate to Wipeable in core
- [x] Snapshot: `open_by`, udev allowlist additions, scrub check
- [x] Linux capture of `open_by` from `/proc/*/fd` (stat only) with a unit test
- [x] Classify: new rule order, SystemUntraceable, non-removable-before-InUse, TooLarge, Optical, blocks, warnings
- [x] `size_label` MB and display tag tests
- [x] Builders and table tests for every new block, reason and warning; protected-wins table
- [x] Property test counts Blocked as not wipeable
- [x] CLI and app rename (bindings, TS, insta snapshots)
- [x] Rebase onto origin/main (29dd169); helper `gate.rs` admit on the new Verdict, session tests for Blocked
- [x] Review 1: document the LinuxRoot rule (accept)
- [x] Review 2: testable open_by yielding path and `split_dev` tests
- [x] Review 3: Playwright tests for the new TS branches
- [x] Review 4: DeviceCard per-block hint, `blockText` renders capacity; note to L2
- [x] Review 5: usb-hdd-6tb notes
- [x] Review 6: dead branch in `size_label`
- [ ] `scripts/verify` green; rebase, push to main
