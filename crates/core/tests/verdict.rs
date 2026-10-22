//! Verdict v2 (bs-wa7, PRD §5.1, §5.2): one table row per block, reason and warning, over the builders in `common`.
//! The stick is `sdb` (16 GB, partitions from `stick_part`) beside a SATA system disk.

mod common;

use blankslate_core::{
    Block, OpenBy, OpenProcess, Reason, SnapBlock, SystemSnapshot, Transport, Verdict, VirtualKind, Warning, classify,
    discover,
};
use common::{B, disk, mount, sata_and_stick, snapshot, stick_part, v2};

const GB: u64 = 1_000_000_000;
const EFI: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
const ROOT_X86_64: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
const LINUX_DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

fn build(extra: Vec<B>, mounts: Vec<blankslate_core::MountEntry>) -> SystemSnapshot {
    let (blocks, mounts) = sata_and_stick(extra, mounts);
    v2(snapshot("verdict table", blocks, mounts), &[], &[], &["8:2"])
}

fn block<'a>(s: &'a mut SystemSnapshot, name: &str) -> &'a mut SnapBlock {
    s.block_devices.iter_mut().find(|b| b.name == name).unwrap()
}

fn resize(s: &mut SystemSnapshot, name: &str, bytes: u64) {
    block(s, name).size_sectors = bytes / 512;
}

fn verdict(s: &SystemSnapshot, name: &str) -> Verdict {
    let devices = discover(s);
    let d = devices.iter().find(|d| d.platform.kernel_name == name).expect(name);
    classify(s, d)
}

fn sdb(s: &SystemSnapshot) -> Verdict {
    verdict(s, "sdb")
}

fn wipeable(warnings: Vec<Warning>) -> Verdict {
    Verdict::Wipeable { warnings }
}

fn blocked(blocks: Vec<Block>, warnings: Vec<Warning>) -> Verdict {
    Verdict::Blocked { blocks, warnings }
}

fn protected(reason: Reason) -> Verdict {
    Verdict::Protected { reason }
}

fn mounted(points: &[&str]) -> Block {
    Block::Mounted {
        mount_points: points.iter().map(|p| (*p).to_string()).collect(),
    }
}

fn open_by(mm: &str, pid: u32, comm: &str) -> OpenBy {
    OpenBy {
        major_minor: mm.into(),
        pid,
        comm: comm.into(),
    }
}

fn process(pid: u32, comm: &str) -> OpenProcess {
    OpenProcess { pid, comm: comm.into() }
}

fn stick_mounts() -> Vec<blankslate_core::MountEntry> {
    vec![mount("8:17", "/", "/media/ana/PHOTOS", "vfat", "/dev/sdb1")]
}

fn plain_stick() -> SystemSnapshot {
    build(vec![stick_part(1, "vfat", "ABCD-0002")], vec![])
}

#[test]
fn a_plain_stick_is_wipeable_without_warnings() {
    assert_eq!(sdb(&plain_stick()), wipeable(vec![]));
}

#[test]
fn a_mounted_non_essential_stick_is_blocked_with_its_mount_points() {
    let s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    assert_eq!(sdb(&s), blocked(vec![mounted(&["/media/ana/PHOTOS"])], vec![]));
    // Every mount of the disk and its partitions, sorted and without repeats.
    let mut s = build(
        vec![stick_part(1, "vfat", "ABCD-0002"), stick_part(2, "ext4", "1111")],
        stick_mounts(),
    );
    s.mounts.push(mount("8:18", "/", "/mnt/b", "ext4", "/dev/sdb2"));
    s.mounts.push(mount("8:17", "/data", "/mnt/a", "vfat", "/dev/sdb1"));
    assert_eq!(
        sdb(&s),
        blocked(vec![mounted(&["/media/ana/PHOTOS", "/mnt/a", "/mnt/b"])], vec![])
    );
}

#[test]
fn open_by_names_the_processes_of_the_disk_and_its_partitions_only() {
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], vec![]);
    s.open_by = vec![
        open_by("8:17", 200, "rsync"),
        open_by("8:16", 100, "dd"),
        open_by("8:17", 200, "rsync"),
        // The system disk's number belongs to another device.
        open_by("8:2", 300, "journald"),
    ];
    assert_eq!(
        sdb(&s),
        blocked(
            vec![Block::OpenBy {
                processes: vec![process(100, "dd"), process(200, "rsync")]
            }],
            vec![]
        )
    );
    // Near miss: only the system disk is open.
    s.open_by = vec![open_by("8:2", 300, "journald")];
    assert_eq!(sdb(&s), wipeable(vec![]));
}

