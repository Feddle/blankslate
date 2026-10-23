//! `SystemSnapshot`: everything discovery and classification need, as plain serialisable data (invariant 4).
//!
//! The Linux platform fills it from sysfs, udev, `/proc/self/mountinfo` and `/proc/swaps`; fixtures are captured
//! (or generated) snapshots. Every field added later needs a serde default so existing fixtures stay valid; new
//! optional fields are also skipped when empty, so a fixture written before them re-serialises byte for byte.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 5 adds `diskseq` to a block device: the kernel's disk sequence number (`/sys/block/<disk>/diskseq`, kernel 5.15+),
/// 0 where the kernel does not report one. It changes whenever the disk is instantiated again (a re-attached loop
/// device, a replug), so it tells two serial-less devices of one model, size and bus path apart.
///
/// 4 adds `discard_max_bytes` to a block device: what `queue/discard_max_bytes` says, 0 for a device (or a snapshot)
/// that does not advertise discard. A device is offered hardware discard only when it is above 0.
///
/// 3 adds `btrfs`, the member devices of each mounted btrfs filesystem. A btrfs mount with no entry for it (every
/// older snapshot, or an unreadable sysfs) cannot be traced to its disks, so under an essential mount it is
/// untraceable and the gate refuses everything.
///
/// 2 adds `running_from`, `swap_devices`, and the dm and md details of a block device. A snapshot with no `version`
/// is a version 1 one, which has none of that data: the refusals that need it (`RunningFrom`, holder kinds) are
/// inactive for it, and the stack walk and swap rules still work from `slaves`, `holders` and `swaps`.
pub const SNAPSHOT_VERSION: u32 = 5;

/// Mount points whose backing disk is the running system (PRD §5.1, rule 2).
pub const ESSENTIAL_MOUNTS: &[&str] = &["/", "/boot", "/boot/efi", "/usr", "/var", "/home"];

/// Where live sessions (casper, live-boot, dracut) mount the medium they booted from. The root there is an
/// overlay on a squashfs, so the medium is essential even though no essential mount names it directly.
pub const LIVE_MEDIUM_MOUNTS: &[&str] = &[
    "/cdrom",
    "/run/live/medium",
    "/run/initramfs/live",
    "/lib/live/mount/medium",
    "/isodevice",
];

/// The udev properties a snapshot keeps; anything else is dropped at capture time.
pub const UDEV_ALLOWLIST: &[&str] = &[
    "ID_BUS",
    "ID_VENDOR",
    "ID_MODEL",
    "ID_SERIAL_SHORT",
    "ID_WWN",
    "ID_PATH",
    "ID_FS_TYPE",
    "ID_FS_LABEL",
    "ID_FS_UUID",
    "ID_DRIVE_FLASH_SD",
    "ID_CDROM",
    "ID_PART_ENTRY_TYPE",
    "ID_PART_TABLE_TYPE",
    "DEVLINKS",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemSnapshot {
    #[serde(default = "default_version")]
    pub version: u32,
    /// Free text describing a fixture's scenario.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub block_devices: Vec<SnapBlock>,
    #[serde(default)]
    pub mounts: Vec<MountEntry>,
    /// Active swap areas (`/proc/swaps`): device paths or swap files.
    #[serde(default)]
    pub swaps: Vec<String>,
    /// Version 2: the swap areas resolved to `major:minor` by the platform (a block device's own number, or the
    /// filesystem's for a swap file). The gate also resolves `swaps` itself, so either alone gives the same answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swap_devices: Vec<String>,
    /// Version 2: `major:minor` of the filesystems holding the running executable, the helper and `$APPIMAGE`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_from: Vec<String>,
    /// Version 2: processes with a block device open, from the `/proc/*/fd` links the user can read. What is not
    /// visible is not listed; `O_EXCL` in the helper is the backstop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_by: Vec<OpenBy>,
    /// Version 3: the member devices of each mounted btrfs filesystem (`/sys/fs/btrfs/<fsid>/devices/`). mountinfo
    /// names only one member, so the walk needs this to reach the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub btrfs: Vec<BtrfsFs>,
}

/// One mounted btrfs filesystem, keyed by the (anonymous) `major:minor` its mounts carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtrfsFs {
    /// `major:minor` of the mount, as in `MountEntry::major_minor`. Every subvolume mount has its own.
    pub major_minor: String,
    /// The filesystem uuid (`/sys/fs/btrfs/<fsid>`). Scrubbed in fixtures.
    pub fsid: String,
    /// Kernel names of every member block device, partitions included.
    pub members: Vec<String>,
}

