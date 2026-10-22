//! Property test for the system-disk rule: whichever form `/` (and the other essential mounts) take, the disks that
//! hold them are never `Wipeable` or `Blocked`, and a stick with no essential mount is never `Protected`.
//!
//! The generator describes a machine and emits both the snapshot and the ground truth (which disks hold essential
//! mounts) from that description, without calling anything from `classify`. Between an essential mount and its disk
//! it sometimes stacks dm-crypt, LVM and md layers (up to three, an md array sometimes with a member on a second
//! disk), and the disks under every layer are system disks too. std-only xorshift, fixed seed.

#![allow(clippy::too_many_lines, clippy::type_complexity)]

mod common;

use blankslate_core::{Block, BtrfsFs, DmKind, Reason, SnapBlock, SystemSnapshot, Verdict, classify, discover};
use common::{B, disk, mount, part};

const SEED: u64 = 0xB1A2_C3D4;
const ITERATIONS: usize = 2000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Usb,
    Sata,
    Nvme,
    Sd,
}

struct Generated {
    snapshot: SystemSnapshot,
    /// Ground truth: names of the disks that hold an essential mount.
    system: Vec<String>,
    /// Disks that are removable-class, writable, have media and hold nothing essential.
    candidates: Vec<String>,
}

fn generate(rng: &mut Rng) -> Generated {
    let n_disks = 2 + rng.below(4);
    let mut blocks: Vec<B> = Vec::new();
    let mut mounts = Vec::new();
    // (disk index, kind, partition names, whole-disk name)
    let mut disks: Vec<(String, Kind, Vec<(String, String)>, String)> = Vec::new();

    for i in 0..n_disks {
        let kind = [Kind::Usb, Kind::Sata, Kind::Nvme, Kind::Sd][rng.below(4)];
        let (name, major) = match kind {
            Kind::Usb | Kind::Sata => (format!("sd{}", (b'a' + u8::try_from(i).unwrap()) as char), 8),
            Kind::Nvme => (format!("nvme{i}n1"), 259),
            Kind::Sd => (format!("mmcblk{i}"), 179),
        };
        let sysfs = format!("/sys/devices/pci0000:00/dev{i}/block/{name}");
        let minor = 16 * i;
        let mut d = disk(&name, &format!("{major}:{minor}"), 16_000_000_000, &sysfs);
        d = match kind {
            Kind::Usb => d.removable().usb(480).udev(&[("ID_BUS", "usb")]),
            Kind::Sata => d.udev(&[("ID_BUS", "ata")]),
            Kind::Nvme => d,
            Kind::Sd => d.dev_type("SD"),
        };
        blocks.push(d);
        let n_parts = rng.below(4); // 0 = a filesystem straight on the whole disk
        let sep = if matches!(kind, Kind::Nvme | Kind::Sd) { "p" } else { "" };
        let mut parts = Vec::new();
        for j in 1..=n_parts {
            let pname = format!("{name}{sep}{j}");
            let mm = format!("{major}:{}", minor + j);
            blocks.push(part(&name, &pname, &mm, 1_000_000_000, &sysfs));
            parts.push((pname, mm));
        }
        disks.push((name.clone(), kind, parts, format!("{major}:{minor}")));
    }

    // Where each essential mount lives: (mount point, disk index).
    let mut system: Vec<String> = Vec::new();
    let root_disk = rng.below(n_disks);
    let mut essential: Vec<(&str, usize)> = vec![("/", root_disk)];
    for mp in ["/boot", "/boot/efi", "/usr", "/var", "/home"] {
        if rng.chance(30) {
            essential.push((mp, if rng.chance(50) { root_disk } else { rng.below(n_disks) }));
        }
    }

    let mut btrfs: Vec<BtrfsFs> = Vec::new();
    let mut anon = 20;
    let mut layer = 0;
    // Disks below the layers of an essential mount, beyond its own disk (a second md member).
    let mut extras: Vec<(&str, Vec<String>)> = Vec::new();
    // Disks under any layer, even one whose mount the live form below replaces: a layer holds its members either way.
    let mut layered: Vec<String> = Vec::new();
    for (mp, di) in &essential {
        let (name, _, parts, disk_mm) = &disks[*di];
        // Which block carries it: a partition, or the whole disk when it has none.
        let (dev_name, dev_mm) = if parts.is_empty() {
            (name.clone(), disk_mm.clone())
        } else {
            let (pn, pm) = &parts[rng.below(parts.len())];
            (pn.clone(), pm.clone())
        };
        let mut extra_disks: Vec<String> = Vec::new();
        let (dev_name, dev_mm) = if rng.chance(45) {
            layered.push(disks[*di].0.clone());
            let (mut cur_name, mut cur_mm) = (dev_name, dev_mm);
            for _ in 0..=rng.below(3) {
                layer += 1;
                let is_md = rng.chance(30);
                let (lname, lmm) = if is_md {
                    (format!("md{layer}"), format!("9:{layer}"))
                } else {
                    (format!("dm-{layer}"), format!("252:{layer}"))
                };
                let mut slaves = vec![cur_name.clone()];
                if is_md && rng.chance(60) {
                    let (oname, _, oparts, _) = &disks[rng.below(n_disks)];
                    let member = oparts.first().map_or_else(|| oname.clone(), |p| p.0.clone());
                    if member != cur_name {
                        extra_disks.push(oname.clone());
                        slaves.push(member);
                    }
                }
                let refs: Vec<&str> = slaves.iter().map(String::as_str).collect();
                let mut b = disk(
                    &lname,
                    &lmm,
                    1_000_000_000,
                    &format!("/sys/devices/virtual/block/{lname}"),
                )
                .slaves(&refs);
                b = if is_md {
                    b.md("raid1", &refs)
                } else {
                    let kind = [DmKind::Crypt, DmKind::Lvm, DmKind::Other][rng.below(3)];
                    b.dm(&format!("vol{layer}"), &format!("LVM-{layer}"), kind)
                };
                for member in &slaves {
                    blocks
                        .iter_mut()
                        .find(|x| x.0.name == *member)
                        .unwrap()
                        .0
                        .holders
                        .push(lname.clone());
                }
                blocks.push(b);
                (cur_name, cur_mm) = (lname, lmm);
            }
            (cur_name, cur_mm)
        } else {
            (dev_name, dev_mm)
        };
        let form = rng.below(4);
        let m = match form {
            // Plain: major:minor of the device.
            0 => mount(&dev_mm, "/", mp, "ext4", &format!("/dev/{dev_name}")),
            // Anonymous device number (btrfs, overlay-like): only the source names the device.
            1 => {
                anon += 1;
                mount(&format!("0:{anon}"), "/", mp, "btrfs", &format!("/dev/{dev_name}"))
            }
            // Anonymous device, source is a udev link listed in the device's DEVLINKS.
            2 => {
                anon += 1;
                let link = format!("/dev/disk/by-uuid/UUID-{dev_name}");
                let b = blocks.iter_mut().find(|b| b.0.name == dev_name).unwrap();
                b.0.udev
                    .insert("DEVLINKS".into(), format!("/dev/disk/by-id/x-{dev_name} {link}"));
                mount(&format!("0:{anon}"), "/", mp, "btrfs", &link)
            }
            // Bind mount or subvolume: the root inside the filesystem is not "/".
            _ => mount(&dev_mm, "/@subvol", mp, "btrfs", &format!("/dev/{dev_name}")),
        };
        if m.fs_type == "btrfs" {
            // mountinfo names one member; sysfs lists all of them. Sometimes another disk is a member too, and
            // then it holds the essential mount as much as the named one does.
            let mut members = vec![dev_name.clone()];
            if rng.chance(50) {
                let (oname, _, oparts, _) = &disks[rng.below(n_disks)];
                let member = oparts.first().map_or_else(|| oname.clone(), |p| p.0.clone());
                if oname != &disks[*di].0 && !members.contains(&member) {
                    extra_disks.push(oname.clone());
                    members.push(member);
                }
            }
            btrfs.push(BtrfsFs {
                major_minor: m.major_minor.clone(),
                fsid: format!("fsid-{}", btrfs.len()),
                members,
            });
        }
        mounts.push(m);
        layered.extend(extra_disks.iter().cloned());
        for d in std::iter::once(&disks[*di].0).chain(&extra_disks) {
            if !system.contains(d) {
                system.push(d.clone());
            }
        }
        extras.push((mp, extra_disks));
    }

    // Live-session form: replace the root mount by a loop-backed squashfs whose file lives on the medium mount.
    if rng.chance(25) {
        let medium_disk = rng.below(n_disks);
        let (mname, _, mparts, mdisk_mm) = &disks[medium_disk];
        let (mdev, mmm) = mparts.first().cloned().unwrap_or((mname.clone(), mdisk_mm.clone()));
        mounts.retain(|m| m.mount_point != "/");
        system.clear();
        for (mp, di) in essential.iter().filter(|(mp, _)| *mp != "/") {
            let below = extras.iter().filter(|(m, _)| m == mp).flat_map(|(_, d)| d);
            for d in std::iter::once(&disks[*di].0).chain(below) {
                if !system.contains(d) {
                    system.push(d.clone());
                }
            }
        }
        // Rebuild: the other essential mounts stay in `mounts` already.
        blocks.push(
            disk("loop0", "7:0", 2_000_000_000, "/sys/devices/virtual/block/loop0")
                .backing("/run/live/medium/live/filesystem.squashfs"),
        );
        mounts.push(mount("7:0", "/", "/", "squashfs", "/dev/loop0"));
        // Sometimes the medium is at a well-known live path, sometimes anywhere: then only the loop's backing
        // file (not the mount point) says it holds the root.
        let (medium_mp, backing) = [
            ("/run/live/medium", "/run/live/medium/live/filesystem.squashfs"),
            ("/mnt/medium", "/mnt/medium/live/filesystem.squashfs"),
            ("/media/user/ISO", "/media/user/ISO/live/filesystem.squashfs"),
        ][rng.below(3)];
        blocks.last_mut().unwrap().0.loop_backing_file = Some(backing.into());
        mounts.push(mount(&mmm, "/", medium_mp, "iso9660", &format!("/dev/{mdev}")));
        if !system.contains(mname) {
            system.push(mname.clone());
        }
    }

    // Non-essential mounts never make a disk a system disk.
    for (name, _, parts, _) in &disks {
        if let Some((pn, pm)) = parts.first()
            && rng.chance(40)
        {
            mounts.push(mount(
                pm,
                "/",
                &format!("/media/user/{pn}"),
                "vfat",
                &format!("/dev/{name}{}", &pn[name.len()..]),
            ));
        }
    }

    let block_devices: Vec<SnapBlock> = blocks.into_iter().map(|b| b.0).collect();
    let candidates = disks
        .iter()
        .filter(|(n, k, _, _)| matches!(k, Kind::Usb | Kind::Sd) && !system.contains(n) && !layered.contains(n))
        .map(|(n, ..)| n.clone())
        .collect();
    Generated {
        snapshot: SystemSnapshot {
            version: 1,
            note: None,
            block_devices,
            mounts,
            swaps: vec![],
            swap_devices: vec![],
            running_from: vec![],
            open_by: vec![],
            btrfs,
        },
        system,
        candidates,
    }
}