#[test]
fn blocks_come_in_a_fixed_order() {
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    resize(&mut s, "sdb", 600 * GB);
    s.open_by = vec![open_by("8:17", 7, "cp")];
    assert_eq!(
        sdb(&s),
        blocked(
            vec![
                mounted(&["/media/ana/PHOTOS"]),
                Block::OpenBy {
                    processes: vec![process(7, "cp")]
                },
                Block::LargeNeedsAck {
                    capacity_bytes: 600 * GB
                },
            ],
            vec![]
        )
    );
}

#[test]
fn size_limits_are_decimal_and_exclusive() {
    let mut s = plain_stick();
    resize(&mut s, "sdb", 600 * GB);
    assert_eq!(
        sdb(&s),
        blocked(
            vec![Block::LargeNeedsAck {
                capacity_bytes: 600 * GB
            }],
            vec![]
        )
    );
    resize(&mut s, "sdb", 512 * GB);
    assert_eq!(sdb(&s), wipeable(vec![]), "exactly 512 GB needs no acknowledgement");
    resize(&mut s, "sdb", 512 * GB + 512);
    assert!(matches!(sdb(&s), Verdict::Blocked { .. }));
    resize(&mut s, "sdb", 4000 * GB);
    assert!(
        matches!(sdb(&s), Verdict::Blocked { .. }),
        "exactly 4 TB is not too large"
    );
    resize(&mut s, "sdb", 6000 * GB);
    assert_eq!(
        sdb(&s),
        protected(Reason::TooLarge {
            capacity_bytes: 6000 * GB
        })
    );
    resize(&mut s, "sdb", 4000 * GB + 512);
    assert!(matches!(
        sdb(&s),
        Verdict::Protected {
            reason: Reason::TooLarge { .. }
        }
    ));
}

#[test]
fn an_optical_drive_is_optical_not_virtual() {
    let sr0 = disk(
        "sr0",
        "11:0",
        700_000_000,
        "/sys/devices/pci0000:00/ata2/host1/target1:0:0/1:0:0:0/block/sr0",
    )
    .removable()
    .udev(&[("ID_CDROM", "1"), ("ID_BUS", "ata")]);
    let s = build(vec![stick_part(1, "vfat", "ABCD-0002"), sr0], vec![]);
    assert_eq!(verdict(&s, "sr0"), protected(Reason::Optical));
    // Near miss: a loop device stays Virtual.
    let loop0 = disk("loop0", "7:0", GB, "/sys/devices/virtual/block/loop0");
    let s = build(vec![loop0], vec![]);
    assert_eq!(
        verdict(&s, "loop0"),
        protected(Reason::Virtual {
            virtual_kind: VirtualKind::Loop
        })
    );
}

#[test]
fn an_internal_disk_with_holders_is_not_removable_before_it_is_in_use() {
    let sdc = disk(
        "sdc",
        "8:32",
        2000 * GB,
        "/sys/devices/pci0000:00/ata3/host2/target2:0:0/2:0:0:0/block/sdc",
    )
    .udev(&[("ID_BUS", "ata")])
    .holders(&["dm-3"]);
    let dm = disk("dm-3", "252:3", 2000 * GB, "/sys/devices/virtual/block/dm-3")
        .slaves(&["sdc"])
        .dm("data", "LVM-abc", blankslate_core::DmKind::Lvm);
    let s = build(vec![sdc, dm], vec![]);
    assert_eq!(
        verdict(&s, "sdc"),
        protected(Reason::NotRemovable {
            transport: Transport::Sata
        })
    );
    // Near miss: a removable stick with the same holder keeps the G1 order and reads in use.
    let mut s = plain_stick();
    s.block_devices.push(
        disk("dm-3", "252:3", GB, "/sys/devices/virtual/block/dm-3")
            .slaves(&["sdb1"])
            .dm("data", "LVM-abc", blankslate_core::DmKind::Lvm)
            .0,
    );
    block(&mut s, "sdb1").holders = vec!["dm-3".into()];
    assert!(matches!(
        sdb(&s),
        Verdict::Protected {
            reason: Reason::InUse { .. }
        }
    ));
}

