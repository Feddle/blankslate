//! Fixture snapshots. `vm-virtio-root` is a real capture (`blankslate capture-snapshot`); the others are generated here
//! from small descriptions that copy the shape of real kernel/udev output (names, DEVLINKS, sysfs paths), because a
//! machine of each kind is not at hand. `fixtures_up_to_date` keeps the committed JSON equal to what this builds;
//! regenerate with `BLANKSLATE_UPDATE_FIXTURES=1 cargo test -p blankslate-core --test fixtures`.
#![allow(dead_code, clippy::too_many_lines, clippy::too_many_arguments)]

pub mod script;

use std::path::PathBuf;

use blankslate_core::{BtrfsFs, DmInfo, DmKind, MdInfo, MountEntry, SnapBlock, SystemSnapshot};

pub fn fixtures_dir() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
        .join("../../fixtures/snapshots")
}

pub fn load(name: &str) -> SystemSnapshot {
    let path = fixtures_dir().join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn sectors(bytes: u64) -> u64 {
    bytes / 512
}

pub struct B(pub SnapBlock);

pub fn disk(name: &str, major_minor: &str, bytes: u64, sysfs: &str) -> B {
    B(SnapBlock {
        name: name.into(),
        parent: None,
        sysfs_path: sysfs.into(),
        major_minor: major_minor.into(),
        size_sectors: sectors(bytes),
        removable: false,
        read_only: false,
        logical_sector: 512,
        physical_sector: 512,
        discard_max_bytes: 0,
        diskseq: 0,
        device_type: None,
        usb_speed_mbps: None,
        loop_backing_file: None,
        holders: vec![],
        slaves: vec![],
        dm: None,
        md: None,
        udev_initialized: true,
        udev: std::collections::BTreeMap::default(),
    })
}

pub fn part(parent: &str, name: &str, major_minor: &str, bytes: u64, sysfs: &str) -> B {
    let mut b = disk(name, major_minor, bytes, &format!("{sysfs}/{name}"));
    b.0.parent = Some(parent.into());
    b
}

impl B {
    /// The device advertises discard (`queue/discard_max_bytes`).
    pub fn discard(mut self, max_bytes: u64) -> Self {
        self.0.discard_max_bytes = max_bytes;
        self
    }

    pub fn udev(mut self, pairs: &[(&str, &str)]) -> Self {
        for (k, v) in pairs {
            self.0.udev.insert((*k).into(), (*v).into());
        }
        self
    }
    pub fn removable(mut self) -> Self {
        self.0.removable = true;
        self
    }
    pub fn read_only(mut self) -> Self {
        self.0.read_only = true;
        self
    }
    pub fn usb(mut self, mbps: u32) -> Self {
        self.0.usb_speed_mbps = Some(mbps);
        self
    }
    pub fn dev_type(mut self, t: &str) -> Self {
        self.0.device_type = Some(t.into());
        self
    }
    pub fn holders(mut self, h: &[&str]) -> Self {
        self.0.holders = h.iter().map(|s| (*s).into()).collect();
        self
    }
    pub fn slaves(mut self, s: &[&str]) -> Self {
        self.0.slaves = s.iter().map(|s| (*s).into()).collect();
        self
    }
    pub fn dm(mut self, name: &str, uuid: &str, kind: DmKind) -> Self {
        self.0.dm = Some(DmInfo {
            name: name.into(),
            uuid: uuid.into(),
            kind,
        });
        self
    }
    pub fn md(mut self, level: &str, members: &[&str]) -> Self {
        self.0.md = Some(MdInfo {
            level: level.into(),
            members: members.iter().map(|s| (*s).into()).collect(),
        });
        self
    }
    pub fn backing(mut self, f: &str) -> Self {
        self.0.loop_backing_file = Some(f.into());
        self
    }
    pub fn not_ready(mut self) -> Self {
        self.0.udev_initialized = false;
        self.0.udev.clear();
        self
    }
    pub fn fs(self, fs_type: &str, label: Option<&str>, uuid: &str) -> Self {
        let b = self.udev(&[("ID_FS_TYPE", fs_type), ("ID_FS_UUID", uuid)]);
        match label {
            Some(l) => b.udev(&[("ID_FS_LABEL", l)]),
            None => b,
        }
    }
}

pub fn mount(major_minor: &str, root: &str, mount_point: &str, fs_type: &str, source: &str) -> MountEntry {
    MountEntry {
        major_minor: major_minor.into(),
        root: root.into(),
        mount_point: mount_point.into(),
        fs_type: fs_type.into(),
        source: source.into(),
        super_options: String::new(),
    }
}

pub fn snapshot(note: &str, blocks: Vec<B>, mounts: Vec<MountEntry>) -> SystemSnapshot {
    SystemSnapshot {
        version: 1,
        note: Some(note.into()),
        block_devices: blocks.into_iter().map(|b| b.0).collect(),
        mounts,
        swaps: vec![],
        swap_devices: vec![],
        running_from: vec![],
        open_by: vec![],
        btrfs: vec![],
    }
}

const GB: u64 = 1_000_000_000;
const SATA_SYSFS: &str = "/sys/devices/pci0000:00/0000:00:17.0/ata1/host0/target0:0:0/0:0:0:0/block/sda";
const NVME_SYSFS: &str = "/sys/devices/pci0000:00/0000:00:1d.0/0000:3d:00.0/nvme/nvme0/nvme0n1";

/// A laptop-style SATA system disk: ESP at `/boot/efi`, ext4 root at `/`.
pub fn sata_system_disk() -> (Vec<B>, Vec<MountEntry>) {
    let id = [
        ("ID_BUS", "ata"),
        ("ID_VENDOR", "ATA"),
        ("ID_MODEL", "Samsung_SSD_870"),
        ("ID_SERIAL_SHORT", "S5Y1NX0T123456A"),
    ];
    (
        vec![
            disk("sda", "8:0", 500 * GB, SATA_SYSFS).udev(&id).udev(&[
                ("ID_PATH", "pci-0000:00:17.0-ata-1.0"),
                (
                    "DEVLINKS",
                    "/dev/disk/by-id/ata-Samsung_SSD_870_S5Y1NX0T123456A /dev/disk/by-path/pci-0000:00:17.0-ata-1.0",
                ),
            ]),
            part("sda", "sda1", "8:1", GB, SATA_SYSFS).fs("vfat", None, "ABCD-0001"),
            part("sda", "sda2", "8:2", 499 * GB, SATA_SYSFS).fs("ext4", None, "11111111-2222-3333-4444-555555555555"),
        ],
        vec![
            mount("8:2", "/", "/", "ext4", "/dev/sda2"),
            mount("8:1", "/", "/boot/efi", "vfat", "/dev/sda1"),
        ],
    )
}

pub fn usb_stick(
    name: &str,
    mm: &str,
    sysfs: &str,
    vendor: &str,
    model: &str,
    serial: &str,
    bytes: u64,
    mbps: u32,
) -> B {
    disk(name, mm, bytes, sysfs).removable().usb(mbps).udev(&[
        ("ID_BUS", "usb"),
        ("ID_VENDOR", vendor),
        ("ID_MODEL", model),
        ("ID_SERIAL_SHORT", serial),
        ("ID_PATH", "pci-0000:00:14.0-usb-0:2:1.0-scsi-0:0:0:0"),
        ("DEVLINKS", &format!("/dev/disk/by-id/usb-{vendor}_{model}_{serial}-0:0 /dev/disk/by-path/pci-0000:00:14.0-usb-0:2:1.0-scsi-0:0:0:0")),
    ])
}

/// A snapshot with the version 2 data (`running_from`, swap and the dm/md details).
pub fn v2(mut s: SystemSnapshot, swaps: &[&str], swap_devices: &[&str], running_from: &[&str]) -> SystemSnapshot {
    s.version = 2;
    s.swaps = swaps.iter().map(|x| (*x).to_string()).collect();
    s.swap_devices = swap_devices.iter().map(|x| (*x).to_string()).collect();
    s.running_from = running_from.iter().map(|x| (*x).to_string()).collect();
    s
}

const STICK_SYSFS: &str = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb";

/// The SATA system disk and a Cruzer Blade stick `sdb` with the given partitions and extra devices.
pub fn sata_and_stick(extra: Vec<B>, mounts: Vec<MountEntry>) -> (Vec<B>, Vec<MountEntry>) {
    let (mut blocks, mut base) = sata_system_disk();
    blocks.push(usb_stick(
        "sdb",
        "8:16",
        STICK_SYSFS,
        "SanDisk",
        "Cruzer_Blade",
        "20043512291234",
        16_008_609_792,
        480,
    ));
    blocks.extend(extra);
    base.extend(mounts);
    (blocks, base)
}

pub fn stick_part(n: u32, fs_type: &str, uuid: &str) -> B {
    part(
        "sdb",
        &format!("sdb{n}"),
        &format!("8:{}", 16 + n),
        8_000_000_000,
        STICK_SYSFS,
    )
    .fs(fs_type, None, uuid)
}

fn serialless_stick(name: &str, mm: &str, sysfs: &str, bytes: u64) -> B {
    disk(name, mm, bytes, sysfs).removable().usb(480).udev(&[
        ("ID_BUS", "usb"),
        ("ID_VENDOR", "Generic"),
        ("ID_MODEL", "Flash_Disk"),
        ("ID_PATH", "pci-0000:00:14.0-usb-0:2:1.0-scsi-0:0:0:0"),
    ])
}

/// The version 2 fixtures of the M1 gate (bs-56o), each with a near miss in `tests/fixtures.rs`.
fn gate_fixtures() -> Vec<(&'static str, SystemSnapshot)> {
    let mut out = Vec::new();
    let md_uuid = "aaaaaaaa-1111-2222-3333-444444444444";
    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "linux_raid_member", md_uuid).holders(&["md0"]),
            disk("md0", "9:0", 8_000_000_000, "/sys/devices/virtual/block/md0")
                .slaves(&["sdb1"])
                .md("raid1", &["sdb1"]),
        ],
        vec![],
    );
    out.push((
        "md-member-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb1 is the only member of an active md array md0 (not mounted).", blocks, mounts),
            &[],
            &[],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "vfat", "5555-AAAA"),
            stick_part(2, "swap", "bbbbbbbb-1111-2222-3333-444444444444"),
        ],
        vec![],
    );
    out.push((
        "swap-on-stick",
        v2(
            snapshot(
                "SATA system disk plus a stick whose partition sdb2 is an active swap area.",
                blocks,
                mounts,
            ),
            &["/dev/sdb2"],
            &["8:18"],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "LVM2_member", "cccccccc-1111-2222-3333-444444444444").holders(&["dm-0"]),
            disk("dm-0", "252:0", 7_000_000_000, "/sys/devices/virtual/block/dm-0")
                .slaves(&["sdb1"])
                .dm(
                    "vgdata-data",
                    "LVM-0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghij",
                    DmKind::Lvm,
                )
                .udev(&[("DEVLINKS", "/dev/mapper/vgdata-data /dev/vgdata/data")]),
        ],
        vec![],
    );
    out.push((
        "lvm-pv-on-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb1 is a physical volume of an active volume group (dm-0, not mounted).", blocks, mounts),
            &[],
            &[],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "crypto_LUKS", "dddddddd-1111-2222-3333-444444444444").holders(&["dm-0"]),
            disk("dm-0", "252:0", 7_000_000_000, "/sys/devices/virtual/block/dm-0")
                .slaves(&["sdb1"])
                .dm(
                    "luks-secret",
                    "CRYPT-LUKS2-dddddddd111122223333444444444444-luks-secret",
                    DmKind::Crypt,
                )
                .udev(&[("DEVLINKS", "/dev/mapper/luks-secret")])
                .fs("ext4", None, "eeeeeeee-1111-2222-3333-444444444444"),
        ],
        vec![mount(
            "252:0",
            "/",
            "/media/ana/SECRET",
            "ext4",
            "/dev/mapper/luks-secret",
        )],
    );
    out.push((
        "luks-open-on-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb1 is an open LUKS container (dm-0), mounted at /media/ana/SECRET: not an essential mount.", blocks, mounts),
            &[],
            &[],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![stick_part(1, "vfat", "5555-AAAA")],
        vec![mount("8:17", "/", "/media/ana/APP", "vfat", "/dev/sdb1")],
    );
    out.push((
        "running-from-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb1 (mounted at /media/ana/APP) holds the running AppImage.", blocks, mounts),
            &[],
            &[],
            &["8:17"],
        ),
    ));

    let (mut blocks, mounts) = sata_system_disk();
    let a = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb";
    let b = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host7/target7:0:0/7:0:0:0/block/sdc";
    blocks.push(serialless_stick("sdb", "8:16", a, 8_000_000_000));
    blocks.push(serialless_stick("sdc", "8:32", b, 16_000_000_000));
    out.push((
        "serialless-sticks-one-path",
        v2(
            snapshot("SATA system disk plus two Generic Flash Disk sticks with no serial number that report the same bus path (a hub that does not pass it on).", blocks, mounts),
            &[],
            &[],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "vfat", "5555-AAAA"),
            stick_part(2, "LVM2_member", "ffffffff-1111-2222-3333-444444444444").holders(&["dm-0"]),
            disk("dm-0", "252:0", 4_000_000_000, "/sys/devices/virtual/block/dm-0")
                .slaves(&["sdb2"])
                .dm(
                    "vgswap-swap",
                    "LVM-abcdefghijklmnopqrstuvwxyz01234567890123456789abcdefghij",
                    DmKind::Lvm,
                )
                .udev(&[("DEVLINKS", "/dev/mapper/vgswap-swap /dev/vgswap/swap")]),
        ],
        vec![],
    );
    out.push((
        "swap-lv-over-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb2 is the physical volume under an active swap logical volume (dm-0).", blocks, mounts),
            &["/dev/mapper/vgswap-swap"],
            &["252:0"],
            &["8:2"],
        ),
    ));

    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(2, "crypto_LUKS", "99999999-1111-2222-3333-444444444444").holders(&["dm-0"]),
            disk("dm-0", "252:0", 7_000_000_000, "/sys/devices/virtual/block/dm-0")
                .slaves(&["sdb2"])
                .dm(
                    "luks-tools",
                    "CRYPT-LUKS2-99999999111122223333444444444444-luks-tools",
                    DmKind::Crypt,
                )
                .udev(&[("DEVLINKS", "/dev/mapper/luks-tools")])
                .fs("ext4", None, "88888888-1111-2222-3333-444444444444"),
        ],
        vec![mount("252:0", "/", "/opt/tools", "ext4", "/dev/mapper/luks-tools")],
    );
    out.push((
        "running-from-luks-over-stick",
        v2(
            snapshot("SATA system disk plus a stick whose partition sdb2 is LUKS (dm-0), mounted at /opt/tools, which holds the running executable.", blocks, mounts),
            &[],
            &[],
            &["252:0"],
        ),
    ));
    out
}

