mod common;

use blankslate_core::{
    Block, Device, Reason, SystemSnapshot, Transport, Verdict, VirtualKind, classify, discover, empty_slots,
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

fn wipeable() -> Verdict {
    Verdict::Wipeable { warnings: vec![] }
}

fn blocked_mount(point: &str) -> Verdict {
    Verdict::Blocked {
        blocks: vec![Block::Mounted {
            mount_points: vec![point.into()],
        }],
        warnings: vec![],
    }
}

/// The stick of the mounted-stick fixtures: nothing protects it, but it is mounted.
fn photos() -> Verdict {
    blocked_mount("/media/ana/PHOTOS")
}

fn untraceable(mounts: &[&str]) -> Verdict {
    protected(Reason::SystemUntraceable {
        mounts: mounts.iter().map(|m| (*m).to_string()).collect(),
    })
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
    assert!(v.contains(&("sr0".to_string(), protected(Reason::Optical))));
    for (name, verdict) in &v {
        if name.starts_with("loop") {
            assert_eq!(verdict, &virt(VirtualKind::Loop), "{name}");
        }
        assert_ne!(verdict, &wipeable(), "{name}");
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
            // The walk follows / down through dm-1 (LVM) and dm-0 (LUKS) to the NVMe disk: every layer is system.
            ("nvme0n1".to_string(), system(&["/", "/boot", "/boot/efi"])),
            ("dm-0".to_string(), system(&["/"])),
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
            ("sdb".to_string(), photos())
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
    assert_eq!(v[1], ("mmcblk0".to_string(), wipeable()));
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
    assert!(v.contains(&("sdb".to_string(), wipeable())), "{v:?}");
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
    assert!(v.contains(&("sdb".to_string(), wipeable())), "{v:?}");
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
            ("mmcblk1".to_string(), wipeable()),
            ("nvme0n1".to_string(), system(&["/"])),
        ]
    );
}

#[test]
fn six_terabyte_usb_disk_is_too_large() {
    let s = load("usb-hdd-6tb");
    let v = verdicts(&s);
    assert_eq!(
        v[1],
        (
            "sdb".to_string(),
            protected(Reason::TooLarge {
                capacity_bytes: 6_001_175_035_904
            })
        )
    );
    assert!(find(&discover(&s), "sdb").display_tag.contains("6 TB"));
}

#[test]
fn luks_root_on_usb_is_protected_as_a_system_disk() {
    let s = load("luks-root-on-usb");
    let v = verdicts(&s);
    assert!(v.contains(&("sdb".to_string(), system(&["/"]))), "{v:?}");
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
    assert!(verdicts(&s).contains(&("sdb".to_string(), protected(Reason::Optical))));
}

