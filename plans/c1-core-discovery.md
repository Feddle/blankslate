# Plan: M0 C1 core (bead bs-hov)

Feature: `blankslate-core` device model, `Platform` trait, `LinuxPlatform`, pure `discover` / `classify`, fixture
snapshots, and the hidden `capture-snapshot` CLI subcommand. Spec: PRD §3.3, §4, §5.1 (read-only subset), requirements
stories 2, 3, 5. The design is `plans/m0-scaffold/implementation-plan.md` section "C1"; this file only records what that
leaves open, the decisions, and the progress checklist. Scope: `crates/core`, `fixtures/snapshots/`, `crates/cli`
(one hidden subcommand). Not `app/`. Nothing opens `/dev/*`.

## Decisions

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

- [ ] Add dependencies (core: serde, serde_json, specta, udev; cli: clap, serde_json) matching U1's specta version
- [ ] `error.rs`, `model.rs`: Device, Fingerprint, display tag, Transport, Media, Verdict, Reason; serde + specta::Type
- [ ] `snapshot.rs`: `SystemSnapshot`, `SnapBlock`, `MountEntry` (plain serialisable data)
- [ ] `platform/mod.rs`: `Platform` trait, `PlatformEvent`, `WatchHandle`, `current()`
- [ ] `platform/linux.rs`: sysfs/udev/mountinfo/swaps reading, `parse_mountinfo` / `parse_swaps` with unit tests
- [ ] `discover.rs`: pure `discover(&SystemSnapshot) -> Vec<Device>` (whole disks, partitions, empty slots)
- [ ] `classify.rs`: pure `classify(&SystemSnapshot, &Device) -> Verdict` with the precedence above
- [ ] `LinuxPlatform::watch` (udev monitor, debounce, stop on drop)
- [ ] CLI hidden `capture-snapshot` (clap, `--out`, `--scrub`)
- [ ] Fixtures: vm-virtio-root (captured), nvme-luks-laptop, usb-stick-mounted, sd-card-builtin-reader,
      empty-reader-slot, root-on-usb-live
- [ ] Fixture tests with the exact expected verdict and reason per device
- [ ] Property test: no device holding `/` is ever a candidate; classify deterministic
- [ ] Live test: this machine's `vda` is `Protected(SystemDisk)` (skips without a backing device)
- [ ] `scripts/verify` green; note the LUKS-on-USB gap in the classify docs and the bead