#[test]
fn no_disk_holding_an_essential_mount_is_ever_wipeable_or_blocked() {
    let mut rng = Rng(SEED);
    for case in 0..ITERATIONS {
        let g = generate(&mut rng);
        let devices = discover(&g.snapshot);
        let mut candidates_seen = 0;
        for d in &devices {
            let name = &d.platform.kernel_name;
            let v = classify(&g.snapshot, d);
            assert_eq!(
                v,
                classify(&g.snapshot, d),
                "case {case} (seed {SEED:#x}): not deterministic for {name}"
            );
            if g.system.contains(name) {
                assert!(
                    matches!(
                        v,
                        Verdict::Protected {
                            reason: Reason::SystemDisk { .. }
                        }
                    ),
                    "case {case} (seed {SEED:#x}): {name} holds an essential mount but is {v:?}\n{:#?}",
                    g.snapshot.mounts
                );
            } else if g.candidates.contains(name) {
                // Near miss: a stick that holds nothing essential is never protected. With a /media mount it is
                // Blocked (not wipeable until unmounted), without one it is Wipeable.
                let mounted = d.partitions.iter().any(|p| !p.mount_points.is_empty());
                match &v {
                    Verdict::Wipeable { .. } => assert!(!mounted, "case {case} (seed {SEED:#x}): {name} is mounted"),
                    Verdict::Blocked { blocks, .. } => assert!(
                        mounted && blocks.iter().any(|b| matches!(b, Block::Mounted { .. })),
                        "case {case} (seed {SEED:#x}): {name} blocked for {blocks:?}"
                    ),
                    Verdict::Protected { .. } => panic!("case {case} (seed {SEED:#x}): {name} should not be protected"),
                }
                candidates_seen += 1;
            }
        }
        assert_eq!(
            candidates_seen,
            g.candidates.len(),
            "case {case} (seed {SEED:#x}): a candidate went missing"
        );
    }
}