#[test]
fn warnings_name_the_efi_partition_the_iso_hybrid_and_the_linux_root() {
    let typed = |n, fs, kind: &str| stick_part(n, fs, &format!("U{n}")).udev(&[("ID_PART_ENTRY_TYPE", kind)]);
    let cases: Vec<(&str, Vec<B>, Vec<Warning>)> = vec![
        (
            "efi gpt",
            vec![typed(1, "vfat", EFI)],
            vec![Warning::EfiSystemPartition],
        ),
        (
            "efi mbr",
            vec![typed(1, "vfat", "0xef")],
            vec![Warning::EfiSystemPartition],
        ),
        (
            "linux root",
            vec![typed(1, "ext4", ROOT_X86_64)],
            vec![Warning::LinuxRoot {
                fs: Some("ext4".into()),
            }],
        ),
        (
            "a data partition is not a root",
            vec![typed(1, "ext4", LINUX_DATA)],
            vec![],
        ),
        (
            "all three, sorted",
            vec![typed(1, "vfat", EFI), typed(2, "btrfs", ROOT_X86_64)],
            vec![
                Warning::EfiSystemPartition,
                Warning::LinuxRoot {
                    fs: Some("btrfs".into()),
                },
            ],
        ),
    ];
    for (what, parts, expected) in cases {
        let s = build(parts, vec![]);
        assert_eq!(sdb(&s), wipeable(expected), "{what}");
    }
    // An ISO hybrid: the disk itself carries iso9660 and a partition table.
    let mut s = build(vec![typed(1, "vfat", EFI)], vec![]);
    let b = block(&mut s, "sdb");
    b.udev.insert("ID_FS_TYPE".into(), "iso9660".into());
    b.udev.insert("ID_PART_TABLE_TYPE".into(), "gpt".into());
    assert_eq!(sdb(&s), wipeable(vec![Warning::EfiSystemPartition, Warning::IsoHybrid]));
    // Near miss: iso9660 with no partition table is a plain disc image on a stick.
    block(&mut s, "sdb").udev.remove("ID_PART_TABLE_TYPE");
    assert_eq!(sdb(&s), wipeable(vec![Warning::EfiSystemPartition]));
}

#[test]
fn warnings_ride_along_with_blocks() {
    let efi = stick_part(1, "vfat", "U1").udev(&[("ID_PART_ENTRY_TYPE", EFI)]);
    let s = build(vec![efi], stick_mounts());
    assert_eq!(
        sdb(&s),
        blocked(vec![mounted(&["/media/ana/PHOTOS"])], vec![Warning::EfiSystemPartition])
    );
}

#[test]
fn protected_always_wins_over_blocked() {
    // Mounted and swapped.
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    s.swap_devices = vec!["8:17".into()];
    assert_eq!(sdb(&s), protected(Reason::Swap));
    // Mounted, open and running from it.
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    s.open_by = vec![open_by("8:17", 9, "blankslate")];
    s.running_from = vec!["8:2".into(), "8:17".into()];
    assert_eq!(sdb(&s), protected(Reason::RunningFrom));
    // Mounted, large and too large.
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    resize(&mut s, "sdb", 6000 * GB);
    assert!(matches!(
        sdb(&s),
        Verdict::Protected {
            reason: Reason::TooLarge { .. }
        }
    ));
    // Mounted and read-only.
    let mut s = build(vec![stick_part(1, "vfat", "ABCD-0002")], stick_mounts());
    block(&mut s, "sdb").read_only = true;
    assert_eq!(sdb(&s), protected(Reason::ReadOnly));
}

#[test]
fn an_untraceable_essential_chain_says_so_instead_of_blaming_the_stick() {
    let mut s = plain_stick();
    s.mounts.push(mount("9:9", "/", "/home", "ext4", "/dev/ghost"));
    assert_eq!(
        sdb(&s),
        protected(Reason::SystemUntraceable {
            mounts: vec!["/home".into()]
        })
    );
}

#[test]
fn a_tiny_device_tag_reads_in_mb() {
    let mut s = plain_stick();
    s.block_devices.push(
        common::usb_stick(
            "sdd",
            "8:48",
            "/sys/devices/x/block/sdd",
            "Tiny",
            "Disk",
            "ZZ99",
            4096,
            480,
        )
        .0,
    );
    let devices = discover(&s);
    let tiny = devices.iter().find(|d| d.platform.kernel_name == "sdd").unwrap();
    assert!(tiny.display_tag.contains("0.0 MB"), "{}", tiny.display_tag);
}
