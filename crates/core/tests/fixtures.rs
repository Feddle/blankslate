mod common;

use blankslate_core::{
    Device, Reason, SystemSnapshot, Transport, Verdict, VirtualKind, classify, discover, empty_slots,
};
use common::{generated, load};

fn verdicts(s: &SystemSnapshot) -> Vec<(String, Verdict)> {
    discover(s)
        .iter()
        .map(|d| (d.platform.kernel_name.clone(), classify(s, d)))
        .collect()
}

fn find<'a>(devices: &'a [Device], name: &str) -> &'a Device {
    devices
        .iter()
        .find(|d| d.platform.kernel_name == name)
        .unwrap_or_else(|| panic!("no device {name}"))
}

fn protected(reason: Reason) -> Verdict {
    Verdict::Protected { reason }
}

fn system(mounts: &[&str]) -> Verdict {
    protected(Reason::SystemDisk {
        mounts: mounts.iter().map(|m| (*m).to_string()).collect(),
    })
}

fn virt(k: VirtualKind) -> Verdict {
    protected(Reason::Virtual { virtual_kind: k })
}

#[test]
fn fixtures_up_to_date() {
    let update = std::env::var_os("BLANKSLATE_UPDATE_FIXTURES").is_some();
    for (name, snapshot) in generated() {
        let path = common::fixtures_dir().join(format!("{name}.json"));
        let json = serde_json::to_string_pretty(&snapshot).unwrap() + "\n";
        if update {
            std::fs::write(&path, &json).unwrap();
        } else {
            let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(
                committed, json,
                "{name}.json is stale: run with BLANKSLATE_UPDATE_FIXTURES=1"
            );
        }
    }
}

#[test]
fn vm_virtio_root_protects_the_system_disk() {
    let s = load("vm-virtio-root");
    let devices = discover(&s);
    let v = verdicts(&s);
    assert!(v.contains(&("vda".to_string(), system(&["/", "/boot/efi"]))), "{v:?}");
    assert!(v.contains(&("sr0".to_string(), virt(VirtualKind::Optical))));
    for (name, verdict) in &v {
        if name.starts_with("loop") {
            assert_eq!(verdict, &virt(VirtualKind::Loop), "{name}");
        }
        assert_ne!(verdict, &Verdict::Candidate, "{name}");
    }
    let vda = find(&devices, "vda");
    assert_eq!(vda.fingerprint.transport, Transport::Virtio);
    assert_eq!(
        vda.partitions.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["vda1", "vda2"]
    );
    assert_eq!(vda.partitions[1].mount_points, ["/"]);
    assert_eq!(vda.partitions[0].fs_type.as_deref(), Some("vfat"));
    assert_eq!(empty_slots(&s), vec![]);
}

#[test]
fn nvme_luks_laptop() {
    let s = load("nvme-luks-laptop");
    assert_eq!(
        verdicts(&s),
        [
            ("nvme0n1".to_string(), system(&["/boot", "/boot/efi"])),
            ("dm-0".to_string(), virt(VirtualKind::DeviceMapper)),
            ("dm-1".to_string(), system(&["/"])),
        ]
    );
    let d = discover(&s);
    assert_eq!(find(&d, "nvme0n1").fingerprint.transport, Transport::Nvme);
    assert_eq!(
        find(&d, "nvme0n1").partitions[2].fs_type.as_deref(),
        Some("crypto_LUKS")
    );
}

#[test]
fn usb_stick_mounted() {
    let s = load("usb-stick-mounted");
    assert_eq!(
        verdicts(&s),
        [
            ("sda".to_string(), system(&["/", "/boot/efi"])),
            ("sdb".to_string(), Verdict::Candidate)
        ]
    );
    let d = discover(&s);
    let stick = find(&d, "sdb");
    assert_eq!(stick.fingerprint.transport, Transport::Usb { speed_mbps: Some(480) });
    assert_eq!(stick.display_tag, "SanDisk Ultra 32 GB · ...4F2A");
    assert_eq!(stick.partitions[0].label.as_deref(), Some("PHOTOS"));
    assert_eq!(stick.partitions[0].mount_points, ["/media/ana/PHOTOS"]);
    assert!(stick.removable_hint);
    assert_eq!(
        stick.fingerprint.by_id.as_deref(),
        Some("/dev/disk/by-id/usb-SanDisk_Ultra_4C530001230508114F2A-0:0")
    );
}

#[test]
fn sd_card_in_builtin_reader() {
    let s = load("sd-card-reader");
    let v = verdicts(&s);
    assert_eq!(v[1], ("mmcblk0".to_string(), Verdict::Candidate));
    let d = discover(&s);
    assert_eq!(find(&d, "mmcblk0").fingerprint.transport, Transport::SdMmc);
    assert_eq!(find(&d, "mmcblk0").partitions[0].label.as_deref(), Some("CAMERA"));
}

