//! The stack walk (PRD §5.1 rules 2-4): which block devices lie under a mount, a swap area or a running executable.
//!
//! One walk serves all three: from a block device, follow `slaves` (device-mapper, LVM, LUKS, md) and `parent`
//! (partitions) down to whole disks, and follow a loop device's backing file to the medium holding it. The walk
//! keeps a visited set, so it ends on any snapshot, cyclic or not, and it has no depth bound that could cut a chain
//! short.
//!
//! A multi-device filesystem lies on every member although mountinfo names at most one: the snapshot's `btrfs` lists
//! the members of each mounted btrfs, and a bcachefs mount source joins its devices with `:`. Other multi-device
//! filesystems already reach every disk through `slaves` (LVM, md, dm) or fail closed below (zfs).
//!
//! **Fail closed.** A name the walk cannot find in the snapshot (a `slaves` entry, or a `/dev/...` mount source,
//! swap entry or `major:minor` that no block device carries) leaves the chain `unresolved`. The gate then refuses
//! every device, because it cannot tell which disk lies under it. The one exception is a FUSE mount sourced from
//! `/dev/fuse` (see `is_fuse_control`), which names no disk and traces to none, like tmpfs.

use std::collections::{BTreeMap, BTreeSet};

/// Filesystems whose root names no block device because they sit on other mounts or in memory.
const LAYERED_FS: [&str; 5] = ["overlay", "overlayfs", "aufs", "tmpfs", "squashfs"];

use crate::snapshot::{ESSENTIAL_MOUNTS, LIVE_MEDIUM_MOUNTS, MountEntry, SnapBlock, SystemSnapshot};

/// Every device a walk reached: the start, each dm/md/LUKS/LVM layer, partitions, whole disks and loop media.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Chain {
    pub nodes: BTreeSet<String>,
    pub unresolved: bool,
}

impl Chain {
    fn merge(&mut self, other: Chain) {
        self.nodes.extend(other.nodes);
        self.unresolved |= other.unresolved;
    }
}

/// What the gate needs from the walks, computed once per classification.
#[derive(Debug, Default)]
pub(crate) struct Guard {
    /// Device name to the essential mount points above it, for every device in an essential mount's chain.
    pub system: BTreeMap<String, Vec<String>>,
    /// Essential mount points whose chain could not be traced.
    pub system_unresolved: Vec<String>,
    pub swap: Chain,
    pub running: Chain,
}

impl SystemSnapshot {
    pub(crate) fn guard(&self) -> Guard {
        let (system, system_unresolved) = self.system_trace();
        let mut swap = Chain::default();
        for entry in &self.swaps {
            swap.merge(self.chain_of_swap(entry));
        }
        for mm in &self.swap_devices {
            swap.merge(self.chain_of_major_minor(mm));
        }
        let mut running = Chain::default();
        for mm in &self.running_from {
            running.merge(self.chain_of_major_minor(mm));
        }
        Guard {
            system,
            system_unresolved,
            swap,
            running,
        }
    }

    /// Devices that carry an essential mount, with those mount points. Every layer between the mount and its whole
    /// disks counts, so a dm-crypt or LVM volume on a USB stick makes the stick a system disk.
    #[must_use]
    pub fn system_disks(&self) -> BTreeMap<String, Vec<String>> {
        self.system_trace().0
    }