#[test]
fn the_generator_covers_the_awkward_forms() {
    let mut rng = Rng(SEED);
    let (mut anon, mut bind, mut link, mut whole, mut looped, mut stick_media) = (0, 0, 0, 0, 0, 0);
    let (mut stacked, mut md_two, mut deep, mut btrfs_two) = (0, 0, 0, 0);
    for _ in 0..ITERATIONS {
        let g = generate(&mut rng);
        let s = &g.snapshot;
        anon += usize::from(s.mounts.iter().any(|m| {
            m.major_minor.starts_with("0:") && m.source.starts_with("/dev/") && !m.source.contains("disk/by")
        }));
        link += usize::from(s.mounts.iter().any(|m| m.source.contains("/by-uuid/")));
        bind += usize::from(s.mounts.iter().any(|m| m.root != "/"));
        whole += usize::from(s.mounts.iter().any(|m| {
            s.block_devices
                .iter()
                .any(|b| b.parent.is_none() && b.major_minor == m.major_minor)
        }));
        stacked += usize::from(s.block_devices.iter().any(|b| b.dm.is_some() || b.md.is_some()));
        md_two += usize::from(s.block_devices.iter().any(|b| b.md.is_some() && b.slaves.len() == 2));
        deep += usize::from(
            s.block_devices
                .iter()
                .any(|b| b.dm.is_some() && b.slaves.iter().any(|n| s.block(n).is_some_and(|x| x.dm.is_some()))),
        );
        btrfs_two += usize::from(s.btrfs.iter().any(|f| f.members.len() == 2));
        looped += usize::from(s.block_devices.iter().any(|b| b.loop_backing_file.is_some()));
        stick_media +=
            usize::from(s.mounts.iter().any(|m| m.mount_point.starts_with("/media/user/")) && !g.candidates.is_empty());
    }
    for (what, n) in [
        ("anonymous dev", anon),
        ("by-uuid source", link),
        ("bind/subvolume", bind),
        ("whole-disk fs", whole),
        ("loop-backed root", looped),
        ("dm/md layers", stacked),
        ("md with two members", md_two),
        ("stacked dm layers", deep),
        ("btrfs with two members", btrfs_two),
        ("near miss", stick_media),
    ] {
        assert!(n > 50, "{what} appears in only {n} of {ITERATIONS} cases");
    }
}
