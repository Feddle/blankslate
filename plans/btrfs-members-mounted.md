# bs-dyz: every member of a mounted btrfs is Blocked Mounted (PRD §5.2)

Bug: with `fixtures/snapshots/btrfs-data-on-two-sticks.json` (btrfs over sdb1+sdc1 mounted at /mnt, source
/dev/sdb1) sdb is `Blocked{Mounted [/mnt]}` but sdc is `Wipeable`. `discover` (partition `mount_points`) and
`classify::blocks_of` (the `Mounted` block) attribute a mount only to `resolve_mount(m)`. Design: the M1 plan's
bs-7h8 snapshot v3 `btrfs` list already carries the members; this uses it for mount attribution. No format change.

## Decisions

- One helper on `SystemSnapshot` (snapshot.rs): `pub(crate) fn mounted_on<'a>(&'a self, m: &'a MountEntry)
  -> Vec<&'a str>`: kernel names of the block devices a mount lies on = `resolve_mount(m).name` plus, for
  `fs_type == "btrfs"`, every member of `btrfs_of(m)`. Both call sites use it, so they cannot drift.
- `discover`: a partition's `mount_points` take mounts whose `mounted_on` contains its name (sorted, dedup as now).
- `classify::blocks_of`: the `Mounted` block takes mounts whose `mounted_on` intersects the disk's family names.
- A btrfs member that is a whole disk (no partition table) lands in the same family match; no special case.
- A mount with no `btrfs` entry stays attributed to its source only (unchanged; essential ones are already
  refused as unresolved by walk.rs).
- Out of scope: walk.rs (already walks every member), the helper (its O_EXCL open stays the backstop),
  scripts/host, any snapshot version bump.

## Files

- `crates/core/src/snapshot.rs`: `mounted_on`.
- `crates/core/src/discover.rs`, `crates/core/src/classify.rs`: use it.
- Tests: classify unit/integration test on `btrfs-data-on-two-sticks` (sdc Blocked Mounted [/mnt], sdb unchanged),
  discover test that sdc1's partition lists /mnt, a near miss (btrfs on sdb1+sdc1 unmounted or a stick with a
  different fs stays Wipeable), plus the raid1-root fixture still shows the stick Protected/Blocked as before.
- CLI insta snapshots `btrfs-data-on-two-sticks.*.snap` change (sdc now blocked); review the diff, accept only that.

## Risks

- Insta snapshots of other fixtures must not change; any other diff means the attribution is too broad.
  The `btrfs-raid1-root-with-stick` snapshots do change: sdb1 is now "mounted at /", correct since the root mount is on both members.
- `names` vs member naming: sysfs member names are kernel names (`sdc1`), same as `SnapBlock.name`.

## Progress

- [x] `SystemSnapshot::mounted_on` and its use in discover and classify
- [x] Tests: classify, discover, near misses
- [x] Update cli insta snapshots for btrfs-data-on-two-sticks and review the diff
- [ ] `scripts/verify` green; rebase, push