/// One process holding one block device open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenBy {
    /// `major:minor` of the block device (a partition's own number, not its disk's).
    pub major_minor: String,
    pub pid: u32,
    pub comm: String,
}

/// A snapshot written before `version` existed is version 1.
fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DmKind {
    Crypt,
    Lvm,
    Other,
}

impl DmKind {
    /// From the device-mapper uuid: `CRYPT-LUKS2-...` is dm-crypt, `LVM-...` is a logical volume.
    #[must_use]
    pub fn from_uuid(uuid: &str) -> Self {
        if uuid.starts_with("CRYPT-") {
            Self::Crypt
        } else if uuid.starts_with("LVM-") {
            Self::Lvm
        } else {
            Self::Other
        }
    }
}

/// `/sys/block/dm-N/dm/{name,uuid}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmInfo {
    pub name: String,
    pub uuid: String,
    pub kind: DmKind,
}

/// `/sys/block/mdN/md/level` and the member devices (`slaves/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdInfo {
    pub level: String,
    pub members: Vec<String>,
}

/// One entry of `/sys/class/block`, a whole disk or a partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapBlock {
    /// Kernel name, e.g. `sdb`, `nvme0n1p2`.
    pub name: String,
    /// The whole disk this partition belongs to; `None` for a whole disk.
    #[serde(default)]
    pub parent: Option<String>,
    pub sysfs_path: String,
    /// `major:minor` from sysfs `dev`.
    pub major_minor: String,
    /// `size` from sysfs: 512-byte sectors, whatever the logical sector size.
    pub size_sectors: u64,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_sector")]
    pub logical_sector: u32,
    #[serde(default = "default_sector")]
    pub physical_sector: u32,
    /// Version 4: `queue/discard_max_bytes` of the disk; 0 when the device does not advertise discard.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub discard_max_bytes: u64,
    /// Version 5: `diskseq` of the disk; 0 when the kernel does not report one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub diskseq: u64,
    /// sysfs `device/type` for MMC hosts: `SD` or `MMC`.
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub usb_speed_mbps: Option<u32>,
    /// For loop devices: the file backing them (`/sys/block/loopN/loop/backing_file`).
    #[serde(default)]
    pub loop_backing_file: Option<String>,
    /// Kernel names stacked on top of this device (`holders/`) and below it (`slaves/`). The gate walks them.
    #[serde(default)]
    pub holders: Vec<String>,
    #[serde(default)]
    pub slaves: Vec<String>,
    /// Version 2: set for device-mapper devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm: Option<DmInfo>,
    /// Version 2: set for md arrays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub md: Option<MdInfo>,
    /// False while udev has not finished processing the device (a hotplug race): its properties are incomplete.
    #[serde(default = "default_true")]
    pub udev_initialized: bool,
    /// Allow-listed udev properties (`ID_BUS`, `ID_VENDOR`, ...).
    #[serde(default)]
    pub udev: BTreeMap<String, String>,
}

fn default_sector() -> u32 {
    512
}

#[allow(clippy::trivially_copy_pass_by_ref)] // the signature serde's `skip_serializing_if` requires
pub(crate) fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn default_true() -> bool {
    true
}

impl SnapBlock {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.udev.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    #[must_use]
    pub fn capacity_bytes(&self) -> u64 {
        self.size_sectors.saturating_mul(512)
    }

    /// `/dev/<name>` as it appears in a mount source; a string comparison only, the node is never opened.
    #[must_use]
    pub fn dev_path(&self) -> String {
        format!("/dev/{}", self.name)
    }

