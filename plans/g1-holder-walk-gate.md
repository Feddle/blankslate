# G1: holder-stack walk and hard refusals (bead bs-56o)

Feature: M1 G1 gate (PRD §4.2, §5.1 rules 2-5 and 7, §11). Run bead: bs-8s3. Branch `flow/bs-56o`, from e82ae75.

The design is `plans/m1-safe-cli-wipes/implementation-plan.md` ("Cross-cutting rules" and "G1"); this file only
records what that design leaves open and the decisions made. Acceptance criteria are the bead's.

## Scope fences

- E1 (bs-skh) owns `crates/helper`, `tests/cfg_guard.rs` and the workspace `Cargo.toml`. G1 touches none of them.
- No new dependencies. Nothing opens `/dev/*`. `scripts/host/` is not edited.
- **Decision: the `test-devices` feature is declared in `core` and `cli` only.** The helper crate has no dependency
  on core yet (P1 adds it), so a helper feature that forwards to `blankslate-core/test-devices` has nothing to
  forward to and would collide with E1's edits to `crates/helper/Cargo.toml`. P1 adds the helper line; I will
  name this in the report. The cli feature just forwards (`test-devices = ["blankslate-core/test-devices"]`).

## Design decisions

### Snapshot v2 (`snapshot.rs`, `platform/linux.rs`, `scrub.rs`)

`SNAPSHOT_VERSION = 2`. Each new field has a serde default; the 9 fixtures parse unchanged (a test asserts it).

- `SystemSnapshot.running_from: Vec<String>`: `major:minor` of the filesystems holding `/proc/self/exe`, the helper
  path and `$APPIMAGE`. Linux fills it by `stat`-ing those paths (`st_dev` split to major:minor via `MetadataExt`),
  with no `/dev` open. A path that cannot be resolved adds nothing here, but an unresolvable `/proc/self/exe` is a
  snapshot error, not an empty list (fail safe).
- `SnapBlock.dm: Option<DmInfo { name, uuid, kind }>`, `kind: DmKind { Crypt, Lvm, Other }`. Read from
  `/sys/block/dm-*/dm/{name,uuid}`; kind from the uuid prefix (`CRYPT-` is Crypt, `LVM-` is Lvm, else Other).
- `SnapBlock.md: Option<MdInfo { level, members }>` from `/sys/block/md*/md/{level}` and `slaves/`.
- `SystemSnapshot.swaps` stays `Vec<String>` (source of truth for old fixtures); add
  `swap_devices: Vec<String>` holding the swaps resolved to `major:minor` by the platform (resolution of a
  `/dev/<name>` path against the snapshot's own block list is also done in `classify`, so a snapshot with only
  `swaps` still works).
- `scrub`: dm names and uuids already have a leak test; extend placeholders to `dm.name`, `dm.uuid`, md members
  (mapped through the same placeholder table as block names) and `running_from` (major:minor are kept only when they
  match a kept block, else dropped). Extend the "no original value survives" test.

### Gate (`classify.rs`, `snapshot.rs`, `model.rs`)

- `SystemSnapshot::system_disks` becomes a walk: from each essential mount's block, a worklist over `slaves` (dm,
  LVM, LUKS, md, partitions) and `parent`, collecting whole disks, plus the existing loop-backing-file follow. Depth
  and visited-set bounded (cycle in a malformed snapshot must terminate and stay protective). Unknown
  `major:minor` on an essential mount is not "safe": it keeps the existing fail-safe (all loop-backed media).
- New `Reason` variants: `Swap`, `InUse { holders: Vec<Holder> }` (`Holder { kind: HolderKind, name }`,
  `HolderKind { Lvm, Md, Luks, DeviceMapper, Other }`), `RunningFrom`. Serde tag format unchanged (`reason`). G2
  reworks the verdict wrapper; G1 only adds reasons to the existing `Protected { reason }`, keeping JSON schema 1
  insta snapshots for existing reasons byte-identical (new variants appear only for new fixtures).
