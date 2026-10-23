//! Pure discovery: a [`SystemSnapshot`] in, devices out (invariant 4). No OS access, no `cfg`.

use crate::model::{
    Device, EmptySlot, Fingerprint, Media, Partition, PlatformDetail, Transport, VirtualKind, display_tag,
};
use crate::snapshot::{SnapBlock, SystemSnapshot};

/// Every whole block device that has media, in snapshot order. Not listed: partitions (they belong to their disk),
/// `mmcblkNbootM` / `mmcblkNrpmb` pseudo-devices, devices udev has not finished with (a hotplug race: they appear on
/// the next change event), and anything with zero capacity (see [`empty_slots`]).
#[must_use]
pub fn discover(snapshot: &SystemSnapshot) -> Vec<Device> {
    snapshot
        .block_devices
        .iter()
        .filter(|b| b.parent.is_none() && b.udev_initialized && !is_mmc_aux(&b.name) && b.capacity_bytes() > 0)
        .map(|b| device(snapshot, b))
        .collect()
}

/// Card-reader slots with no card: removable, zero capacity, USB or SD transport (PRD §4.3).
#[must_use]
pub fn empty_slots(snapshot: &SystemSnapshot) -> Vec<EmptySlot> {
    snapshot
        .block_devices
        .iter()
        .filter(|b| b.parent.is_none() && b.udev_initialized && b.removable && b.capacity_bytes() == 0)
        .filter_map(|b| {
            let transport = transport_of(b);
            transport.is_removable_class().then(|| EmptySlot {
                label: [vendor(b), model(b)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" "),
                transport,
                platform: detail(b),
            })
        })
        .collect()
}

/// `mmcblk0boot0`, `mmcblk0boot1`, `mmcblk0rpmb`: eMMC hardware partitions that the kernel exposes as disks.
fn is_mmc_aux(name: &str) -> bool {
    name.starts_with("mmcblk") && (name.contains("boot") || name.ends_with("rpmb"))
}

fn numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The directory the root-owned `blankslate-loop` wrapper keeps its backing files in (PRD §11, §13.4).
pub const TEST_LOOP_DIR: &str = "/var/lib/blankslate-loop/";

/// Present in a binary only when core was built with `test-devices`; the release check (`crates/cli/tests/
/// release_build.rs`) looks for it, and the loop suite checks that its binaries have it. Read through `black_box`
/// in [`transport_of`] so the string survives linking.
#[cfg(feature = "test-devices")]
pub const TEST_DEVICES_MARKER: &str = "BLANKSLATE_TEST_DEVICES_BUILD";

/// Whether a loop device's backing file is one the test wrapper made: under [`TEST_LOOP_DIR`] (not a sibling that
/// merely starts with its name) with no `..` component. Always compiled and tested; only the `test-devices`
/// feature acts on it, in [`transport_of`].
#[must_use]
pub fn is_wrapper_backing_file(path: &str) -> bool {
    path.strip_prefix(TEST_LOOP_DIR)
        .is_some_and(|rest| !rest.is_empty() && !rest.split('/').any(|c| c == ".."))
}

/// The transport of a whole disk. Virtual kinds come first, so a USB optical drive is `Virtual(Optical)`, not `Usb`.
///
/// With the `test-devices` feature (never a default, PRD §11) a loop device backed by a file of the test wrapper
/// is a USB stick, so the loop-device suite can wipe it. Every other loop device stays `Virtual`.
#[must_use]
pub fn transport_of(b: &SnapBlock) -> Transport {
    let n = b.name.as_str();
    let virt = |k| Transport::Virtual { virtual_kind: k };
    #[cfg(feature = "test-devices")]
    if std::hint::black_box(TEST_DEVICES_MARKER).is_empty() {
        unreachable!();
    }
    #[cfg(feature = "test-devices")]
    if numbered(n, "loop") && b.loop_backing_file.as_deref().is_some_and(is_wrapper_backing_file) {
        return Transport::Usb { speed_mbps: None };
    }
    if b.prop("ID_CDROM") == Some("1") || numbered(n, "sr") {
        return virt(VirtualKind::Optical);
    }
    if numbered(n, "loop") {
        return virt(VirtualKind::Loop);
    }
    if numbered(n, "zram") {
        return virt(VirtualKind::Zram);
    }
    if numbered(n, "ram") {
        return virt(VirtualKind::Ram);
    }
    if numbered(n, "nbd") {
        return virt(VirtualKind::Nbd);
    }
    if numbered(n, "dm-") {
        return virt(VirtualKind::DeviceMapper);
    }
    if numbered(n, "md") {
        return virt(VirtualKind::Md);
    }
    if n.starts_with("mmcblk") {
        return match b.device_type.as_deref() {
            Some("SD") => Transport::SdMmc,
            Some("MMC") => Transport::Emmc,
            _ => Transport::Other,
        };
    }
    if n.starts_with("nvme") {
        return Transport::Nvme;
    }
    match b.prop("ID_BUS") {
        Some("usb") => Transport::Usb {
            speed_mbps: b.usb_speed_mbps,
        },
        _ if b.sysfs_path.contains("/virtio") => Transport::Virtio,
        Some("ata") => Transport::Sata,
        Some("scsi") => Transport::Scsi,
        _ => Transport::Other,
    }
}