    pub(crate) fn has_link(&self, path: &str) -> bool {
        self.prop("DEVLINKS")
            .is_some_and(|l| l.split_whitespace().any(|x| x == path))
    }
}

/// One line of `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountEntry {
    pub major_minor: String,
    /// The root of the mount inside its filesystem; not `/` for bind mounts and subvolumes.
    pub root: String,
    pub mount_point: String,
    pub fs_type: String,
    pub source: String,
    #[serde(default)]
    pub super_options: String,
}

impl SystemSnapshot {
    #[must_use]
    pub fn block(&self, name: &str) -> Option<&SnapBlock> {
        self.block_devices.iter().find(|b| b.name == name)
    }

    /// The whole disk of a block entry (itself when it is one).
    #[must_use]
    pub fn disk_of<'a>(&'a self, b: &'a SnapBlock) -> &'a SnapBlock {
        b.parent.as_deref().and_then(|p| self.block(p)).unwrap_or(b)
    }

    /// Which block device backs a mount: by `major:minor`, else by `source`. Anonymous devices (`0:NN`: btrfs,
    /// overlay) only carry the real device in `source`, as `/dev/<name>` or one of its `DEVLINKS`.
    #[must_use]
    pub fn resolve_mount(&self, m: &MountEntry) -> Option<&SnapBlock> {
        self.block_devices
            .iter()
            .find(|b| b.major_minor == m.major_minor)
            .or_else(|| {
                self.block_devices
                    .iter()
                    .find(|b| b.dev_path() == m.source || b.has_link(&m.source))
            })
    }

    /// Kernel names of the block devices a mount lies on: the one `resolve_mount` names, plus every member of a
    /// btrfs mount's filesystem (mountinfo names only one member) and each device of a bcachefs source.
    pub(crate) fn mounted_on<'a>(&'a self, m: &'a MountEntry) -> Vec<&'a str> {
        let mut names: Vec<&str> = self.resolve_mount(m).map(|b| b.name.as_str()).into_iter().collect();
        if m.fs_type == "btrfs" {
            names.extend(self.btrfs_of(m).flat_map(|f| f.members.iter().map(String::as_str)));
        }
        names.extend(self.bcachefs_devices(m).into_iter().flatten().map(|b| b.name.as_str()));
        names
    }

    /// The devices a multi-device bcachefs mount lists in its source, joined with `:`, each with the block device it
    /// names (`None`: not a known device). Empty for any other mount, including a one-device bcachefs. The one place
    /// the `:` split lives; the walk and `mounted_on` both read it.
    pub(crate) fn bcachefs_devices<'a>(&'a self, m: &'a MountEntry) -> Vec<Option<&'a SnapBlock>> {
        // A udev link can itself contain `:` (usb-...-0:0): a source that names one device whole is not a list.
        if m.fs_type != "bcachefs" || !m.source.contains(':') || self.resolve_mount(m).is_some() {
            return Vec::new();
        }
        m.source
            .split(':')
            .map(|part| {
                self.block_devices
                    .iter()
                    .find(|b| b.dev_path() == part || b.has_link(part))
            })
            .collect()
    }

    /// The btrfs filesystems a mount belongs to. One in any real snapshot; if a hand-made one lists several under the
    /// same `major:minor`, the walk takes all of them rather than pick one.
    pub(crate) fn btrfs_of<'a>(&'a self, m: &'a MountEntry) -> impl Iterator<Item = &'a BtrfsFs> {
        self.btrfs.iter().filter(move |f| f.major_minor == m.major_minor)
    }

    /// Mount point of the longest mount that contains `path`, for following a loop backing file to its medium.
    pub(crate) fn mount_containing(&self, path: &str) -> Option<&MountEntry> {
        self.mounts
            .iter()
            .filter(|m| {
                m.mount_point == "/" || path == m.mount_point || path.starts_with(&format!("{}/", m.mount_point))
            })
            .max_by_key(|m| m.mount_point.len())
    }
}