#[test]
fn empty_reader_slot_is_a_slot_not_a_device() {
    let s = load("empty-reader-slot");
    assert_eq!(verdicts(&s), [("sda".to_string(), system(&["/", "/boot/efi"]))]);
    let slots = empty_slots(&s);
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].platform.kernel_name, "sdb");
    assert_eq!(slots[0].label, "Generic STORAGE DEVICE");
}

#[test]
fn casper_live_session_protects_the_boot_stick() {
    let s = load("casper-live-usb");
    let v = verdicts(&s);
    // The stick that holds / (through the overlay's medium) is protected with the mount that names it.
    assert!(v.contains(&("sda".to_string(), system(&["/cdrom"]))), "{v:?}");
    assert!(v.contains(&("sdb".to_string(), Verdict::Candidate)), "{v:?}");
    assert!(v.contains(&("loop0".to_string(), virt(VirtualKind::Loop))));
    assert!(v.contains(&(
        "nvme0n1".to_string(),
        protected(Reason::NotRemovable {
            transport: Transport::Nvme
        })
    )));
}

#[test]
fn live_medium_at_an_unlisted_mount_point_is_still_protected() {
    let mut s = load("casper-live-usb");
    for m in &mut s.mounts {
        if m.mount_point == "/cdrom" {
            m.mount_point = "/run/archiso/bootmnt".into();
        }
    }
    for b in &mut s.block_devices {
        if let Some(f) = b.loop_backing_file.as_mut() {
            *f = "/run/archiso/bootmnt/arch/x86_64/airootfs.sfs".into();
        }
    }
    let v = verdicts(&s);
    assert!(
        v.iter().any(|(n, v)| n == "sda"
            && matches!(
                v,
                Verdict::Protected {
                    reason: Reason::SystemDisk { .. }
                }
            )),
        "{v:?}"
    );
    assert!(v.contains(&("sdb".to_string(), Verdict::Candidate)), "{v:?}");
}

#[test]
fn emmc_boot_pseudo_devices_are_not_listed_and_emmc_is_not_removable() {
    let s = load("emmc-boot-partitions");
    assert_eq!(
        verdicts(&s),
        [
            (
                "mmcblk0".to_string(),
                protected(Reason::NotRemovable {
                    transport: Transport::Emmc
                })
            ),
            ("mmcblk1".to_string(), Verdict::Candidate),
            ("nvme0n1".to_string(), system(&["/"])),
        ]
    );
}

#[test]
fn six_terabyte_usb_disk_is_still_a_candidate() {
    let s = load("usb-hdd-6tb");
    let v = verdicts(&s);
    assert_eq!(v[1], ("sdb".to_string(), Verdict::Candidate));
    assert!(find(&discover(&s), "sdb").display_tag.contains("6 TB"));
}

/// KNOWN GAP: M1's holder walk must flip this to `Protected(SystemDisk)` (docs on `classify`).
#[test]
fn luks_root_on_usb_is_a_candidate_until_m1() {
    let s = load("luks-root-on-usb");
    let v = verdicts(&s);
    assert!(v.contains(&("sdb".to_string(), Verdict::Candidate)), "{v:?}");
    assert!(v.contains(&("dm-0".to_string(), system(&["/"]))));
}

#[test]
fn device_udev_has_not_initialised_is_never_listed() {
    let mut s = load("usb-stick-mounted");
    let stick = s.block_devices.iter_mut().find(|b| b.name == "sdb").unwrap();
    stick.udev_initialized = false;
    stick.udev.clear();
    assert!(verdicts(&s).iter().all(|(n, _)| n != "sdb"));
}

#[test]
fn no_media_is_never_a_candidate_even_if_classified_directly() {
    let s = load("usb-stick-mounted");
    let mut dev = find(&discover(&s), "sdb").clone();
    dev.fingerprint.capacity_bytes = 0;
    assert_eq!(classify(&s, &dev), protected(Reason::NoMedium));
}

#[test]
fn read_only_stick_is_protected() {
    let mut s = load("usb-stick-mounted");
    s.block_devices.iter_mut().find(|b| b.name == "sdb").unwrap().read_only = true;
    assert!(verdicts(&s).contains(&("sdb".to_string(), protected(Reason::ReadOnly))));
}

#[test]
fn usb_optical_drive_is_optical_before_usb() {
    let mut s = load("usb-stick-mounted");
    let stick = s.block_devices.iter_mut().find(|b| b.name == "sdb").unwrap();
    stick.udev.insert("ID_CDROM".into(), "1".into());
    assert!(verdicts(&s).contains(&("sdb".to_string(), virt(VirtualKind::Optical))));
}

#[test]
fn snapshot_without_new_fields_still_loads() {
    let s: SystemSnapshot = serde_json::from_str(r#"{"block_devices": [], "mounts": []}"#).unwrap();
    assert_eq!((s.version, s.note, s.swaps.len()), (1, None, 0));
}
