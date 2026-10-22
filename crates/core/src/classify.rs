//! The safety gate (PRD §5.1, §5.2). Pure over a snapshot; the UI renders its verdicts and never decides (invariant 3).
//!
//! `Wipeable` needs positive evidence: a USB or SD transport, media present, writable, and nothing that makes it
//! part of the running system. Anything else, including anything not understood, is `Protected` or `Blocked`.
//!
//! Rules run in three tiers, and an earlier tier always wins: protected, then blocks, then warnings.
//!
//! Protected, first hit wins:
//! 1. `SystemDisk`: the device is in the chain under an essential mount. The walk (see `walk.rs`) follows
//!    device-mapper, LVM, LUKS and md layers and partitions down to whole disks, so a stick holding part of the
//!    root volume is a system disk.
//! 2. `SystemUntraceable`: an essential chain could not be traced, so every device is refused.
//! 3. `RunningFrom`: the executable, the helper or the `AppImage` lives on it (same walk).
//! 4. `Swap`: swap is on it, directly or through a layer (same walk).
//! 5. For a transport that is not removable: `Optical`, `Virtual`, `NotRemovable`, before `InUse`, so an internal
//!    disk with LVM holders reads "not removable" rather than "in use".
//! 6. `InUse`: the disk or a partition has a holder, an active volume group, array or mapping.
//! 7. `NoMedium`, `ReadOnly`, `TooLarge` (over 4 TB).
//!
//! Blocks (the user can resolve them): `Mounted`, `OpenBy`, `LargeNeedsAck` (over 512 GB). Warnings:
//! `EfiSystemPartition`, `IsoHybrid`, `LinuxRoot`.

use std::collections::BTreeSet;

use crate::model::{Block, Device, Holder, HolderKind, OpenProcess, Reason, Transport, Verdict, VirtualKind, Warning};
use crate::snapshot::{DmKind, SnapBlock, SystemSnapshot};

/// PRD §5.2: over this a wipe needs the explicit acknowledgement.
pub const LARGE_BYTES: u64 = 512_000_000_000;
/// PRD §5.2: over this the device is not a removable medium blankslate is meant for.
pub const TOO_LARGE_BYTES: u64 = 4_000_000_000_000;

const EFI_GPT_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const EFI_MBR_TYPE: &str = "0xef";
/// GPT partition types of a Linux root for the architectures the discoverable-partitions spec names.
///
/// Deliberately narrow (bs-xro review 1): most installers tag root as generic Linux data (`0fc63daf-...`) or MBR `0x83`,
/// which an ordinary ext4 data stick carries too, so those are not a signal and a bootable stick without these GUIDs
/// gets no `LinuxRoot` warning. `EfiSystemPartition` covers most bootable sticks; a looser signal is a later decision.
const LINUX_ROOT_GPT_TYPES: &[&str] = &[
    "4f68bce3-e8cd-4db1-96e7-fbcaf984b709", // x86-64
    "44479540-f297-41b2-9af7-d131d5f0458a", // x86
    "b921b045-1df0-41c3-af44-4c6f280d3fae", // aarch64
    "69dad710-2ce4-4e3c-b16c-21a1d49abed3", // arm
    "72ec70a6-cf74-40e6-bd49-4bda08e8f224", // riscv64
];

/// Classifies a whole disk returned by [`crate::discover`]. Partitions are never classified separately.
#[must_use]
pub fn classify(snapshot: &SystemSnapshot, device: &Device) -> Verdict {
    if let Some(reason) = protected(snapshot, device) {
        return Verdict::Protected { reason };
    }
    let warnings = warnings_of(snapshot, device);
    let blocks = blocks_of(snapshot, device);
    if blocks.is_empty() {
        Verdict::Wipeable { warnings }
    } else {
        Verdict::Blocked { blocks, warnings }
    }
}

