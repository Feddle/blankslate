# bs-z5ey: members of a mounted non-essential multi-device bcachefs are Blocked Mounted

Work bead bs-z5ey (flow bs-0v3n); PRD §5.2. Design context: plans/m1-safe-cli-wipes/implementation-plan.md (G1 walk,
bs-dyz btrfs members). Scope: `crates/core/src/snapshot.rs`, `crates/core/src/walk.rs`, their tests.

## Problem

A bcachefs mount's source is its devices joined with `:` (`/dev/sdb1:/dev/sdc1`). `resolve_mount` matches no block
device against the joined string, so `mounted_on` returns nothing: neither member lists the mount, classify gives no
`Blocked Mounted`, and a non-essential bcachefs at `/mnt` leaves both sticks Wipeable. `walk.rs::chain_of_mount`
already splits the source for essential mounts.

## Approach

- `snapshot.rs`: add `pub(crate) fn bcachefs_members<'a>(&'a self, m: &'a MountEntry) -> Option<impl Iterator<Item =
  (&'a str, Option<&'a SnapBlock>)>>`-shaped helper, or simpler and in the style of `btrfs_of`: a
  `pub(crate) fn bcachefs_devices<'a>(&'a self, m: &'a MountEntry) -> Vec<(&'a str, Option<&'a SnapBlock>)>`
  that is empty unless `fs_type == "bcachefs"` and the source contains `:`, else one `(part, block lookup by
  dev_path or udev link)` per part. This is the one place the `:` split lives.
- `mounted_on`: for a bcachefs mount, extend the names with each resolved member's `name` (unresolved parts add
  nothing: an unknown device is not one of ours to block; the walk already refuses essential mounts on it).
- `walk.rs::chain_of_mount`: replace its inline split with `bcachefs_devices`, keeping behaviour (a `None` block sets
  `chain.unresolved`, then return the chain).
- Mounted attribution then reaches classify (`classify.rs:125`) and discover's partition/disk mount lists
  (`discover.rs:188,205`) without edits there.

## Decisions

- Single-device bcachefs (no `:`) is unchanged: `resolve_mount` by source already works.
- No snapshot change, no SNAPSHOT_VERSION bump, no new fixture: the split is of data already in mountinfo.
- No new dependency.

## Risks

- `a:b` where a part is a udev link: handled by `has_link`, same as the walk.
- Duplicate names in `mounted_on` (a member also matched by `resolve_mount`): harmless, callers use `contains`/`any`.

## Tests (crates/core/tests/fixtures.rs, beside `a_bcachefs_source_lists_every_member`)

- Use `bcachefs-root-with-stick` with the root mount moved to `/mnt` (non-essential): sdb is `blocked_mount("/mnt")`
  and the internal-disk member's partition lists the mount.
- Near misses: a source naming only `/dev/sda2` leaves sdb wipeable; a ghost member (`/dev/sda2:/dev/ghost`) does not
  block sdb; the same mount at `/` stays `system`.
- Keep the existing walk tests green (behaviour of `chain_of_mount` unchanged).

## Progress

- [x] snapshot.rs: `bcachefs_devices` helper and `mounted_on` bcachefs branch
- [x] walk.rs: `chain_of_mount` uses the shared helper
- [x] tests in fixtures.rs (positive, near misses, essential case)
- [ ] scripts/verify green; rebase onto origin/main; push