- Order of checks (first hit wins, most severe first): `SystemDisk`, `RunningFrom`, `Swap`, `InUse`, `Virtual`,
  `NotRemovable`, `NoMedium`, `ReadOnly`, else `Candidate`. A holder on the disk or any of its partitions counts;
  a holder that is itself the system disk chain is `SystemDisk`, not `InUse`.
- Mounted partitions of a stick that are not essential are not G1's concern (G2 `Mounted` block).
- Rust files that name the old gap (module comment in `classify.rs`, comment on `holders`/`slaves`, `swaps`) get
  updated.

### test-devices (`discover.rs`)

With the feature on, `transport_of` returns `Usb { speed_mbps: None }` for a loop device whose `loop_backing_file`
starts with `/var/lib/blankslate-loop/` (prefix match on the path component, so `/var/lib/blankslate-loop-x/` does
not match, and `..` components are rejected). `media_of` then yields `UsbStick`. Everything else loop stays
`Virtual`. The wrapper loop must still pass through the holder walk and the system-disk rules like any stick.
Tests run with `--features test-devices` for the feature cases and default features for the "both Virtual" case;
`scripts/verify` runs the default set, so I add a second invocation only if verify allows it. Otherwise a
`#[cfg(feature)]` test pair is exercised by `cargo test -p blankslate-core --features test-devices` in my notes and
in the progress log; I will not edit `scripts/verify` (confirm before touching it).

### Fingerprint::matches (`model.rs`)

`matches(&self, other: &Fingerprint) -> Result<(), FingerprintDiff>`; `FingerprintDiff { field: &'static str }`
(plus `Display`), comparing every field in struct order: transport, bus_path, vendor, model, serial,
capacity_bytes, logical_sector, physical_sector, by_id, sysfs_path. Never the display tag. `Serialize`/`Type` is not
needed yet (P1 decides the wire form). Two serial-less sticks on one bus path with different `sysfs_path` or
capacity do not match; if every field is identical they are indistinguishable by design, and a test pins that the
diff names the first differing field.

## Fixtures (built through `tests/common`, each with a near miss that stays `Candidate`)

1. md member stick: stick partition is a slave of an active md array. Near miss: array stopped (no holder).
2. swap on stick. Near miss: swap on another disk.
3. LVM PV in an active VG on stick. Near miss: VG deactivated (no holder).
4. open, non-essential LUKS mapping on stick (`InUse`, kind Luks). Near miss: closed mapping.
5. running-from stick. Near miss: running from another disk.
6. two serial-less sticks on one bus path (matches diff test).
7. `luks-root-on-usb`: flip `luks_root_on_usb_is_a_candidate_until_m1` to `Protected(SystemDisk)`; rename the test.

Fixtures are generated JSON files in `fixtures/snapshots/` from the builders (not captured from the host), reviewed
by eye for leaks.

## Property test

`tests/property.rs` generator gains random layers between each essential mount and its disks: dm-crypt, LVM LV on
a PV partition, md array over one or two members, stacked up to depth 3. Assertion: every disk reachable from an
essential mount via slaves/parent is never `Candidate`. Fixed seed stays; iterations stay at 2,000. Also a
cycle case (a slave loop) must terminate.

## Risks

- A walk that follows `slaves` but misses a holder kind the kernel exposes some other way (e.g. multipath, bcache).
  Mitigation: any block with `holders` non-empty on a stick is `InUse` whatever its kind (kind `Other` if unknown),
  so unknown stacking fails safe.
- `running_from` stat on a path inside a bind mount or overlay gives an anonymous device (`0:NN`). Resolved through
  `resolve_mount` and the same source-based fallback as essential mounts; unresolved means the list is empty only if
  nothing could be learned, which raises the snapshot error above.
- Changing `Reason` affects `app/` bindings (tauri-specta) and CLI schema 1. Regenerate bindings and keep UI
  rendering generic; no new UI work (invariant 3). If the TypeScript union needs a case for `check` to pass, add
  only the minimum and note it.
- E1 runs in parallel and edits the workspace `Cargo.toml`; I add the core/cli `[features]` blocks in their own
  crate manifests only, so the rebase should be clean.

## Test plan