#[test]
fn snapshot_without_new_fields_still_loads() {
    let s: SystemSnapshot = serde_json::from_str(r#"{"block_devices": [], "mounts": []}"#).unwrap();
    assert_eq!((s.version, s.note, s.swaps.len()), (1, None, 0));
}

// ---- The M1 gate (bs-56o): each refusal has a triggering fixture and a near miss that stays wipeable. ----

use blankslate_core::{DmInfo, DmKind, Holder, HolderKind, MdInfo, MountEntry};

fn sdb(s: &SystemSnapshot) -> Verdict {
    verdicts(s)
        .into_iter()
        .find(|(n, _)| n == "sdb")
        .unwrap_or_else(|| panic!("no sdb in {s:?}"))
        .1
}

fn in_use(kind: HolderKind, name: &str) -> Verdict {
    protected(Reason::InUse {
        holders: vec![Holder {
            kind,
            name: name.into(),
        }],
    })
}

fn clear_holders(s: &mut SystemSnapshot) {
    for b in &mut s.block_devices {
        b.holders.clear();
    }
}

fn drop_block(s: &mut SystemSnapshot, name: &str) {
    s.block_devices.retain(|b| b.name != name);
}

fn set_swaps(s: &mut SystemSnapshot, swaps: &[&str], swap_devices: &[&str]) {
    s.swaps = swaps.iter().map(|x| (*x).to_string()).collect();
    s.swap_devices = swap_devices.iter().map(|x| (*x).to_string()).collect();
}

#[test]
fn md_member_stick_is_in_use_until_the_array_stops() {
    let mut s = load("md-member-stick");
    assert_eq!(sdb(&s), in_use(HolderKind::Md, "md0"));
    clear_holders(&mut s);
    drop_block(&mut s, "md0");
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn swap_on_stick_is_refused_wherever_the_swap_is_named() {
    let mut s = load("swap-on-stick");
    assert_eq!(sdb(&s), protected(Reason::Swap));
    // Either source alone gives the same answer: a snapshot with only `swaps` (the old shape) is as safe.
    let mut only_paths = s.clone();
    only_paths.swap_devices.clear();
    assert_eq!(sdb(&only_paths), protected(Reason::Swap));
    let mut only_numbers = s.clone();
    only_numbers.swaps.clear();
    assert_eq!(sdb(&only_numbers), protected(Reason::Swap));
    // Near miss: the swap is on the system disk's ESP partition, not the stick.
    set_swaps(&mut s, &["/dev/sda1"], &["8:1"]);
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn swap_file_on_a_stick_filesystem_is_refused() {
    let mut s = load("usb-stick-mounted");
    set_swaps(&mut s, &["/media/ana/PHOTOS/swapfile"], &[]);
    assert_eq!(sdb(&s), protected(Reason::Swap));
    // Near miss: a swap file on the root filesystem.
    set_swaps(&mut s, &["/swapfile"], &[]);
    assert_eq!(sdb(&s), photos());
}

#[test]
fn unresolvable_swap_refuses_every_device() {
    let mut s = load("usb-stick-mounted");
    for entry in ["/dev/ghost0", "/nowhere/at/all"] {
        // No mount contains the second path in a snapshot without `/`; give it a mount-less shape by naming a device.
        set_swaps(&mut s, &[entry], &[]);
        let v = sdb(&s);
        // `/nowhere/at/all` sits under `/`, so it resolves to the system disk and the stick stays wipeable.
        if entry.starts_with("/dev/") {
            assert_eq!(v, protected(Reason::Swap), "{entry}");
        } else {
            assert_eq!(v, photos(), "{entry}");
        }
    }
    set_swaps(&mut s, &[], &["99:99"]);
    assert_eq!(sdb(&s), protected(Reason::Swap));
    // A swap file that no mount contains (the snapshot has no `/` entry to catch it) is unresolved too.
    let mut no_mounts = load("usb-stick-mounted");
    no_mounts.mounts.retain(|m| m.mount_point != "/");
    set_swaps(&mut no_mounts, &["/nowhere/at/all"], &[]);
    assert_eq!(sdb(&no_mounts), protected(Reason::Swap));
}

#[test]
fn swap_logical_volume_over_a_stick_is_swap() {
    let mut s = load("swap-lv-over-stick");
    assert_eq!(sdb(&s), protected(Reason::Swap));
    let mut by_path = s.clone();
    by_path.swap_devices.clear();
    assert_eq!(
        sdb(&by_path),
        protected(Reason::Swap),
        "the /dev/mapper link resolves through DEVLINKS"
    );
    // Near miss: swap on the system disk and no volume on the stick.
    set_swaps(&mut s, &["/dev/sda1"], &["8:1"]);
    clear_holders(&mut s);
    drop_block(&mut s, "dm-0");
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn lvm_pv_in_an_active_volume_group_is_in_use() {
    let mut s = load("lvm-pv-on-stick");
    assert_eq!(sdb(&s), in_use(HolderKind::Lvm, "dm-0"));
    // Near miss: volume group deactivated.
    clear_holders(&mut s);
    drop_block(&mut s, "dm-0");
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn open_non_essential_luks_mapping_is_in_use() {
    let mut s = load("luks-open-on-stick");
    assert_eq!(sdb(&s), in_use(HolderKind::Luks, "dm-0"));
    // Near miss: container closed.
    clear_holders(&mut s);
    drop_block(&mut s, "dm-0");
    s.mounts.retain(|m| m.mount_point != "/media/ana/SECRET");
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn running_from_a_stick_is_refused() {
    let mut s = load("running-from-stick");
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
    // Near miss: running from the root filesystem.
    s.running_from = vec!["8:2".into()];
    assert_eq!(sdb(&s), blocked_mount("/media/ana/APP"));
}

#[test]
fn running_from_luks_over_a_stick_is_refused() {
    let mut s = load("running-from-luks-over-stick");
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
    // Near miss: running from the root filesystem, and the volume closed.
    s.running_from = vec!["8:2".into()];
    clear_holders(&mut s);
    drop_block(&mut s, "dm-0");
    s.mounts.retain(|m| m.mount_point != "/opt/tools");
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn running_from_an_unknown_filesystem_refuses_every_device() {
    let mut s = load("usb-stick-mounted");
    s.running_from = vec!["99:99".into()];
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
}

#[test]
fn a_caller_on_tmpfs_adds_no_refusal() {
    // bs-6ef: the helper adds its caller's filesystem to `running_from`. A CLI copied to /tmp is on a tmpfs, which is
    // in mountinfo with an anonymous number and no block source; with no loop media it traces to no device.
    let mut s = load("usb-stick-mounted");
    let before = sdb(&s);
    s.mounts.push(MountEntry {
        major_minor: "0:50".into(),
        root: "/".into(),
        mount_point: "/tmp".into(),
        fs_type: "tmpfs".into(),
        source: "tmpfs".into(),
        super_options: String::new(),
    });
    s.running_from.push("0:50".into());
    assert_eq!(sdb(&s), before);
}

fn fuse_mount(fs_type: &str, source: &str) -> MountEntry {
    MountEntry {
        major_minor: "0:51".into(),
        root: "/".into(),
        mount_point: "/mnt/fuse".into(),
        fs_type: fs_type.into(),
        source: source.into(),
        super_options: String::new(),
    }
}

#[test]
fn a_caller_on_a_dev_fuse_mount_adds_no_refusal() {
    // bs-4x7e: libfuse's default fsname is /dev/fuse, the control node and no block device. A caller on such a mount
    // traces to no disk, as on tmpfs; the verdicts stay what they were.
    let mut s = load("usb-stick-mounted");
    let before = sdb(&s);
    for fs_type in ["fuse", "fuse.sshfs"] {
        s.mounts.retain(|m| m.mount_point != "/mnt/fuse");
        s.mounts.push(fuse_mount(fs_type, "/dev/fuse"));
        s.running_from = vec!["0:51".into()];
        assert_eq!(sdb(&s), before, "{fs_type}");
    }
}

#[test]
fn a_dev_fuse_caller_is_treated_like_a_tmpfs_one_when_loop_media_exist() {
    // bs-4x7e review 3: both name no block device, so both stand for every loop-backed medium.
    let verdict = |fs_type: &str, source: &str| {
        let mut s = load("casper-live-usb");
        s.mounts.push(fuse_mount(fs_type, source));
        s.running_from.push("0:51".into());
        sdb(&s)
    };
    assert_eq!(verdict("fuse", "/dev/fuse"), verdict("tmpfs", "tmpfs"));
}

#[test]
fn an_essential_mount_on_dev_fuse_still_refuses_everything() {
    // bs-4x7e review 1: the exemption is for callers; a root or /home on /dev/fuse cannot be traced to its disks.
    let mut s = load("usb-stick-mounted");
    s.mounts.push(MountEntry {
        mount_point: "/home".into(),
        ..fuse_mount("fuse", "/dev/fuse")
    });
    assert_eq!(sdb(&s), untraceable(&["/home"]));
}

#[test]
fn a_dev_fuse_caller_still_refuses_a_stick_it_also_runs_from() {
    let mut s = load("running-from-stick");
    s.mounts.push(fuse_mount("fuse", "/dev/fuse"));
    s.running_from.push("0:51".into());
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
}

#[test]
fn an_unmatched_dev_source_on_a_caller_mount_still_refuses_everything() {
    // Near misses of bs-4x7e: only the exact /dev/fuse source of a fuse mount is exempt.
    for (fs_type, source) in [("ext4", "/dev/fuse"), ("fuseblk", "/dev/sdz9"), ("fuse", "/dev/fuse2")] {
        let mut s = load("usb-stick-mounted");
        s.mounts.push(fuse_mount(fs_type, source));
        s.running_from.push("0:51".into());
        assert_eq!(sdb(&s), protected(Reason::RunningFrom), "{fs_type} {source}");
    }
}

#[test]
fn running_from_an_anonymous_device_resolves_through_its_mount_source() {
    let mut s = load("usb-stick-mounted");
    // A btrfs-like mount on the stick: only the source names the device.
    let m = s
        .mounts
        .iter_mut()
        .find(|m| m.mount_point == "/media/ana/PHOTOS")
        .unwrap();
    m.major_minor = "0:77".into();
    s.running_from = vec!["0:77".into()];
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
}

#[test]
fn a_version_1_snapshot_has_no_running_from_data_so_that_refusal_is_inactive() {
    let s = load("usb-stick-mounted");
    assert_eq!((s.version, s.running_from.len(), s.swap_devices.len()), (1, 0, 0));
    assert_eq!(sdb(&s), photos());
}

#[test]
fn the_new_fixtures_are_version_2() {
    for name in [
        "md-member-stick",
        "swap-on-stick",
        "lvm-pv-on-stick",
        "luks-open-on-stick",
        "running-from-stick",
        "serialless-sticks-one-path",
        "swap-lv-over-stick",
        "running-from-luks-over-stick",
    ] {
        assert_eq!(load(name).version, 2, "{name}");
    }
}

#[test]
fn an_essential_mount_with_a_device_source_no_block_device_carries_refuses_everything() {
    let mut s = load("usb-stick-mounted");
    s.mounts.push(common::mount("9:9", "/", "/home", "ext4", "/dev/ghost"));
    assert_eq!(sdb(&s), untraceable(&["/home"]));
}

#[test]
fn a_slave_missing_from_the_snapshot_refuses_everything() {
    let mut s = load("usb-stick-mounted");
    let mut dm = s.block_devices[0].clone();
    dm.name = "dm-9".into();
    dm.parent = None;
    dm.major_minor = "252:9".into();
    dm.holders.clear();
    dm.slaves = vec!["ghost".into()];
    s.block_devices.push(dm);
    s.mounts
        .push(common::mount("252:9", "/", "/var", "ext4", "/dev/mapper/x"));
    assert_eq!(sdb(&s), untraceable(&["/var"]));
}

#[test]
fn a_cyclic_stack_ends_and_stays_system() {
    let mut s = load("usb-stick-mounted");
    for (name, mm, slave) in [("dm-8", "252:8", "dm-9"), ("dm-9", "252:9", "dm-8")] {
        let mut dm = s.block_devices[0].clone();
        dm.name = name.into();
        dm.parent = None;
        dm.major_minor = mm.into();
        dm.holders.clear();
        dm.slaves = vec![slave.into()];
        s.block_devices.push(dm);
    }
    s.mounts.push(common::mount("252:8", "/", "/var", "ext4", "/dev/dm-8"));
    let v = verdicts(&s);
    assert!(v.contains(&("dm-8".to_string(), system(&["/var"]))), "{v:?}");
    assert!(v.contains(&("dm-9".to_string(), system(&["/var"]))), "{v:?}");
    assert_eq!(
        sdb(&s),
        photos(),
        "a cycle that does not reach the stick leaves it wipeable"
    );
}

#[test]
fn a_holder_with_no_dm_or_md_details_is_still_in_use() {
    let mut s = load("lvm-pv-on-stick");
    for b in &mut s.block_devices {
        b.dm = None;
        b.md = None;
    }
    assert_eq!(sdb(&s), in_use(HolderKind::DeviceMapper, "dm-0"));
    // Unknown stacking (multipath, bcache) fails safe too.
    s.block_devices.iter_mut().find(|b| b.name == "sdb1").unwrap().holders = vec!["bcache0".into()];
    assert_eq!(sdb(&s), in_use(HolderKind::Other, "bcache0"));
}

#[test]
fn dm_and_md_details_round_trip_and_default_to_none() {
    let s = load("md-member-stick");
    let md0 = s.block("md0").unwrap();
    assert_eq!(
        md0.md,
        Some(MdInfo {
            level: "raid1".into(),
            members: vec!["sdb1".into()]
        })
    );
    let l = load("lvm-pv-on-stick");
    assert_eq!(
        l.block("dm-0").unwrap().dm.as_ref().map(|d: &DmInfo| d.kind),
        Some(DmKind::Lvm)
    );
    assert!(l.block("sdb1").unwrap().dm.is_none());
}

#[test]
fn serialless_sticks_on_one_bus_path_do_not_match_each_other() {
    let s = load("serialless-sticks-one-path");
    let d = discover(&s);
    let (b, c) = (find(&d, "sdb"), find(&d, "sdc"));
    assert_eq!(b.fingerprint.bus_path, c.fingerprint.bus_path);
    assert_eq!(
        (b.fingerprint.serial.clone(), c.fingerprint.serial.clone()),
        (None, None)
    );
    let diff = b.fingerprint.matches(&c.fingerprint).unwrap_err();
    assert_eq!(diff.field, "capacity_bytes");
    // Each matches itself, and is still a candidate.
    assert_eq!(b.fingerprint.matches(&b.fingerprint.clone()), Ok(()));
    assert_eq!(classify(&s, b), wipeable());
    // Sticks that differ only in sysfs path (the same model and size on one port) are told apart by it.
    let mut other = b.fingerprint.clone();
    other.sysfs_path = c.fingerprint.sysfs_path.clone();
    assert_eq!(b.fingerprint.matches(&other).unwrap_err().field, "sysfs_path");
}

#[cfg(feature = "test-devices")]
mod test_devices {
    use super::*;

    fn with_loops() -> SystemSnapshot {
        let mut s = load("usb-stick-mounted");
        for (name, mm, file) in [
            ("loop7", "7:7", "/var/lib/blankslate-loop/stick1.img"),
            ("loop8", "7:8", "/var/lib/snapd/snaps/core22_1.snap"),
            ("loop9", "7:9", "/var/lib/blankslate-loop/../snapd/x.img"),
        ] {
            let mut l = s.block_devices[0].clone();
            l.name = name.into();
            l.major_minor = mm.into();
            l.parent = None;
            l.holders.clear();
            l.udev.clear();
            l.removable = false;
            l.loop_backing_file = Some(file.into());
            s.block_devices.push(l);
        }
        s
    }

    #[test]
    fn a_wrapper_loop_is_a_candidate_and_every_other_loop_stays_virtual() {
        let v = verdicts(&with_loops());
        let get = |n: &str| v.iter().find(|(x, _)| x == n).unwrap().1.clone();
        assert_eq!(get("loop7"), wipeable());
        assert_eq!(get("loop8"), virt(VirtualKind::Loop));
        assert_eq!(get("loop9"), virt(VirtualKind::Loop));
    }
}

#[cfg(not(feature = "test-devices"))]
#[test]
fn without_test_devices_every_loop_is_virtual() {
    let mut s = load("usb-stick-mounted");
    let mut l = s.block_devices[0].clone();
    l.name = "loop7".into();
    l.major_minor = "7:7".into();
    l.parent = None;
    l.udev.clear();
    l.loop_backing_file = Some("/var/lib/blankslate-loop/stick1.img".into());
    s.block_devices.push(l);
    let v = verdicts(&s);
    assert!(v.contains(&("loop7".to_string(), virt(VirtualKind::Loop))), "{v:?}");
}

#[test]
fn root_on_a_filesystem_without_a_block_source_refuses_every_device() {
    let mut s = load("usb-stick-mounted");
    let root = s.mounts.iter_mut().find(|m| m.mount_point == "/").unwrap();
    root.fs_type = "zfs".into();
    root.source = "rpool/ROOT/ubuntu".into();
    root.major_minor = "0:50".into();
    assert!(matches!(
        sdb(&s),
        Verdict::Protected {
            reason: Reason::SystemUntraceable { .. }
        }
    ));
    // Near miss: an overlay root is the live-medium shape and keeps its own handling.
    let root = s.mounts.iter_mut().find(|m| m.mount_point == "/").unwrap();
    root.fs_type = "overlay".into();
    root.source = "overlay".into();
    assert_eq!(sdb(&s), photos());
}

fn verdict_of(s: &SystemSnapshot, name: &str) -> Verdict {
    verdicts(s)
        .into_iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name} in {s:?}"))
        .1
}

#[test]
fn the_btrfs_fixtures_are_version_3() {
    for name in [
        "btrfs-raid1-root-with-stick",
        "btrfs-single-root",
        "btrfs-data-on-two-sticks",
        "bcachefs-root-with-stick",
    ] {
        assert_eq!(load(name).version, 3, "{name}");
    }
}

#[test]
fn a_stick_that_is_a_btrfs_raid1_member_of_root_is_a_system_disk() {
    let mut s = load("btrfs-raid1-root-with-stick");
    assert_eq!(sdb(&s), system(&["/"]));
    assert_eq!(verdict_of(&s, "sda"), system(&["/boot/efi", "/"]));
    // Near miss: the stick is not in the member list (the single-device shape), so it is a plain stick.
    s.btrfs[0].members = vec!["sda2".into()];
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn a_btrfs_root_without_a_member_list_refuses_everything() {
    // A snapshot from before version 3, or one whose sysfs could not be read: fail closed.
    for name in ["btrfs-raid1-root-with-stick", "btrfs-single-root"] {
        let mut s = load(name);
        s.btrfs.clear();
        assert_eq!(sdb(&s), untraceable(&["/"]), "{name}");
    }
}

#[test]
fn a_btrfs_member_missing_from_the_snapshot_refuses_everything() {
    let mut s = load("btrfs-raid1-root-with-stick");
    s.btrfs[0].members = vec!["sda2".into(), "sdz9".into()];
    assert_eq!(sdb(&s), untraceable(&["/"]));
}

#[test]
fn a_single_device_btrfs_root_is_unchanged() {
    let s = load("btrfs-single-root");
    assert_eq!(sdb(&s), wipeable());
    assert_eq!(verdict_of(&s, "sda"), system(&["/boot/efi", "/"]));
}

#[test]
fn btrfs_data_on_two_sticks_is_never_a_system_disk() {
    let mut s = load("btrfs-data-on-two-sticks");
    for name in ["sdb", "sdc"] {
        let v = verdict_of(&s, name);
        assert!(
            !matches!(
                v,
                Verdict::Protected {
                    reason: Reason::SystemDisk { .. } | Reason::SystemUntraceable { .. }
                }
            ),
            "{name}: {v:?}"
        );
    }
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    // bs-dyz: the member mountinfo does not name is attributed the mount too.
    assert_eq!(verdict_of(&s, "sdc"), blocked_mount("/mnt"));
    // The same filesystem mounted at /home is essential, and then both sticks are system disks.
    s.mounts.last_mut().unwrap().mount_point = "/home".into();
    assert_eq!(sdb(&s), system(&["/home"]));
    assert_eq!(verdict_of(&s, "sdc"), system(&["/home"]));
}

#[test]
fn a_btrfs_member_is_mounted_only_while_the_filesystem_lists_it() {
    let mut s = load("btrfs-data-on-two-sticks");
    let sdc1 = |s: &SystemSnapshot| {
        let d = discover(s)
            .into_iter()
            .find(|d| d.platform.kernel_name == "sdc")
            .unwrap();
        d.partitions[0].mount_points.clone()
    };
    assert_eq!(sdc1(&s), vec!["/mnt".to_string()]);
    // Near miss: sdc1 is not in the member list, so the mount is not on it.
    s.btrfs[0].members.retain(|m| m != "sdc1");
    assert_eq!(sdc1(&s), Vec::<String>::new());
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
}

#[test]
fn a_btrfs_member_that_is_a_whole_disk_is_mounted_too() {
    let mut s = load("btrfs-data-on-two-sticks");
    // A member with no partition table is the disk itself; it lands in the same family match as a partition.
    s.btrfs[0].members = vec!["sdb1".into(), "sdc".into()];
    assert_eq!(verdict_of(&s, "sdc"), blocked_mount("/mnt"));
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    // Near miss: a member list naming neither sdc nor sdc1 leaves it alone.
    s.btrfs[0].members = vec!["sdb1".into()];
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
}

#[test]
fn a_bcachefs_source_lists_every_member() {
    let mut s = load("bcachefs-root-with-stick");
    assert_eq!(sdb(&s), system(&["/"]));
    // Near miss: a source that names only the internal disk leaves the stick alone.
    s.mounts.retain(|m| m.mount_point != "/");
    s.mounts.push(common::mount("0:45", "/", "/", "bcachefs", "/dev/sda2"));
    assert_eq!(sdb(&s), wipeable());
    // A member that is no known block device cannot be traced.
    s.mounts.retain(|m| m.mount_point != "/");
    s.mounts
        .push(common::mount("0:45", "/", "/", "bcachefs", "/dev/sda2:/dev/ghost"));
    assert_eq!(sdb(&s), untraceable(&["/"]));
}

#[test]
fn every_member_of_a_non_essential_bcachefs_is_mounted() {
    // bs-z5ey: a bcachefs at /mnt over two sticks; mountinfo names both joined with ':'.
    let mut s = load("btrfs-data-on-two-sticks");
    s.btrfs.clear();
    s.mounts.retain(|m| m.mount_point != "/mnt");
    s.mounts
        .push(common::mount("0:45", "/", "/mnt", "bcachefs", "/dev/sdb1:/dev/sdc1"));
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    assert_eq!(verdict_of(&s, "sdc"), blocked_mount("/mnt"));
    // Near miss: a source naming only sdb1 leaves sdc alone.
    s.mounts.last_mut().unwrap().source = "/dev/sdb1".into();
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
    // A member that is no known block device blocks nobody it does not name.
    s.mounts.last_mut().unwrap().source = "/dev/sdb1:/dev/ghost".into();
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
    // The same filesystem mounted at / is essential, and then both sticks are system disks.
    s.mounts.last_mut().unwrap().source = "/dev/sdb1:/dev/sdc1".into();
    s.mounts.last_mut().unwrap().mount_point = "/".into();
    assert_eq!(sdb(&s), system(&["/"]));
    assert_eq!(verdict_of(&s, "sdc"), system(&["/"]));
}

#[test]
fn a_non_essential_bcachefs_lists_its_mount_on_every_member() {
    // bs-z5ey: the internal-disk member's partition lists the mount too, not only the stick.
    let mut s = load("bcachefs-root-with-stick");
    for m in s.mounts.iter_mut().filter(|m| m.fs_type == "bcachefs") {
        m.mount_point = "/mnt".into();
    }
    let mounts_of = |s: &SystemSnapshot, disk: &str, part: usize| {
        discover(s)
            .into_iter()
            .find(|d| d.platform.kernel_name == disk)
            .unwrap()
            .partitions[part]
            .mount_points
            .clone()
    };
    assert_eq!(mounts_of(&s, "sda", 1), vec!["/mnt".to_string()]);
    assert_eq!(mounts_of(&s, "sdb", 0), vec!["/mnt".to_string()]);
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    // Near miss: a source naming only sda2 leaves the stick alone.
    s.mounts.iter_mut().find(|m| m.fs_type == "bcachefs").unwrap().source = "/dev/sda2".into();
    assert_eq!(mounts_of(&s, "sdb", 0), Vec::<String>::new());
    assert_eq!(sdb(&s), wipeable());
}

#[test]
fn a_bcachefs_source_that_is_one_udev_link_with_a_colon_is_not_split() {
    // bs-z5ey: by-id links end in `-0:0`; the whole source names one device.
    let mut s = load("btrfs-data-on-two-sticks");
    s.btrfs.clear();
    let link = "/dev/disk/by-id/usb-Vendor_Stick-0:0-part1";
    let b = s.block_devices.iter_mut().find(|b| b.name == "sdb1").unwrap();
    b.udev.insert("DEVLINKS".into(), link.into());
    s.mounts.retain(|m| m.mount_point != "/mnt");
    s.mounts.push(common::mount("0:45", "/", "/mnt", "bcachefs", link));
    assert_eq!(sdb(&s), blocked_mount("/mnt"));
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
    // The same mount at / is essential and still resolves instead of refusing every device as untraceable.
    s.mounts.last_mut().unwrap().mount_point = "/".into();
    assert_eq!(sdb(&s), system(&["/"]));
    assert_eq!(verdict_of(&s, "sdc"), wipeable());
}

#[test]
fn discard_support_follows_the_disks_discard_max_bytes_and_round_trips() {
    let mut s = load("sd-card-reader");
    assert!(
        discover(&s).iter().all(|d| !d.discard_supported),
        "old snapshots advertise nothing"
    );
    let disk = s.block_devices.iter().position(|b| b.parent.is_none()).unwrap();
    s.block_devices[disk].discard_max_bytes = 4 << 20;
    let name = s.block_devices[disk].name.clone();
    let devices = discover(&s);
    assert!(find(&devices, &name).discard_supported);
    let back: SystemSnapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.block_devices[disk].discard_max_bytes, 4 << 20);
    // Zero is not written, so old and new snapshots of a device without discard look the same.
    s.block_devices[disk].discard_max_bytes = 0;
    assert!(!serde_json::to_string(&s).unwrap().contains("discard_max_bytes"));
}

#[test]
fn diskseq_reaches_the_fingerprint_and_is_not_written_when_zero() {
    let mut s = load("sd-card-reader");
    assert!(
        discover(&s).iter().all(|d| d.fingerprint.diskseq == 0),
        "old snapshots report none"
    );
    let disk = s.block_devices.iter().position(|b| b.parent.is_none()).unwrap();
    let name = s.block_devices[disk].name.clone();
    let before = find(&discover(&s), &name).fingerprint.clone();
    s.block_devices[disk].diskseq = 301;
    let after = find(&discover(&s), &name).fingerprint.clone();
    assert_eq!(after.diskseq, 301);
    // Nothing else moved: the same-size, same-model, same-path replacement differs in diskseq alone.
    assert_eq!(before.matches(&after).unwrap_err().field, "diskseq");
    let back: SystemSnapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.block_devices[disk].diskseq, 301);
    s.block_devices[disk].diskseq = 0;
    assert!(!serde_json::to_string(&s).unwrap().contains("diskseq"));
}
