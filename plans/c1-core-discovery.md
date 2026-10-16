# Plan: M0 C1 core (bead bs-hov)

Feature: `blankslate-core` device model, `Platform` trait, `LinuxPlatform`, pure `discover` / `classify`, fixture
snapshots, and the hidden `capture-snapshot` CLI subcommand. Spec: PRD §3.3, §4, §5.1 (read-only subset), requirements
stories 2, 3, 5. The design is `plans/m0-scaffold/implementation-plan.md` section "C1"; this file only records what that
leaves open, the decisions, and the progress checklist. Scope: `crates/core`, `fixtures/snapshots/`, `crates/cli`
(one hidden subcommand). Not `app/`. Nothing opens `/dev/*`.

## Plan-review answers (bs-egk), decisions that supersede the first draft

1. **Mount-to-disk resolution.** A `MountEntry` carries `major_minor`, `root`, `mount_point`, `fs_type`, `source`,
   `super_options`. `resolve_mount` finds the block device by (a) major:minor, else (b) `source` equal to a block device's
   `/dev/<name>` or one of its `DEVLINKS` (anonymous 0:NN devs: btrfs, zfs-less, overlay). Bind mounts and subvolumes
   (`root != "/"`) resolve the same way. Loop devices record `loop_backing_file` in the snapshot; a mount resolving to a
   loop device (squashfs live root) is followed: the longest mount-point prefix of the backing file gives the medium
   mount, which is resolved in turn (depth <= 4). Live-medium mount points (`/cdrom`, `/run/live/medium`,
   `/run/initramfs/live`, `/lib/live/mount/medium`, `/isodevice`) are essential mounts too. The live fixture is a casper
   layout: overlay `/` (source `overlay`, dev 0:NN), squashfs on `loop0`, backing file `/cdrom/casper/filesystem.squashfs`,
   USB at `/cdrom`.
2. **Property test** has independent ground truth: the generator builds a machine description (which disk holds `/`, in what
   form) and emits both the snapshot and the expected set of system disks; it never calls classify's resolver. Forms:
   major:minor, source-only anonymous dev, bind mount / subvolume (`root != "/"`), root on a whole disk with no partition
   table, `nvme0n1p2` / `mmcblk0p1` / `sdb2` names, live loop-backed medium. Near-miss: a stick mounted at `/media/x` with
   no essential mount stays Candidate. 2000 iterations, fixed seed `0x_B1A2_C3D4`, std-only xorshift; the failing case's
   seed index is printed.
3. **Fail-safe.** `Candidate` needs positive evidence: transport `Usb`/`SdMmc` and capacity > 0 and not read-only and no
   essential mount. `snapshot()` returns `Err(Error::Incomplete)` when mountinfo is unreadable/empty or has no `/` entry.
   A block device udev has not initialised (`SnapBlock.udev_initialized == false`, no `ID_BUS`/`ID_FS` data yet) is
   skipped by `discover` (it reappears on the next change event). Unit tests for both.
4. **SD vs eMMC.** One rule: sysfs `device/type` (`SnapBlock.device_type`) `"SD"` => `Transport::SdMmc`; `"MMC"` =>
   `Transport::Emmc` (not removable). `mmcblkNbootM` and `mmcblkNrpmb` are not listed by `discover`. A USB optical drive
   (`ID_CDROM=1` or `sr*`) resolves to `Virtual(Optical)` before `Usb`. Fixtures 7 (eMMC with boot partitions) and 8
   (6 TB USB HDD, Candidate: the 4 TB refusal is PRD 5.2, not C1) are added.
5. **Empty slot is not a verdict.** `discover` returns only devices with media (capacity > 0). `empty_slots(&SystemSnapshot)
   -> Vec<EmptySlot>` is separate (removable == 1, size == 0, Usb or SdMmc transport); no `Reason::EmptySlot`. Defensive:
   `classify` of a zero-capacity device returns `Protected(Reason::NoMedium)` so no size-0 device is ever Candidate; the
   variant is unreachable through `discover`.
6. **Fingerprint follows PRD 4.2:** `Fingerprint { transport, bus_path, vendor, model, serial, capacity_bytes,
   logical_sector, physical_sector, by_id, sysfs_path }`, `#[derive(PartialEq, Eq)]`. Display tag: vendor + model (fall
   back to "USB device"/"SD card"/"Disk"), decimal GB/TB, then `...` + last 4 alphanumerics of the serial; with no serial,
   4 hex digits of an FNV-1a hash of bus path + capacity (stable, not the bus path tail).