fn clean(s: &str) -> String {
    s.replace('_', " ").trim().to_string()
}

fn vendor(b: &SnapBlock) -> Option<String> {
    b.prop("ID_VENDOR").map(clean).filter(|s| !s.is_empty())
}

fn model(b: &SnapBlock) -> Option<String> {
    b.prop("ID_MODEL").map(clean).filter(|s| !s.is_empty())
}

fn detail(b: &SnapBlock) -> PlatformDetail {
    PlatformDetail {
        kernel_name: b.name.clone(),
        major_minor: b.major_minor.clone(),
    }
}

/// The stable `/dev/disk/by-id` link (PRD §4.2): a vendor/serial one, not a `wwn-` / `nvme-eui.` alias.
fn by_id(b: &SnapBlock) -> Option<String> {
    let links = b.prop("DEVLINKS")?;
    let mut ids: Vec<&str> = links
        .split_whitespace()
        .filter(|l| l.starts_with("/dev/disk/by-id/"))
        .collect();
    ids.sort_unstable();
    ids.iter()
        .find(|l| !l["/dev/disk/by-id/".len()..].starts_with("wwn-") && !l.contains("nvme-eui."))
        .or(ids.first())
        .map(|s| (*s).to_string())
}

fn media_of(b: &SnapBlock, transport: &Transport) -> Media {
    match transport {
        Transport::Usb { .. } if b.prop("ID_DRIVE_FLASH_SD") == Some("1") => Media::SdCard,
        Transport::Usb { .. } => Media::UsbStick,
        Transport::SdMmc => Media::SdCard,
        Transport::Virtual {
            virtual_kind: VirtualKind::Optical,
        } => Media::Optical,
        Transport::Virtual { .. } => Media::Virtual,
        _ => Media::Disk,
    }
}

fn device(snapshot: &SystemSnapshot, b: &SnapBlock) -> Device {
    let transport = transport_of(b);
    let media = media_of(b, &transport);
    let fingerprint = Fingerprint {
        transport,
        bus_path: b.prop("ID_PATH").map(str::to_string),
        vendor: vendor(b),
        model: model(b),
        serial: b.prop("ID_SERIAL_SHORT").map(str::to_string),
        capacity_bytes: b.capacity_bytes(),
        logical_sector: b.logical_sector,
        physical_sector: b.physical_sector,
        diskseq: b.diskseq,
        by_id: by_id(b),
        sysfs_path: b.sysfs_path.clone(),
    };
    let partitions = snapshot
        .block_devices
        .iter()
        .filter(|p| p.parent.as_deref() == Some(b.name.as_str()))
        .map(|p| {
            let mut mount_points: Vec<String> = snapshot
                .mounts
                .iter()
                .filter(|m| snapshot.mounted_on(m).contains(&p.name.as_str()))
                .map(|m| m.mount_point.clone())
                .collect();
            mount_points.sort();
            mount_points.dedup();
            Partition {
                name: p.name.clone(),
                fs_type: p.prop("ID_FS_TYPE").map(str::to_string),
                label: p.prop("ID_FS_LABEL").map(str::to_string),
                capacity_bytes: p.capacity_bytes(),
                mount_points,
            }
        })
        .collect();
    let mut mount_points: Vec<String> = snapshot
        .mounts
        .iter()
        .filter(|m| snapshot.mounted_on(m).contains(&b.name.as_str()))
        .map(|m| m.mount_point.clone())
        .collect();
    mount_points.sort();
    mount_points.dedup();
    Device {
        display_tag: display_tag(&fingerprint, media),
        fingerprint,
        media,
        removable_hint: b.removable,
        read_only: b.read_only,
        discard_supported: b.discard_max_bytes > 0,
        partitions,
        mount_points,
        platform: detail(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_backing_files_are_only_those_under_the_wrapper_directory() {
        assert!(is_wrapper_backing_file("/var/lib/blankslate-loop/a.img"));
        assert!(is_wrapper_backing_file("/var/lib/blankslate-loop/sub/a.img"));
        assert!(!is_wrapper_backing_file("/var/lib/blankslate-loop/"));
        assert!(!is_wrapper_backing_file("/var/lib/blankslate-loop"));
        assert!(!is_wrapper_backing_file("/var/lib/blankslate-loop-x/a.img"));
        assert!(!is_wrapper_backing_file("/var/lib/blankslate-loop/../snapd/a.img"));
        assert!(!is_wrapper_backing_file("/var/lib/blankslate-loop/a/../../b.img"));
        assert!(!is_wrapper_backing_file("/tmp/var/lib/blankslate-loop/a.img"));
        assert!(!is_wrapper_backing_file("/var/lib/snapd/snaps/core.snap"));
        assert!(!is_wrapper_backing_file(""));
    }
}
