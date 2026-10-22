# bs-4x7e: a /dev/fuse-sourced mount must not refuse every device

Work bead: bs-4x7e (from bs-6ef review 1; same family as bs-1v7). Plan bead: bs-rn54. PRD §5.1 (RunningFrom, fail closed).
Scope: `crates/core/src/walk.rs`, the running_from path in `crates/core/src/platform/`, and their tests. J1 and N1 run beside this.

## Problem

`Walk::chain_of_mount` sets `unresolved` for any mount whose source starts with `/dev/` and matches no block device.
libfuse's default fsname is `/dev/fuse`, so a caller exe (bs-6ef) or any running_from entry on such a mount makes
every device a `RunningFrom` refusal. `a_caller_on_a_dev_fuse_mount_refuses_everything_until_bs_4x7e_is_fixed` (now `a_caller_on_a_dev_fuse_mount_adds_no_refusal`) in
`crates/core/tests/fixtures.rs` states the current verdict.

## Decision

`/dev/fuse` is the FUSE control node, not a block device: a mount with source exactly `/dev/fuse` and fs_type `fuse` or
`fuse.*` names no block device, so it is treated like tmpfs/overlay: no `unresolved`, an empty chain. Narrow on purpose:

- `fuseblk` is excluded: its source is the real block device (ntfs-3g), so a non-matching one stays unresolved.
- Any other `/dev/...` source that matches no block device (`/dev/sdz9`, `/dev/fuse2`, `/dev/mapper/gone`) stays
  unresolved, as does `/dev/fuse` under a non-fuse fs_type.
- The rule is one helper (`is_fuse_control(m)`) in `chain_of_mount`: such a source is not "a `/dev/` source that
  names no disk", so it falls to the same failsafe arm as tmpfs (review 3). An essential mount on it stays unresolved
  in `system_trace` (review 1), as before.

Accepted limit (documented in the walk.rs module comment): a FUSE filesystem backed by a file on a stick is not traced,
as with tmpfs; the loop-file case that is traced is only loop devices.

## Tests

- Flip the existing test to `a_caller_on_a_dev_fuse_mount_adds_no_refusal` (verdict equals the verdict without the entry).
- Near misses, each still `Protected(RunningFrom)`: `/dev/fuse` with fs_type `ext4`; `fuseblk` with an unknown
  `/dev/sdz9`; `/dev/fuse2` with `fuse`.
- A fuse caller plus a real running_from stick entry still refuses the stick.

## Progress

- [x] walk.rs: helper for "fuse control source", used in chain_of_mount and system_trace; update module doc comment
- [x] flip the existing fixtures.rs test and add the near-miss tests
- [x] scripts/verify green (1m37s); rebase onto origin/main; push (land step)
