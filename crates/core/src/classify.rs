//! The safety gate (PRD §5.1). Pure over a snapshot; the UI renders its verdicts and never decides (invariant 3).
//!
//! `Candidate` needs positive evidence: a USB or SD transport, media present, writable, and nothing that makes it
//! part of the running system. Anything else, including anything not understood, is `Protected`.
//!
//! The checks, first hit wins:
//! 1. `SystemDisk`: the device is in the chain under an essential mount. The walk (see `walk.rs`) follows
//!    device-mapper, LVM, LUKS and md layers and partitions down to whole disks, so a stick holding part of the
//!    root volume is a system disk. If a chain cannot be traced, every device is refused.
//! 2. `RunningFrom`: the executable, the helper or the `AppImage` lives on it (same walk).
//! 3. `Swap`: swap is on it, directly or through a layer (same walk).
//! 4. `InUse`: the disk or a partition has a holder, an active volume group, array or mapping.
//! 5. `Virtual`, `NotRemovable`, `NoMedium`, `ReadOnly`.

use std::collections::BTreeSet;

use crate::model::{Device, Holder, HolderKind, Reason, Transport, Verdict};
use crate::snapshot::{DmKind, SystemSnapshot};

/// Classifies a whole disk returned by [`crate::discover`]. Partitions are never classified separately.
#[must_use]
pub fn classify(snapshot: &SystemSnapshot, device: &Device) -> Verdict {
    let protect = |reason| Verdict::Protected { reason };
    let transport = &device.fingerprint.transport;
    let name = &device.platform.kernel_name;
    let guard = snapshot.guard();

    if let Some(mounts) = guard.system.get(name) {
        return protect(Reason::SystemDisk { mounts: mounts.clone() });
    }
    if !guard.system_unresolved.is_empty() {
        return protect(Reason::SystemDisk {
            mounts: guard.system_unresolved.clone(),
        });
    }
    if guard.running.unresolved || guard.running.nodes.contains(name) {
        return protect(Reason::RunningFrom);
    }
    if guard.swap.unresolved || guard.swap.nodes.contains(name) {
        return protect(Reason::Swap);
    }
    let holders = holders_of(snapshot, name);
    if !holders.is_empty() {
        return protect(Reason::InUse { holders });
    }
    if let Transport::Virtual { virtual_kind } = transport {
        return protect(Reason::Virtual {
            virtual_kind: virtual_kind.clone(),
        });
    }
    if !transport.is_removable_class() {
        return protect(Reason::NotRemovable {
            transport: transport.clone(),
        });
    }
    if device.fingerprint.capacity_bytes == 0 {
        return protect(Reason::NoMedium);
    }
    if device.read_only {
        return protect(Reason::ReadOnly);
    }
    Verdict::Candidate
}

/// What is stacked on the disk or any of its partitions, sorted and without repeats.
fn holders_of(snapshot: &SystemSnapshot, disk: &str) -> Vec<Holder> {
    let names: BTreeSet<&String> = snapshot
        .block_devices
        .iter()
        .filter(|b| b.name == disk || b.parent.as_deref() == Some(disk))
        .flat_map(|b| &b.holders)
        .collect();
    let mut out: Vec<Holder> = names
        .into_iter()
        .map(|n| Holder {
            kind: holder_kind(snapshot, n),
            name: n.clone(),
        })
        .collect();
    out.sort();
    out
}

fn holder_kind(snapshot: &SystemSnapshot, name: &str) -> HolderKind {
    let b = snapshot.block(name);
    match (b.and_then(|b| b.dm.as_ref()), b.and_then(|b| b.md.as_ref())) {
        (Some(dm), _) => match dm.kind {
            DmKind::Crypt => HolderKind::Luks,
            DmKind::Lvm => HolderKind::Lvm,
            DmKind::Other => HolderKind::DeviceMapper,
        },
        (None, Some(_)) => HolderKind::Md,
        (None, None) if name.starts_with("md") => HolderKind::Md,
        (None, None) if name.starts_with("dm-") => HolderKind::DeviceMapper,
        (None, None) => HolderKind::Other,
    }
}
