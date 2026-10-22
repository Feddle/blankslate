# bs-7h8: Gate: multi-device btrfs (and bcachefs) members of essential mounts (PRD §5.1 rule 2)

Design: `plans/m1-safe-cli-wipes/implementation-plan.md`, G1 section and cross-cutting rules. This file only records what
that design leaves open. Scope is `crates/core` (snapshot, walk, platform/linux, scrub, tests, fixtures). Stay out of
`crates/cli`, `app` and PRD §8 (L2 bs-1c6).

## The hole

mountinfo names one device for a btrfs mount. The other members appear in no mount, `slaves` or `holders`, so
`walk.rs` never reaches them and a USB member of an essential btrfs stays out of `SystemDisk`.

## Decisions

1. **Snapshot v3.** `SNAPSHOT_VERSION` 2 -> 3. New field `SystemSnapshot::btrfs: Vec<BtrfsFs>` with
   `#[serde(default, skip_serializing_if = "Vec::is_empty")]`, so every existing fixture parses and re-serialises
   byte for byte.
   `BtrfsFs { fsid: String, major_minor: String, members: Vec<String> }`:
   - `fsid`: from `/sys/fs/btrfs/<fsid>/`; scrubbed like other UUIDs (placeholder, same value same placeholder).
   - `major_minor`: the anonymous `0:NN` of the mount (the join key to `MountEntry::major_minor`). All subvolume mounts
     of one filesystem have different anonymous numbers, so the platform records one entry per mounted btrfs
     `major_minor`, each carrying the same member list.
   - `members`: kernel names of the member block devices, from the entries in `/sys/fs/btrfs/<fsid>/devices/`
     (each is a symlink to the block device; take the file name, partition names like `sdb1` included).
2. **Platform (linux.rs).** For each btrfs mount in mountinfo, find its fsid and read the members. Mapping mount to
   fsid: `/sys/fs/btrfs/<fsid>/` has no mount number, so match by member: the mountinfo source (resolved to a block
   name via `/dev/<name>` or its link) is in `devices/`. If that mapping or the sysfs read fails, record nothing for
   that mount (the walk then fails closed). Read-only; no `/dev/*` opened.
3. **Walk (walk.rs).** In `chain_of_mount`, when the mount's `fs_type` is `btrfs`: look up the entry by
   `major_minor`. If found, `walk_block` from every member plus the resolved source device. If not found (v1/v2
   fixture, unreadable sysfs): `chain.unresolved = true`, for **essential mounts only**. A non-essential mount never
   enters the walk (the walk starts from essential mounts, swap and running_from), so the btrfs data filesystem on
   two sticks stays out of `system`.
   - This applies to every caller of `chain_of_mount` (swap files and `running_from` on btrfs too), which is the
     right reading of rule 2: a swap file or executable on a multi-device btrfs lies on all its members.
   - **Single-device btrfs is unchanged only when its entry is present.** A single-device root with no `btrfs` entry
     in an old fixture would become unresolved. Those fixtures are checked in `fixtures_up_to_date`; any existing
     fixture with a btrfs mount gets its entry through the `tests/common` builders (the bead says a version bump with
     default; an old snapshot failing closed is the specified behaviour).
4. **bcachefs.** mountinfo's source is the member list joined with `:` (`/dev/sda:/dev/sdb`). Today
   `resolve_mount` finds none and `chain_of_mount` marks it unresolved: fail closed but refuses every device. Cheap
   exact fix, no snapshot change: in `chain_of_mount`, for `bcachefs`, split `source` on `:`, resolve each part by
   `dev_path()`/`has_link`, walk each; any part that does not resolve -> unresolved. Also drop `bcachefs` from the
   "names no block device" comment in `system_trace`. Covered the same way, with a fixture.
5. **Scrub.** `BtrfsFs.fsid` placeholder in `scrub.rs`; members are kernel names (kept, like `slaves`). Unit test that
   the original fsid does not appear in scrubbed output.
6. **Other multi-device filesystems.** zfs and md-less LVM are already covered (zfs unresolved, LVM by slaves). Not
   adding more; note that in the module docs.

## Tests

- Fixtures via `tests/common` builders (new `btrfs(...)` helper on snapshots), each a near miss:
  - `btrfs-raid1-root-with-stick`: `/` btrfs over internal NVMe + a USB stick member that mountinfo does not name.
    Stick is `Protected { SystemDisk { mounts: ["/"] } }`. Near miss: a second, unrelated stick is Wipeable.
  - `btrfs-single-root`: single-device btrfs `/` (unchanged result, entry present).
  - `btrfs-data-on-two-sticks`: btrfs at `/mnt` over two sticks: both `Blocked { Mounted }`, never SystemDisk.
  - `bcachefs-root-with-stick`: `/` bcachefs `/dev/nvme0n1p2:/dev/sdb`; stick is SystemDisk.
- Unit tests in walk.rs or `tests/verdict.rs`: btrfs root with no entry (v2 snapshot) -> `SystemUntraceable`;
  an entry whose member is missing from `block_devices` -> unresolved; bcachefs part that does not resolve -> unresolved.
- `tests/property.rs`: the generator gains multi-device btrfs essential mounts (members extra whole disks or
  partitions, source naming only the first) and a non-essential multi-device btrfs; the existing system/candidate
  assertions then cover it, plus `the_generator_covers_the_awkward_forms` counts the new form.
- Platform: parse test for the `/sys/fs/btrfs` reader against a temp-dir fake sysfs tree (std only; no `/dev/*`).
- `scripts/verify` green; report result and wall time.

## Risks

- Mapping an anonymous btrfs mount to its fsid by source-in-members is wrong when the source is a udev link that is
  not in the snapshot: result is no entry, fail closed. Acceptable.
- Existing fixtures with a btrfs essential mount flip to untraceable until regenerated; `BLANKSLATE_UPDATE_FIXTURES=1`.
- Wire/JSON schema 1 of the CLI is untouched (the new field is core-only); the bead's CLI/app neighbours stay out of it.

## Notes from implementation

- `btrfs_of` returns every entry for a mount's `major:minor` and the walk takes the union (a hand-made snapshot with two
  filesystems under one number must not pick one).
- The property generator covers essential multi-device btrfs only; the non-essential two-stick case is a fixture test.
  It showed that the other member of a mounted non-essential btrfs is Wipeable: filed as a follow-up bead.

## Progress

- [x] Snapshot: `BtrfsFs`, `btrfs` field, `SNAPSHOT_VERSION` 3, docs
- [x] Platform: read `/sys/fs/btrfs/<fsid>/devices/` per btrfs mount, fake-sysfs test
- [x] Walk: start from every member of an essential btrfs, fail closed without an entry
- [x] Walk: bcachefs `:`-joined sources
- [x] Scrub the fsid, with a test
- [x] Builders and fixtures (raid1 root with stick, single root, data on two sticks, bcachefs root)
- [x] Unit tests for the fail-closed cases
- [x] Property test: multi-device btrfs essential and non-essential mounts
- [x] `scripts/verify` green (49 s); commit citing bs-7h8 and PRD §5.1 (the land step rebases and pushes)