    fn system_trace(&self) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut unresolved = Vec::new();
        let mut record = |label: &str, chain: &Chain| {
            for node in &chain.nodes {
                let points = out.entry(node.clone()).or_default();
                if !points.iter().any(|p| p == label) {
                    points.push(label.to_string());
                }
            }
        };
        for m in &self.mounts {
            let essential = ESSENTIAL_MOUNTS.contains(&m.mount_point.as_str())
                || LIVE_MEDIUM_MOUNTS.contains(&m.mount_point.as_str());
            if !essential {
                continue;
            }
            if self.resolve_mount(m).is_none() && is_fuse_control(m) {
                // An essential mount on /dev/fuse cannot be traced either, and unlike an overlay it is no known
                // live-medium shape: refuse everything, as before the exemption for callers (bs-4x7e).
                unresolved.push(m.mount_point.clone());
                continue;
            }
            if self.resolve_mount(m).is_none()
                && !m.source.starts_with("/dev/")
                && !LAYERED_FS.contains(&m.fs_type.as_str())
            {
                // A filesystem that names no block device and is not an overlay (zfs, bcachefs, nfs) cannot be traced
                // to its disks: refuse everything.
                unresolved.push(m.mount_point.clone());
                continue;
            }
            if self.resolve_mount(m).is_none() && !m.source.starts_with("/dev/") {
                // A root that names no block device (an overlay over a live squashfs) gives no way to know which
                // loop device carries it, or where the medium is mounted. Fail safe: every loop-backed medium is
                // system, labelled with the medium's own mount point.
                for bm in self.loop_media() {
                    let chain = self.chain_of_mount(bm, false);
                    if chain.unresolved {
                        unresolved.push(bm.mount_point.clone());
                    }
                    record(&bm.mount_point, &chain);
                }
                continue;
            }
            let chain = self.chain_of_mount(m, false);
            if chain.unresolved {
                unresolved.push(m.mount_point.clone());
            }
            record(&m.mount_point, &chain);
        }
        unresolved.sort();
        unresolved.dedup();
        (out, unresolved)
    }

    /// Mounts that hold the backing file of some loop device.
    fn loop_media(&self) -> Vec<&MountEntry> {
        self.block_devices
            .iter()
            .filter_map(|l| self.mount_containing(l.loop_backing_file.as_deref()?))
            .collect()
    }

    fn walk_block(&self, start: &str, chain: &mut Chain) {
        let mut work = vec![start.to_string()];
        while let Some(name) = work.pop() {
            let Some(b) = self.block(&name) else {
                chain.unresolved = true;
                continue;
            };
            if !chain.nodes.insert(name) {
                continue;
            }
            work.extend(b.slaves.iter().cloned());
            work.extend(b.parent.iter().cloned());
            if let Some(m) = b.loop_backing_file.as_deref().and_then(|f| self.mount_containing(f)) {
                chain.merge(self.chain_of_mount(m, false));
            }
        }
    }

    /// `failsafe`: a mount that names no block device (overlay, tmpfs) stands for every loop-backed medium.
    ///
    /// A multi-device filesystem lies on every member, though mountinfo names at most one: a btrfs mount starts the
    /// walk from each member in the snapshot's `btrfs` list (no entry: unresolved), and a bcachefs source lists its
    /// devices joined with `:`, each walked (one that is not a known block device: unresolved).
    fn chain_of_mount(&self, m: &MountEntry, failsafe: bool) -> Chain {
        let mut chain = Chain::default();
        if m.fs_type == "btrfs" {
            let mut found = false;
            for fs in self.btrfs_of(m) {
                found = true;
                for member in &fs.members {
                    self.walk_block(member, &mut chain);
                }
            }
            chain.unresolved |= !found;
        } else if m.fs_type == "bcachefs" && m.source.contains(':') {
            for part in m.source.split(':') {
                match self
                    .block_devices
                    .iter()
                    .find(|b| b.dev_path() == part || b.has_link(part))
                {
                    Some(b) => self.walk_block(&b.name, &mut chain),
                    None => chain.unresolved = true,
                }
            }
            return chain;
        }
        match self.resolve_mount(m) {
            Some(b) => self.walk_block(&b.name, &mut chain),
            None if m.source.starts_with("/dev/") && !is_fuse_control(m) => chain.unresolved = true,
            None if failsafe => {
                for bm in self.loop_media() {
                    chain.merge(self.chain_of_mount(bm, false));
                }
            }
            None => {}
        }
        chain
    }

    /// A `/proc/swaps` entry: a block device by path or udev link, else a swap file on some mount.
    fn chain_of_swap(&self, entry: &str) -> Chain {
        let mut chain = Chain::default();
        if let Some(b) = self
            .block_devices
            .iter()
            .find(|b| b.dev_path() == entry || b.has_link(entry))
        {
            self.walk_block(&b.name, &mut chain);
        } else if entry.starts_with("/dev/") {
            chain.unresolved = true;
        } else if let Some(m) = self.mount_containing(entry) {
            return self.chain_of_mount(m, true);
        } else {
            chain.unresolved = true;
        }
        chain
    }

    /// A `major:minor`: a block device's own number, or the (possibly anonymous) number of a mounted filesystem.
    fn chain_of_major_minor(&self, mm: &str) -> Chain {
        if let Some(b) = self.block_devices.iter().find(|b: &&SnapBlock| b.major_minor == mm) {
            let mut chain = Chain::default();
            self.walk_block(&b.name, &mut chain);
            return chain;
        }
        if let Some(m) = self.mounts.iter().find(|m| m.major_minor == mm) {
            return self.chain_of_mount(m, true);
        }
        Chain {
            nodes: BTreeSet::new(),
            unresolved: true,
        }
    }
}

/// libfuse's default fsname is `/dev/fuse`, the control node and no block device, so a FUSE mount named that way
/// is treated like tmpfs when something runs from it (a loop-backed medium counts as running, otherwise no disk).
/// An essential mount on it is still unresolved (`system_trace`). Narrow: `fuseblk` names its real block device, and any other `/dev/...` source that
/// matches no block device stays unresolved.
fn is_fuse_control(m: &MountEntry) -> bool {
    m.source == "/dev/fuse" && (m.fs_type == "fuse" || m.fs_type.starts_with("fuse."))
}