fn protected(snapshot: &SystemSnapshot, device: &Device) -> Option<Reason> {
    let transport = &device.fingerprint.transport;
    let name = &device.platform.kernel_name;
    let guard = snapshot.guard();

    if let Some(mounts) = guard.system.get(name) {
        return Some(Reason::SystemDisk { mounts: mounts.clone() });
    }
    if !guard.system_unresolved.is_empty() {
        return Some(Reason::SystemUntraceable {
            mounts: guard.system_unresolved.clone(),
        });
    }
    if guard.running.unresolved || guard.running.nodes.contains(name) {
        return Some(Reason::RunningFrom);
    }
    if guard.swap.unresolved || guard.swap.nodes.contains(name) {
        return Some(Reason::Swap);
    }
    if !transport.is_removable_class() {
        return Some(match transport {
            Transport::Virtual {
                virtual_kind: VirtualKind::Optical,
            } => Reason::Optical,
            Transport::Virtual { virtual_kind } => Reason::Virtual {
                virtual_kind: virtual_kind.clone(),
            },
            _ => Reason::NotRemovable {
                transport: transport.clone(),
            },
        });
    }
    let holders = holders_of(snapshot, name);
    if !holders.is_empty() {
        return Some(Reason::InUse { holders });
    }
    let capacity_bytes = device.fingerprint.capacity_bytes;
    if capacity_bytes == 0 {
        return Some(Reason::NoMedium);
    }
    if device.read_only {
        return Some(Reason::ReadOnly);
    }
    (capacity_bytes > TOO_LARGE_BYTES).then_some(Reason::TooLarge { capacity_bytes })
}

/// The disk and its partitions.
fn family<'a>(snapshot: &'a SystemSnapshot, disk: &'a str) -> impl Iterator<Item = &'a SnapBlock> {
    snapshot
        .block_devices
        .iter()
        .filter(move |b| b.name == disk || b.parent.as_deref() == Some(disk))
}

fn blocks_of(snapshot: &SystemSnapshot, device: &Device) -> Vec<Block> {
    let disk = device.platform.kernel_name.as_str();
    let mut blocks = Vec::new();

    let names: BTreeSet<&str> = family(snapshot, disk).map(|b| b.name.as_str()).collect();
    let mut mount_points: Vec<String> = snapshot
        .mounts
        .iter()
        .filter(|m| {
            snapshot
                .resolve_mount(m)
                .is_some_and(|r| names.contains(r.name.as_str()))
        })
        .map(|m| m.mount_point.clone())
        .collect();
    mount_points.sort();
    mount_points.dedup();
    if !mount_points.is_empty() {
        blocks.push(Block::Mounted { mount_points });
    }

    let numbers: BTreeSet<&str> = family(snapshot, disk).map(|b| b.major_minor.as_str()).collect();
    let mut processes: Vec<OpenProcess> = snapshot
        .open_by
        .iter()
        .filter(|o| numbers.contains(o.major_minor.as_str()))
        .map(|o| OpenProcess {
            pid: o.pid,
            comm: o.comm.clone(),
        })
        .collect();
    processes.sort();
    processes.dedup();
    if !processes.is_empty() {
        blocks.push(Block::OpenBy { processes });
    }

    let capacity_bytes = device.fingerprint.capacity_bytes;
    if capacity_bytes > LARGE_BYTES {
        blocks.push(Block::LargeNeedsAck { capacity_bytes });
    }
    blocks.sort();
    blocks
}

fn warnings_of(snapshot: &SystemSnapshot, device: &Device) -> Vec<Warning> {
    let disk = device.platform.kernel_name.as_str();
    let mut warnings = BTreeSet::new();
    for b in family(snapshot, disk) {
        let kind = b.prop("ID_PART_ENTRY_TYPE").map(str::to_ascii_lowercase);
        let kind = kind.as_deref();
        if b.parent.is_some() && matches!(kind, Some(EFI_GPT_TYPE | EFI_MBR_TYPE)) {
            warnings.insert(Warning::EfiSystemPartition);
        }
        if b.parent.is_some() && kind.is_some_and(|k| LINUX_ROOT_GPT_TYPES.contains(&k)) {
            warnings.insert(Warning::LinuxRoot {
                fs: b.prop("ID_FS_TYPE").map(str::to_string),
            });
        }
        if b.parent.is_none() && b.prop("ID_FS_TYPE") == Some("iso9660") && b.prop("ID_PART_TABLE_TYPE").is_some() {
            warnings.insert(Warning::IsoHybrid);
        }
    }
    warnings.into_iter().collect()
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