7. **Types and dependencies.** Byte counts are `u64`, serialised as JSON numbers (exact below 2^53, about 9 PB) and
   exported to TypeScript as `number` through `#[specta(type = f64)]` on those fields; that is C1's decision and L1 schema 1
   / U2 inherit it. Pin `specta = "=2.0.0-rc.25"` (the version `tauri-specta 2.0.0-rc.25` uses; U1 has no tauri-specta
   dependency, so nothing to match yet), recorded in the bead. `serde_json` is a dev-dependency of core; CLI has `clap`
   and `serde_json`.
8. **watch.** `watch(&self, tx: std::sync::mpsc::Sender<PlatformEvent>) -> Result<WatchHandle>`; `PlatformEvent::{Changed,
   Error(String)}`. The thread builds the `MonitorSocket` itself (not `Send`), loops: drain events, `sleep(50 ms)`, check the
   stop flag; stop latency about 50 ms. If the monitor fails it sends `Error` and ends. A pure `Debouncer` struct driven by
   explicit millisecond timestamps coalesces bursts (150 ms quiet window) and is unit-tested (burst of 4 => one Changed).
   A start/drop-joins test skips when the netlink socket cannot be opened.
9. **Scrub** is a pure function in `core::scrub` (outside `platform/`), allowlist-based: unknown udev keys are dropped;
   serial, WWN, UUIDs, labels, DEVLINKS entries, mount points, sources, swap paths and backing files map to consistent
   placeholders (same value => same placeholder, so links stay in step); essential mount points are kept. CLI flag `--raw`
   disables it. Test: scrubbed JSON contains none of the original values.
10. **Fixtures.** `SystemSnapshot { version: u32 (serde default 1), note: Option<String>, ... }`, no `deny_unknown_fields`
    (M1 adds fields; defaults keep fixtures valid). `SnapBlock` has `holders`/`slaves` name lists (data only, no walk). A
    checked-in generator test helper (`crates/core/tests/common/`) mutates a base snapshot to build non-captured fixtures
    and a test (`fixtures_up_to_date`) compares its output with the committed JSON; only the VM fixture is a real capture.
11. **LUKS/LVM-on-USB gap** is documented in `classify` docs and the bead; fixture `luks-root-on-usb` asserts the current
    `Candidate` result with a comment that M1 must flip it; an M1 bead for the holder walk is filed.
12. **Smaller.** Live test: the disk whose major:minor backs `/` is `Protected(SystemDisk)` with `/` in its mounts; it prints
    the disk or the skip reason, and the `--nocapture` output goes in the bead. `Partition { name, fs_type, label,
    capacity_bytes, mount_points }` is part of `Device`. `classify` is called on whole disks only; the fixtures include
    partitions.

## Decisions (first draft; the review answers above supersede where they differ)

