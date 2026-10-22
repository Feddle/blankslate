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
     `LinuxRoot { fs }` (a partition carrying a Linux root-type GUID or an `ID_FS_TYPE` ext4/btrfs/xfs/f2fs with a not-essential mount
     is NOT enough: use the GPT root GUIDs plus the fs type of that partition).
  Blocks and warnings are sorted and deduplicated for stable output.
- **Snapshot** (`snapshot.rs`): still version 2 (G1 has not shipped a release; fields are serde-defaulted and skipped when empty,
  so every fixture re-serialises unchanged). New `open_by: Vec<OpenBy { major_minor, pid, comm }>`; `UDEV_ALLOWLIST` gains
  `ID_PART_ENTRY_TYPE` and `ID_PART_TABLE_TYPE`. `scrub.rs` keeps them (no identifying value).
- **Linux capture** (`platform/linux.rs`): `open_by` from `/proc/<pid>/fd/*`: `fs::metadata` on each link (a stat, not an open;
  `rdev` of block-device targets) and `comm` from `/proc/<pid>/comm`. Unreadable `/proc/<pid>/fd` (other users) is skipped:
  not visible means not listed (design). Nothing opens `/dev/*`.
- **Display tag**: `size_label` reads MB below 1 GB (`4.1 kB`-style is not needed; 4096 bytes reads `0 MB`... see tests: decimal MB with one
  decimal under 9.95 MB, whole MB above, 0.0 MB floor never printed as "0 GB"). The tag already uses `size_label`.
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

## Progress

- [ ] Model: Verdict, Block, Warning, OpenProcess, new Reasons; rename Candidate to Wipeable in core
- [ ] Snapshot: `open_by`, udev allowlist additions, scrub check
- [ ] Linux capture of `open_by` from `/proc/*/fd` (stat only) with a unit test
- [ ] Classify: new rule order, SystemUntraceable, non-removable-before-InUse, TooLarge, Optical, blocks, warnings
- [ ] `size_label` MB and display tag tests
- [ ] Builders and table tests for every new block, reason and warning; protected-wins table
- [ ] Property test counts Blocked as not wipeable
- [ ] CLI and app rename (bindings, TS, insta snapshots)
- [ ] `scripts/verify` green; rebase, push to main