`cargo test -p blankslate-core` (unit + fixtures + property), the same with `--features test-devices`, then
`scripts/verify` (report result and wall time). Landing: rebase onto origin/main, re-run verify if the rebase
brought commits, push to main.

## Plan review decisions (bs-77w; these supersede the text above where they differ)

1. **One walk.** `walk.rs` has one function, block -> every device reached via `slaves`, `parent` and loop backing
   files, used for essential mounts, every `swaps`/`swap_devices` entry and every `running_from` entry. Fixtures
   `swap-lv-over-stick` and `running-from-luks-over-stick`, each with a near miss.
2. **Swap resolution.** Device path or udev link (`DEVLINKS`, so `/dev/mapper/x`), else a swap file through
   `mount_containing` -> `resolve_mount`. An unresolvable entry fails closed: every device is `Swap`. Tests cover
   `swaps` only, `swap_devices` only, a swap file on the stick and on `/`, and an unresolvable entry.
3. **No depth bound; fail closed.** The visited set ends every walk. A `slaves`/`parent` name missing from the
   snapshot, or an essential mount whose `/dev/...` source no block device carries, makes the chain `unresolved`:
   every device is `Protected(SystemDisk)` naming those mounts (unresolved swap: `Swap`; unresolved running_from:
   `RunningFrom`). A test for each, and one for a cycle.
4. **Insta diffs are expected.** In `nvme-luks-laptop`, dm-0 and dm-1 are system and `nvme0n1`'s mounts become
   `/`, `/boot`, `/boot/efi`; `luks-root-on-usb`'s stick flips. Every intermediate dm/md node is a protected chain
   member. The CLI snapshots for those two fixtures change and were reviewed line by line; no other existing one.
5. **Fixtures stay byte-identical.** New fields use `skip_serializing_if` (empty/None); `default_version()` is 1
   (a snapshot with no `version` is v1) and `SNAPSHOT_VERSION` is 2 for live snapshots and the new fixtures. Only
   the `note` text of the two flipped fixtures changed. A test pins that a v1 snapshot has no `running_from` or
   dm data, so those refusals are inactive for it.
6. **`test-devices`.** `is_wrapper_backing_file` is always compiled and unit-tested; the feature only gates its use
   in `transport_of`. `scripts/verify` gains a clippy and a test step with the feature on (the script is not
   `scripts/host`). New `tests/feature_guard.rs`: off by default, mentioned only by the crates that define it, never
   by the app or a release path. A comment on bs-54t carries the helper's feature line.
7. **`running_from`.** `LinuxPlatform { helper_path: Option<PathBuf> }`, default the `blankslate-helper` next to
   `current_exe` (P1 overrides it with `with_helper_path`). `/proc/self/exe` unreadable is a snapshot error. The
   gate looks the number up as a block device, then as a mount (`resolve_mount`'s source fallback for anonymous
   devices); an overlay root gets the all-loop-backed-media fail-safe; nothing found is unresolved. `split_dev`
   is hand-coded with glibc's formula and unit-tested on known values.

Known limit, filed as a follow-up: on btrfs with nested subvolumes `stat` can return an anonymous device number no
mountinfo line carries; `running_from` is then unresolved and the gate refuses every device (safe, not useful).

## Progress

- [x] Snapshot v2: `running_from`, `dm`, `md`, `swap_devices`, version bump, 9 old fixtures still parse
- [x] Linux platform fills the v2 fields (sysfs reads only)
- [x] Scrub rules extended and the leak test covers the new values
- [x] Stack walk in `system_disks` (bounded, cycle-safe)
- [x] `Reason::Swap`, `InUse { holders }`, `RunningFrom` and `classify` order
- [x] `test-devices` feature in core and cli, wrapper-loop rule, both-ways tests
- [x] `Fingerprint::matches` and `FingerprintDiff`, serial-less pair test
- [x] Fixtures 1-6 with near misses
- [x] `luks-root-on-usb` flip to `Protected(SystemDisk)`
- [x] Property test with dm/LVM/md layers
- [x] App bindings and CLI snapshots still green; docs/comments naming the old gap updated
- [x] `scripts/verify` green; rebase and push to main