pub fn generated() -> Vec<(&'static str, SystemSnapshot)> {
    let usb_sysfs = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb";
    let mut out = Vec::new();

    // NVMe + LUKS + LVM laptop: /boot/efi and /boot on plain partitions, / in an LVM volume inside LUKS.
    out.push((
        "nvme-luks-laptop",
        snapshot(
            "Laptop: NVMe disk, ESP and /boot on partitions, root on LVM inside LUKS (dm-0 crypt, dm-1 LVM). The holder walk makes dm-0, dm-1 and the NVMe disk all system disks.",
            vec![
                disk("nvme0n1", "259:0", 512 * GB, NVME_SYSFS)
                    .udev(&[("ID_MODEL", "WDC_PC_SN730"), ("ID_SERIAL_SHORT", "21401A800123"), ("ID_PATH", "pci-0000:3d:00.0-nvme-1")]),
                part("nvme0n1", "nvme0n1p1", "259:1", GB, NVME_SYSFS).fs("vfat", None, "AAAA-0001"),
                part("nvme0n1", "nvme0n1p2", "259:2", 2 * GB, NVME_SYSFS).fs("ext4", None, "22222222-2222-2222-2222-222222222222"),
                part("nvme0n1", "nvme0n1p3", "259:3", 509 * GB, NVME_SYSFS).fs("crypto_LUKS", None, "33333333-3333-3333-3333-333333333333").holders(&["dm-0"]),
                disk("dm-0", "252:0", 509 * GB, "/sys/devices/virtual/block/dm-0").slaves(&["nvme0n1p3"]).holders(&["dm-1"]),
                disk("dm-1", "252:1", 500 * GB, "/sys/devices/virtual/block/dm-1").slaves(&["dm-0"]).fs("ext4", None, "44444444-4444-4444-4444-444444444444"),
            ],
            vec![
                mount("252:1", "/", "/", "ext4", "/dev/mapper/vgubuntu-root"),
                mount("259:2", "/", "/boot", "ext4", "/dev/nvme0n1p2"),
                mount("259:1", "/", "/boot/efi", "vfat", "/dev/nvme0n1p1"),
            ],
        ),
    ));

    // A mounted USB stick next to a SATA system disk.
    let (mut blocks, mut mounts) = sata_system_disk();
    blocks.push(
        usb_stick(
            "sdb",
            "8:16",
            usb_sysfs,
            "SanDisk",
            "Ultra",
            "4C530001230508114F2A",
            32_015_679_488,
            480,
        )
        .discard(2_199_023_255_040),
    );
    blocks.push(part("sdb", "sdb1", "8:17", 32_000_000_000, usb_sysfs).fs("vfat", Some("PHOTOS"), "5555-AAAA"));
    mounts.push(mount("8:17", "/", "/media/ana/PHOTOS", "vfat", "/dev/sdb1"));
    out.push(("usb-stick-mounted", snapshot("SATA system disk plus a SanDisk Ultra 32 GB stick (USB 2) whose one vfat partition PHOTOS is mounted by the desktop.", blocks, mounts)));

    // An SD card in the laptop's built-in reader (mmcblk, device/type SD).
    let (mut blocks, mounts) = sata_system_disk();
    let sd = "/sys/devices/pci0000:00/0000:00:1c.0/0000:02:00.0/mmc_host/mmc0/mmc0:aaaa/block/mmcblk0";
    blocks.push(
        disk("mmcblk0", "179:0", 63_864_569_856, sd)
            .dev_type("SD")
            .udev(&[("ID_NAME", "SD64G"), ("ID_PATH", "pci-0000:02:00.0")]),
    );
    blocks.push(part("mmcblk0", "mmcblk0p1", "179:1", 63_000_000_000, sd).fs("exfat", Some("CAMERA"), "6666-BBBB"));
    out.push((
        "sd-card-reader",
        snapshot(
            "SATA system disk plus an SD card (64 GB) in the built-in reader; not mounted.",
            blocks,
            mounts,
        ),
    ));

    // A USB card reader with no card: removable, size 0.
    let (mut blocks, mounts) = sata_system_disk();
    blocks.push(usb_stick(
        "sdb",
        "8:16",
        usb_sysfs,
        "Generic",
        "STORAGE_DEVICE",
        "000000000272",
        0,
        480,
    ));
    out.push((
        "empty-reader-slot",
        snapshot(
            "SATA system disk plus a USB card reader (Generic STORAGE_DEVICE) with no card: size 0.",
            blocks,
            mounts,
        ),
    ));

    // A casper live session: overlay root, the medium at /cdrom, squashfs on loop0, an internal NVMe, and a second stick.
    let live = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-3/1-3:1.0/host4/target4:0:0/4:0:0:0/block/sda";
    out.push((
        "casper-live-usb",
        snapshot(
            "Live session booted from a USB stick: / is an overlay (anonymous device), the stick is mounted at /cdrom, the squashfs is loop0 backed by a file on the stick. An internal NVMe disk is untouched and a second stick is plugged in.",
            vec![
                usb_stick("sda", "8:0", live, "Kingston", "DataTraveler_3.0", "0019E06B123456", 64_023_257_088, 5000),
                part("sda", "sda1", "8:1", 6_000_000_000, live).fs("iso9660", Some("Ubuntu 26.04 amd64"), "2026-04-20-10-00-00-00"),
                part("sda", "sda2", "8:2", 5_000_000, live).fs("vfat", Some("ESP"), "ABAB-0002"),
                disk("loop0", "7:0", 4_000_000_000, "/sys/devices/virtual/block/loop0").backing("/cdrom/casper/filesystem.squashfs"),
                disk("nvme0n1", "259:0", 512 * GB, NVME_SYSFS),
                part("nvme0n1", "nvme0n1p1", "259:1", 512 * GB - 1_000_000, NVME_SYSFS).fs("ext4", None, "77777777-7777-7777-7777-777777777777"),
                usb_stick("sdb", "8:16", usb_sysfs, "SanDisk", "Cruzer_Blade", "20043512291234", 16_008_609_792, 480),
                part("sdb", "sdb1", "8:17", 16_000_000_000, usb_sysfs).fs("vfat", Some("DATA"), "8888-CCCC"),
            ],
            vec![
                mount("0:25", "/", "/", "overlay", "overlay"),
                mount("8:1", "/", "/cdrom", "iso9660", "/dev/sda1"),
                mount("7:0", "/", "/rofs", "squashfs", "/dev/loop0"),
            ],
        ),
    ));

    // eMMC with boot partitions, root on NVMe, and an SD card.
    let emmc = "/sys/devices/platform/soc/mmc_host/mmc0/mmc0:0001/block/mmcblk0";
    let sd = "/sys/devices/platform/soc/mmc_host/mmc1/mmc1:aaaa/block/mmcblk1";
    out.push((
        "emmc-boot-partitions",
        snapshot(
            "Board with soldered eMMC (mmcblk0, with boot0, boot1 and rpmb pseudo-devices), root on NVMe, and an SD card (mmcblk1) in the slot.",
            vec![
                disk("mmcblk0", "179:0", 32 * GB, emmc).dev_type("MMC"),
                part("mmcblk0", "mmcblk0p1", "179:1", 32 * GB - 1_000_000, emmc).fs("ext4", None, "99999999-9999-9999-9999-999999999999"),
                disk("mmcblk0boot0", "179:8", 4_194_304, "/sys/devices/platform/soc/mmc_host/mmc0/mmc0:0001/block/mmcblk0boot0").read_only().dev_type("MMC"),
                disk("mmcblk0boot1", "179:16", 4_194_304, "/sys/devices/platform/soc/mmc_host/mmc0/mmc0:0001/block/mmcblk0boot1").read_only().dev_type("MMC"),
                disk("mmcblk0rpmb", "179:24", 4_194_304, "/sys/devices/platform/soc/mmc_host/mmc0/mmc0:0001/block/mmcblk0rpmb").dev_type("MMC"),
                disk("mmcblk1", "179:32", 15_931_539_456, sd).dev_type("SD"),
                part("mmcblk1", "mmcblk1p1", "179:33", 15_000_000_000, sd).fs("vfat", Some("SD16"), "9999-DDDD"),
                disk("nvme0n1", "259:0", 256 * GB, NVME_SYSFS),
                part("nvme0n1", "nvme0n1p1", "259:1", 256 * GB - 1_000_000, NVME_SYSFS).fs("ext4", None, "12121212-1212-1212-1212-121212121212"),
            ],
            vec![mount("259:1", "/", "/", "ext4", "/dev/nvme0n1p1")],
        ),
    ));

    // A 6 TB USB hard disk: a near miss for the "large drive" rules of PRD 5.2, which are not C1's.
    let (mut blocks, mounts) = sata_system_disk();
    blocks.push(usb_stick(
        "sdb",
        "8:16",
        usb_sysfs,
        "WD",
        "Elements_25A2",
        "575834314131323334",
        6_001_175_035_904,
        5000,
    ));
    blocks.push(part("sdb", "sdb1", "8:17", 6_001_000_000_000, usb_sysfs).fs(
        "ntfs",
        Some("Backup"),
        "0123456789ABCDEF",
    ));
    out.push(("usb-hdd-6tb", snapshot("SATA system disk plus a 6 TB USB 3 hard disk (WD Elements). Protected (TooLarge): over the 4 TB limit of PRD §5.2.", blocks, mounts)));

    // A USB stick holding a LUKS container that holds the root filesystem: the holder walk (M1, G1) makes the stick a
    // system disk although no essential mount names it.
    out.push((
        "luks-root-on-usb",
        snapshot(
            "Root (dm-0) is LUKS on partition sdb2 of a USB stick; /boot and the ESP are on an internal SATA disk. The stick has no direct essential mount, but the holder walk finds it under /.",
            {
                let (mut blocks, _) = sata_system_disk();
                blocks.push(usb_stick("sdb", "8:16", usb_sysfs, "SanDisk", "Extreme_Pro", "AA010123456789", 128_035_676_160, 5000));
                blocks.push(part("sdb", "sdb2", "8:18", 128_000_000_000, usb_sysfs).fs("crypto_LUKS", None, "abababab-abab-abab-abab-abababababab").holders(&["dm-0"]));
                blocks.push(disk("dm-0", "252:0", 127 * GB, "/sys/devices/virtual/block/dm-0").slaves(&["sdb2"]).fs("ext4", None, "cdcdcdcd-cdcd-cdcd-cdcd-cdcdcdcdcdcd"));
                blocks
            },
            vec![
                mount("252:0", "/", "/", "ext4", "/dev/mapper/cryptroot"),
                mount("8:2", "/", "/boot", "ext4", "/dev/sda2"),
                mount("8:1", "/", "/boot/efi", "vfat", "/dev/sda1"),
            ],
        ),
    ));

    out.extend(gate_fixtures());
    out.extend(btrfs_fixtures());
    out
}