**Dependencies** (all named by the PRD §3.2 / the M0 plan; nothing else): core gets `serde` (derive), `serde_json`,
`specta` (derive, `Type`), `udev`, a small hand-written `Error` enum (no `thiserror`).
CLI gets `clap` (derive) and `serde_json`. `insta`, `tokio` are not needed in C1 (`insta` is L1's). Exact `specta`
version is whatever U1/`tauri-specta` needs; check `app/src-tauri/Cargo.toml` and the lockfile on U1's branch before
choosing, and match it, so the second lander does not fight a version split. If `specta`'s derive needs a feature flag
for `u64`/bigint export, enable it in core and note it. Anything beyond this list: stop and escalate.

**Snapshot is raw OS facts, not a pre-digested device list** (invariant 4). `SystemSnapshot` holds:
- `block_devices: Vec<SnapBlock>`: one per `/sys/block/*` entry and each child in `/sys/class/block` (kernel name,
  parent, `size` sectors, `removable`, `ro`, `queue/logical_block_size`, `queue/physical_block_size`, `dev` major:minor,
  sysfs path, and the udev property map: `ID_BUS`, `ID_VENDOR`, `ID_MODEL`, `ID_SERIAL_SHORT`, `ID_PATH`, `ID_FS_*`,
  `ID_FS_LABEL`, `DEVLINKS`, `ID_DRIVE_FLASH_SD`, `ID_CDROM`, `DEVTYPE`; stored as a `BTreeMap<String,String>` so fixtures
  diff stably),
- `mounts: Vec<MountEntry>` from `/proc/self/mountinfo` (mount id, major:minor, root, mount point, fs type, source),
- `swaps: Vec<String>` from `/proc/swaps` (kept in the snapshot now; C1's classify does not use it, M1 does),
- `usb_speed` and the bus path come through udev/sysfs (`ID_PATH`, `speed` attribute of the USB ancestor), stored on
  `SnapBlock` as `usb_speed_mbps: Option<u32>`.
No `/dev/*` is read: device identity uses sysfs `dev` (major:minor) to match mountinfo entries, never `stat` on a node.

**Module layout** (`crates/core/src/`): `model.rs` (types), `snapshot.rs` (`SystemSnapshot` and friends, plain data),
`discover.rs`, `classify.rs`, `error.rs`, `platform/mod.rs` (trait + `current()` constructor), `platform/linux.rs`
(the only place with `udev` and `/sys`/`/proc` reads). `platform/mod.rs` holds the `cfg(target_os = "linux")` gate on
`mod linux`; every Linux read, sysfs/mountinfo/swaps *parser* included, lives under `platform/`, but the parsers
(`parse_mountinfo`, `parse_swaps`) take `&str`, so they are unit-tested without a filesystem. `discover.rs` and
`classify.rs` must stay free of `cfg`. The cfg_guard test already enforces it.

**Types.** As in the M0 plan's C1 section, plus:
- `Fingerprint { transport, bus_path, vendor, model, serial: Option<String>, capacity_bytes, logical_sector,
  physical_sector }` (PRD §4.2). `display_tag` = `"<Vendor> <Model> <size> · …<last 4
  of serial or bus path>"`, size in decimal GB like the PRD example ("32 GB"); built by one function in `model`, tested
  with the PRD's example. Per requirement story 2, `sysfs_path` and `by_id` live in `Device.platform: PlatformDetail`, not
  in the portable `Fingerprint` fields (which are transport, bus path, vendor, model, serial, capacity, sector sizes).
- `Transport`: `Usb { speed_mbps: Option<u32> }`, `SdMmc`, `Sata`, `Nvme`, `Virtio`, `Scsi`, `Virtual(VirtualKind)`,
  `Other`. `VirtualKind { Loop, Ram, Zram, Nbd, DeviceMapper, Md, Optical }`.
- `Media`: `UsbStick`, `SdCard`, `CardReaderSlot` (empty slot, size 0), `Hdd`/`Ssd` collapsed to `Disk`, `Optical`,
  `Virtual`. Media is derived from transport + udev flags only.
- `Reason`: `SystemDisk { mounts: Vec<String> }`, `NotRemovable { transport }`, `Virtual { kind }`, `ReadOnly`,
  `EmptySlot`. An empty reader slot (size 0, no media) is dropped from the candidate list but still listed, as
  Protected-less "empty slot" device: `discover` returns it with `media: CardReaderSlot`, and `classify` returns
  `Protected(EmptySlot)` so the UI/CLI show it as a slot, not a device (PRD §4.3). This is the one extension to the M0
  plan's `Reason` list; it is needed by the fixture the bead requires.
- `Verdict` is `Candidate` or `Protected(Reason)`. If several reasons apply, `classify` returns the strongest by a
  fixed order: SystemDisk, Virtual, NotRemovable, ReadOnly, EmptySlot, so output is deterministic and the system-disk
  reason always wins on the machine's own disk.

**Classification rules (read-only first version).**
1. Whole-disk device `D` is *system* if any mount entry whose mount point is one of `/`, `/boot`, `/boot/efi`, `/usr`,
   `/var`, `/home` has a major:minor equal to `D` or to one of its partitions. Reasons list the mount points.
   A mount whose major:minor is a dm/md node is not walked in M0 (the holder stack is M1); a root on LUKS/LVM thus has
   its backing physical disk protected by the **NotRemovable** rule (NVMe/SATA), and a USB stick with LUKS root is the
   known gap, listed in "Risks".
2. Virtual kinds by kernel name prefix and udev flags (`loop`, `ram`, `zram`, `nbd`, `dm-`, `md`, `sr`/`ID_CDROM`).
3. Candidate only if transport is `Usb` or `SdMmc` (SD host, not eMMC: `mmcblk` with `boot` siblings, or udev
   `ID_DRIVE_FLASH_SD` absent and `/sys/block/X/device/type` = `MMC`, is `NotRemovable`).
4. `ro == 1` ⇒ `ReadOnly`.
Order of evaluation is the precedence above, so root-on-USB (live session) is `SystemDisk`, never `Candidate`.

**`Platform::watch`.** `watch(&self, tx: Sender<PlatformEvent>) -> Result<WatchHandle>` where `PlatformEvent { Changed }`
(add/remove/change collapse to one "re-snapshot" event; consumers call `snapshot` again, which keeps hotplug logic out of
the platform layer). Linux: a `udev::MonitorBuilder` on subsystem `block` in one `std::thread`, polling the monitor fd
with `libc`-free `poll` through the `udev` crate's `MonitorSocket` iterator plus a stop flag checked on a short timeout.
`WatchHandle` stops and joins the thread on drop. Events are debounced (coalesce bursts within 150 ms) so a card insert
sending 4 events yields one `Changed`.

**`capture-snapshot`.** `blankslate capture-snapshot [--out PATH]` (clap, `hide = true`) prints / writes
`serde_json::to_string_pretty` of `LinuxPlatform.snapshot()`. Serial numbers and `/proc/swaps` paths in captured files
are replaced with fixed placeholders by `--scrub` (default on), so the committed VM fixture does not leak the machine's
serial. The real capture of this VM becomes `fixtures/snapshots/vm-virtio-root.json`. The other five fixtures are
hand-built (derived from the VM capture with fields edited) and carry a `"_note"` describing the scenario; a fixture
builder helper in `crates/core/tests/common/` constructs them from a small Rust description rather than 5 long hand-written
JSON files only if hand-editing proves error-prone. Default: JSON files, since "fixtures are captured snapshots".

## Risks

- **Live `vda` test depends on the machine.** The acceptance "vda is protected as the system disk when run live" is a
  test of `LinuxPlatform::snapshot` on the host. It must skip (not fail) when `/sys/block` has no device holding `/`
  (a container), and it reads only sysfs/proc. Not a `/dev` open.
- **Root on a LUKS/LVM stack** is M1's holder walk. In C1 the physical disk of a root on LUKS/LVM is protected only
  because it is non-removable. A *USB* stick carrying a LUKS/LVM root would be classified Candidate until M1. C1 keeps
  it simple, documents the gap in `classify`'s docs and the bead, and M1 closes it. Flagged for plan review.
- `specta` / `tauri-specta` version split with U1 (see Decisions); `Cargo.lock` conflicts resolved by regenerating.
- Shared cargo target dir: lock waits with U1; no action.
- `udev` crate needs `libudev-dev` (present: `pkg-config --exists libudev` is OK on this machine).

## Testing

- Unit: `parse_mountinfo` (escaped spaces `\040`, optional fields, `-` separator), `parse_swaps`, display-tag format
  against the PRD example, reason precedence.
- Fixture tests (`crates/core/tests/fixtures.rs`): each of the six fixtures through `discover` + `classify`, asserting the
  exact device list, transport, and the `Verdict`/`Reason` of every device (not just "something is protected").
- Property test (`proptest` is **not** on the dependency list, so use a seeded hand-rolled generator with `std` only, or
  stop and escalate if that proves too weak): generate random snapshots (random devices, random mount tables including a
  mount of `/` on a random partition) and assert no device that holds `/` is ever `Candidate`; also assert `classify` is
  deterministic (twice equal). If hand-rolled generation is judged inadequate, escalate for `proptest` rather than adding it.
- Live: `LinuxPlatform::snapshot()` on this VM yields `vda` with verdict `Protected(SystemDisk { mounts ⊇ ["/"] })`
  (skips when `/` has no backing block device).
- cfg guard stays green; `scripts/verify` green; `cargo test -p blankslate-core`.

## Progress

- [x] 1. Plan revised for the 12 review points (this file)
- [x] 2. Dependencies: core serde, specta =2.0.0-rc.25, udev (serde_json dev); cli clap, serde_json
- [x] 3. `error.rs`, `model.rs` (Device, Partition, Fingerprint, display tag, Transport, Media, Verdict, Reason), specta Type
- [x] 4. `snapshot.rs`: SystemSnapshot (version, note), SnapBlock (holders/slaves, device_type, loop_backing_file, udev flag), MountEntry
- [x] 5. `platform/mod.rs`: Platform trait, PlatformEvent, WatchHandle, Debouncer
- [x] 6. `platform/linux.rs`: sysfs/udev/mountinfo/swaps reading, parsers + unit tests, Incomplete error
- [x] 7. `discover.rs` (devices with media, `empty_slots`) and `classify.rs` (mount resolution, live loop, precedence)
- [x] 8. `LinuxPlatform::watch` + debouncer tests + start/drop test
- [ ] 9. `scrub.rs` + CLI hidden `capture-snapshot` (`--out`, `--raw`) + scrub tests
- [ ] 10. Fixtures (vm capture, nvme-luks-laptop, usb-stick-mounted, sd-card-reader, empty-slot, casper live, emmc, usb-6tb, luks-root-on-usb) + generator + fixture tests
- [ ] 11. Property test (ground truth, 2000 iterations, fixed seed, near miss)
- [ ] 12. Live test, M1 holder-walk bead filed, `scripts/verify` green, review-answer comment
