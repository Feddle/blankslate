//! `SystemSnapshot`: everything discovery and classification need, as plain serialisable data (invariant 4).
//!
//! The Linux platform fills it from sysfs, udev, `/proc/self/mountinfo` and `/proc/swaps`; fixtures are captured
//! (or generated) snapshots. Every field added later needs a serde default so existing fixtures stay valid.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const SNAPSHOT_VERSION: u32 = 1;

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
    /// Active swap areas (`/proc/swaps`); unused by the C1 classification, used by the M1 gate.
    #[serde(default)]
    pub swaps: Vec<String>,
}

fn default_version() -> u32 {
    SNAPSHOT_VERSION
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
    /// sysfs `device/type` for MMC hosts: `SD` or `MMC`.
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub usb_speed_mbps: Option<u32>,
    /// For loop devices: the file backing them (`/sys/block/loopN/loop/backing_file`).
    #[serde(default)]
    pub loop_backing_file: Option<String>,
    /// Kernel names stacked on top of this device (`holders/`) and below it (`slaves/`). Data only until M1.
    #[serde(default)]
    pub holders: Vec<String>,
    #[serde(default)]
    pub slaves: Vec<String>,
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

    fn has_link(&self, path: &str) -> bool {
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
    /// Records the disk of `start` against `mount_point`, then follows loop backing files to their media (depth <= 4).
    fn follow_chain<'a>(
        &'a self,
        start: Option<&'a SnapBlock>,
        mount_point: &str,
        out: &mut BTreeMap<String, Vec<String>>,
    ) {
        let mut current = start;
        for _ in 0..4 {
            let Some(b) = current else { break };
            let disk = self.disk_of(b);
            let points = out.entry(disk.name.clone()).or_default();
            if !points.iter().any(|p| p == mount_point) {
                points.push(mount_point.to_string());
            }
            current = disk
                .loop_backing_file
                .as_deref()
                .and_then(|f| self.mount_containing(f))
                .and_then(|bm| self.resolve_mount(bm));
        }
    }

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

    /// Mount point of the longest mount that contains `path`, for following a loop backing file to its medium.
    fn mount_containing(&self, path: &str) -> Option<&MountEntry> {
        self.mounts
            .iter()
            .filter(|m| {
                m.mount_point == "/" || path == m.mount_point || path.starts_with(&format!("{}/", m.mount_point))
            })
            .max_by_key(|m| m.mount_point.len())
    }

    /// Whole disks that back an essential mount, with those mount points. Follows loop-backed roots (a live
    /// session's squashfs) to the medium holding the backing file. Device-mapper and md stacks are not walked: M1.
    #[must_use]
    pub fn system_disks(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for m in &self.mounts {
            let essential = ESSENTIAL_MOUNTS.contains(&m.mount_point.as_str())
                || LIVE_MEDIUM_MOUNTS.contains(&m.mount_point.as_str());
            if !essential {
                continue;
            }
            let start = self.resolve_mount(m);
            self.follow_chain(start, &m.mount_point, &mut out);
            // A root that names no block device (an overlay over a live squashfs) gives no way to know which loop
            // device carries it, or where the medium is mounted. Fail safe: every loop-backed medium is system.
            if start.is_none() {
                for l in &self.block_devices {
                    let medium = l.loop_backing_file.as_deref().and_then(|f| self.mount_containing(f));
                    if let Some(bm) = medium {
                        self.follow_chain(self.resolve_mount(bm), &bm.mount_point, &mut out);
                    }
                }
            }
        }
        out
    }
}