/// A version 3 snapshot with one btrfs filesystem: the mount's anonymous number, its fsid and every member.
pub fn with_btrfs(mut s: SystemSnapshot, major_minor: &str, fsid: &str, members: &[&str]) -> SystemSnapshot {
    s.version = 3;
    s.btrfs.push(BtrfsFs {
        major_minor: major_minor.into(),
        fsid: fsid.into(),
        members: members.iter().map(|m| (*m).to_string()).collect(),
    });
    s
}

/// The SATA disk's `/` replaced by a multi-device filesystem (`fs_type`, `source`) with the anonymous number `0:45`.
fn root_on(mut mounts: Vec<MountEntry>, fs_type: &str, source: &str) -> Vec<MountEntry> {
    mounts.retain(|m| m.mount_point != "/");
    mounts.push(mount("0:45", "/", "/", fs_type, source));
    mounts
}

/// The version 3 fixtures of the multi-device gate (bs-7h8), each with a near miss in `tests/fixtures.rs`.
fn btrfs_fixtures() -> Vec<(&'static str, SystemSnapshot)> {
    let mut out = Vec::new();
    let fsid = "dddddddd-1111-2222-3333-444444444444";
    let sda2 = ("sda2", "ext4", "11111111-2222-3333-4444-555555555555");

    // btrfs RAID1 `/` over the internal disk's sda2 and the stick's sdb1; mountinfo names only sda2.
    let (blocks, mounts) = sata_and_stick(vec![stick_part(1, "btrfs", fsid)], vec![]);
    let s = snapshot(
        "btrfs RAID1 root over the internal disk's sda2 and a USB stick's sdb1. mountinfo names only /dev/sda2 and the sdb1 member appears in no mount, holders or slaves: sysfs /sys/fs/btrfs/<fsid>/devices is the only place that lists it.",
        blocks,
        root_on(mounts, "btrfs", "/dev/sda2"),
    );
    out.push((
        "btrfs-raid1-root-with-stick",
        with_btrfs(s, "0:45", fsid, &[sda2.0, "sdb1"]),
    ));

    // The same disk with a single-device btrfs root: the stick is not a member.
    let (blocks, mounts) = sata_and_stick(vec![stick_part(1, "vfat", "5555-AAAA")], vec![]);
    let s = snapshot(
        "Single-device btrfs root on the internal disk's sda2, and an unrelated stick.",
        blocks,
        root_on(mounts, "btrfs", "/dev/sda2"),
    );
    out.push(("btrfs-single-root", with_btrfs(s, "0:45", fsid, &[sda2.0])));

    // A btrfs data filesystem over two sticks, mounted at /mnt: not essential.
    let (blocks, mounts) = sata_and_stick(
        vec![
            stick_part(1, "btrfs", "eeeeeeee-1111-2222-3333-444444444444"),
            serialless_stick(
                "sdc",
                "8:32",
                "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-3/1-3:1.0/host7/target7:0:0/7:0:0:0/block/sdc",
                8_000_000_000,
            ),
            part(
                "sdc",
                "sdc1",
                "8:33",
                8_000_000_000,
                "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-3/1-3:1.0/host7/target7:0:0/7:0:0:0/block/sdc",
            )
            .fs("btrfs", None, "eeeeeeee-1111-2222-3333-444444444444"),
        ],
        vec![mount("0:50", "/", "/mnt", "btrfs", "/dev/sdb1")],
    );
    let s = snapshot(
        "A btrfs data filesystem over two sticks (sdb1 and sdc1) mounted at /mnt: not an essential mount, so neither stick is a system disk.",
        blocks,
        mounts,
    );
    out.push((
        "btrfs-data-on-two-sticks",
        with_btrfs(s, "0:50", "eeeeeeee-1111-2222-3333-444444444444", &["sdb1", "sdc1"]),
    ));

    // bcachefs lists every member in the mount source, joined with ':'.
    let (blocks, mounts) = sata_and_stick(vec![stick_part(1, "bcachefs", fsid)], vec![]);
    let mut s = snapshot(
        "bcachefs root over the internal disk's sda2 and a USB stick's sdb1: the mount source names both, joined with ':'.",
        blocks,
        root_on(mounts, "bcachefs", "/dev/sda2:/dev/sdb1"),
    );
    s.version = 3;
    out.push(("bcachefs-root-with-stick", s));
    out
}
