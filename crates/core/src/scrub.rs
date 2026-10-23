//! Makes a captured snapshot safe to commit as a fixture. Pure and allow-list based: unknown udev keys are dropped,
//! identifying values (serials, WWNs, filesystem UUIDs and labels, user mount points, swap and backing-file paths)
//! become placeholders, and the same value always gets the same placeholder, so `DEVLINKS`, mount sources and
//! properties stay in step with each other.

use std::collections::BTreeMap;

use crate::snapshot::{
    BtrfsFs, DmInfo, ESSENTIAL_MOUNTS, LIVE_MEDIUM_MOUNTS, MountEntry, SnapBlock, SystemSnapshot, UDEV_ALLOWLIST,
};

/// Properties whose values identify a device or its owner; every occurrence in any string is replaced.
const SECRET_KEYS: &[(&str, &str)] = &[
    ("ID_SERIAL_SHORT", "SERIAL"),
    ("ID_WWN", "WWN"),
    ("ID_FS_UUID", "UUID"),
    ("ID_FS_LABEL", "LABEL"),
];

/// `by-*` directories whose names carry values the snapshot does not hold (partition UUIDs) or that udev escapes
/// (labels), so substitution cannot be trusted: such links are dropped.
const DROPPED_LINK_DIRS: &[&str] = &["/by-partuuid/", "/by-partlabel/", "/by-label/"];

/// Links and paths that carry device-mapper, LVM or md names (often derived from the hostname) or their UUIDs.
const IDENTIFYING_LINK_PARTS: &[&str] = &["/dm-name-", "/dm-uuid-", "/lvm-pv-uuid-", "/md-name-", "/md-uuid-"];

/// A `/dev/...` path that is not a plain kernel name or a `/dev/disk/` link: `/dev/mapper/<vg>-<lv>`, `/dev/<vg>/<lv>`.
fn is_identifying_dev_path(path: &str) -> bool {
    IDENTIFYING_LINK_PARTS.iter().any(|d| path.contains(d))
        || path
            .strip_prefix("/dev/")
            .is_some_and(|rest| rest.contains('/') && !rest.starts_with("disk/"))
}

#[derive(Default)]
struct Placeholders {
    secrets: Vec<(String, String)>,
    paths: BTreeMap<String, String>,
}

impl Placeholders {
    fn collect(snapshot: &SystemSnapshot) -> Self {
        let mut p = Self::default();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for b in &snapshot.block_devices {
            for (key, tag) in SECRET_KEYS {
                if let Some(v) = b.prop(key) {
                    if p.secrets.iter().any(|(o, _)| o == v) {
                        continue;
                    }
                    let n = counts.entry(tag).or_insert(0);
                    *n += 1;
                    p.secrets.push((v.to_string(), format!("{tag}{n:03}")));
                }
            }
        }
        // Longest first, so a value that contains another is replaced whole.
        p.secrets.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
        p
    }

    fn sub(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (value, placeholder) in &self.secrets {
            if value.len() >= 3 {
                out = out.replace(value.as_str(), placeholder);
            } else if out == *value {
                out.clone_from(placeholder);
            }
        }
        out
    }

    fn path(&mut self, prefix: &str, original: &str) -> String {
        let n = self.paths.len() + 1;
        self.paths
            .entry(format!("{prefix}\0{original}"))
            .or_insert_with(|| format!("{prefix}{n:03}"))
            .clone()
    }
}

fn is_kept_mount_point(mp: &str) -> bool {
    ESSENTIAL_MOUNTS.contains(&mp) || LIVE_MEDIUM_MOUNTS.contains(&mp)
}

fn scrub_block(p: &mut Placeholders, b: &SnapBlock, keep_path: &dyn Fn(&str) -> bool) -> SnapBlock {
    let udev = b
        .udev
        .iter()
        .filter(|(k, _)| UDEV_ALLOWLIST.contains(&k.as_str()))
        .map(|(k, v)| {
            let v = if k == "DEVLINKS" {
                v.split_whitespace()
                    // `contains`: newer udev also nests them, as `/dev/disk/by-path/<id>-part/by-partuuid/<uuid>`.
                    .filter(|l| !DROPPED_LINK_DIRS.iter().any(|d| l.contains(d)) && !is_identifying_dev_path(l))
                    .map(|l| p.sub(l))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                p.sub(v)
            };
            (k.clone(), v)
        })
        .collect();
    // The device-mapper name and uuid carry the volume group, the logical volume and the LUKS uuid; the kind stays.
    let dm = b.dm.as_ref().map(|d| DmInfo {
        name: p.path("dm-name-", &d.name),
        uuid: p.path("dm-uuid-", &d.uuid),
        kind: d.kind,
    });
    SnapBlock {
        dm,
        loop_backing_file: b.loop_backing_file.as_deref().map(|f| {
            if keep_path(f) {
                f.to_string()
            } else {
                "/scrubbed/backing.img".to_string()
            }
        }),
        udev,
        // A boot-lifetime counter: of no use in a committed fixture.
        diskseq: 0,
        ..b.clone()
    }
}

/// Returns a copy of `snapshot` that is safe to commit. Mounts that are neither essential nor backed by a known block
/// device (tmpfs, proc, snap squashfs, user mounts of other filesystems) are dropped; they do not affect
/// classification and only bloat and leak.
#[must_use]
pub fn scrub(snapshot: &SystemSnapshot) -> SystemSnapshot {
    let mut p = Placeholders::collect(snapshot);
    let keep_path = |f: &str| {
        LIVE_MEDIUM_MOUNTS.iter().any(|m| f.starts_with(&format!("{m}/"))) || f.starts_with("/var/lib/snapd/")
    };
    let block_devices = snapshot
        .block_devices
        .iter()
        .map(|b| scrub_block(&mut p, b, &keep_path))
        .collect();
    let mut mounts = Vec::new();
    for m in &snapshot.mounts {
        let essential = is_kept_mount_point(&m.mount_point);
        if !essential && snapshot.resolve_mount(m).is_none() {
            continue;
        }
        let mount_point = if essential {
            m.mount_point.clone()
        } else {
            p.path("/mnt/scrubbed", &m.mount_point)
        };
        let source = if is_identifying_dev_path(&m.source) {
            p.path("/dev/scrubbed/source", &m.source)
        } else if m.source.starts_with("/dev/") {
            p.sub(&m.source)
        } else if m.source.starts_with('/') {
            p.path("/scrubbed/source", &m.source)
        } else {
            m.source.clone()
        };
        let root = if m.root == "/" || m.root.starts_with("/@") {
            m.root.clone()
        } else {
            "/scrubbed".to_string()
        };
        mounts.push(MountEntry {
            major_minor: m.major_minor.clone(),
            root,
            mount_point,
            fs_type: m.fs_type.clone(),
            source,
            super_options: String::new(),
        });
    }
    let swaps = snapshot
        .swaps
        .iter()
        .map(|s| {
            if is_identifying_dev_path(s) {
                p.path("/dev/scrubbed/swap", s)
            } else if s.starts_with("/dev/") {
                p.sub(s)
            } else {
                p.path("/scrubbed/swap", s)
            }
        })
        .collect();
    SystemSnapshot {
        version: snapshot.version,
        note: snapshot.note.clone(),
        block_devices,
        mounts,
        swaps,
        // Major:minor numbers say nothing about their owner.
        swap_devices: snapshot.swap_devices.clone(),
        running_from: snapshot.running_from.clone(),
        // Process names and pids belong to the capturing session, not to the device: a fixture does not keep them.
        open_by: Vec::new(),
        // The fsid is a filesystem uuid: it gets the same placeholder as every other uuid. Members are kernel names.
        btrfs: snapshot
            .btrfs
            .iter()
            .map(|f| {
                // Usually the members' `ID_FS_UUID`, which already has a placeholder; else a path-style one.
                let known = p.sub(&f.fsid);
                BtrfsFs {
                    major_minor: f.major_minor.clone(),
                    fsid: if known == f.fsid {
                        p.path("FSID", &f.fsid)
                    } else {
                        known
                    },
                    members: f.members.clone(),
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::DmKind;

    fn block(name: &str, parent: Option<&str>, mm: &str, udev: &[(&str, &str)]) -> SnapBlock {
        SnapBlock {
            name: name.into(),
            parent: parent.map(Into::into),
            sysfs_path: format!("/sys/devices/pci0000:00/usb1/1-2/block/{name}"),
            major_minor: mm.into(),
            size_sectors: 1000,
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
            udev: udev.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
        }
    }

    fn sensitive() -> SystemSnapshot {
        SystemSnapshot {
            version: 1,
            note: None,
            block_devices: vec![
                block(
                    "sda",
                    None,
                    "8:0",
                    &[
                        ("ID_BUS", "usb"),
                        ("ID_SERIAL_SHORT", "4C530001230508114F2A"),
                        ("ID_WWN", "0x5001b444a1b2c3d4"),
                        ("ID_VENDOR", "SanDisk"),
                        ("ID_SOMETHING_ELSE", "dropped-secret-value"),
                        (
                            "DEVLINKS",
                            "/dev/disk/by-id/usb-SanDisk_Ultra_4C530001230508114F2A-0:0 \
                             /dev/disk/by-id/wwn-0x5001b444a1b2c3d4 /dev/disk/by-path/pci-0000:00:14.0-usb-0:2:1.0-scsi-0:0:0:0",
                        ),
                    ],
                ),
                block(
                    "sda1",
                    Some("sda"),
                    "8:1",
                    &[
                        ("ID_FS_UUID", "1234-ABCD"),
                        ("ID_FS_LABEL", "Anas Photos"),
                        (
                            "DEVLINKS",
                            "/dev/disk/by-uuid/1234-ABCD /dev/disk/by-partuuid/aaaa-bbbb-cccc /dev/disk/by-label/Anas\\x20Photos \
                             /dev/disk/by-path/pci-0000:00:04.0-part/by-partuuid/cccc-dddd-eeee-ffff",
                        ),
                    ],
                ),
                block("sdb1", Some("sdb"), "8:17", &[]),
            ],
            mounts: vec![
                MountEntry {
                    major_minor: "8:1".into(),
                    root: "/".into(),
                    mount_point: "/media/ana/Anas Photos".into(),
                    fs_type: "vfat".into(),
                    source: "/dev/disk/by-uuid/1234-ABCD".into(),
                    super_options: "rw,uid=1000".into(),
                },
                MountEntry {
                    major_minor: "8:17".into(),
                    root: "/".into(),
                    mount_point: "/".into(),
                    fs_type: "ext4".into(),
                    source: "/dev/sdb1".into(),
                    super_options: "rw".into(),
                },
                MountEntry {
                    major_minor: "0:30".into(),
                    root: "/".into(),
                    mount_point: "/home/ana/secret-mount".into(),
                    fs_type: "tmpfs".into(),
                    source: "tmpfs".into(),
                    super_options: "size=1g".into(),
                },
            ],
            swaps: vec!["/home/ana/swapfile".into(), "/dev/zram0".into()],
            swap_devices: vec![],
            running_from: vec![],
            open_by: vec![],
            btrfs: vec![BtrfsFs {
                major_minor: "0:30".into(),
                fsid: "deadbeef-0000-4000-8000-ana-laptop".into(),
                members: vec!["sda1".into(), "sdb1".into()],
            }],
        }
    }

    #[test]
    fn scrubbed_output_contains_no_original_values() {
        let out = serde_json_free(&scrub(&sensitive()));
        for secret in [
            "4C530001230508114F2A",
            "0x5001b444a1b2c3d4",
            "1234-ABCD",
            "Anas",
            "ana",
            "aaaa-bbbb-cccc",
            "cccc-dddd-eeee-ffff",
            "dropped-secret-value",
            "secret-mount",
            "swapfile",
        ] {
            assert!(!out.contains(secret), "{secret} leaked in {out}");
        }
    }

    #[test]
    fn a_live_diskseq_is_zeroed() {
        let mut snap = sensitive();
        for b in &mut snap.block_devices {
            b.diskseq = 301;
        }
        let s = scrub(&snap);
        assert!(!s.block_devices.is_empty());
        assert!(s.block_devices.iter().all(|b| b.diskseq == 0));
    }

    #[test]
    fn the_btrfs_fsid_does_not_leak_and_the_members_stay() {
        let s = scrub(&sensitive());
        assert_eq!(s.btrfs.len(), 1);
        assert_eq!((s.btrfs[0].major_minor.as_str(), s.btrfs[0].members.len()), ("0:30", 2));
        assert!(!s.btrfs[0].fsid.contains("deadbeef") && !s.btrfs[0].fsid.contains("ana"));
    }

    #[test]
    fn device_mapper_names_and_uuids_do_not_leak() {
        let mut s = sensitive();
        s.block_devices.push(block(
            "dm-0",
            None,
            "254:0",
            &[(
                "DEVLINKS",
                "/dev/mapper/ana--laptop-root /dev/ana-laptop/root /dev/disk/by-id/dm-name-ana--laptop-root \
                 /dev/disk/by-id/dm-uuid-LVM-abcdef /dev/disk/by-id/dm-uuid-CRYPT-LUKS2-0123456789abcdef-luks-x \
                 /dev/disk/by-uuid/1234-ABCD",
            )],
        ));
        s.mounts[1].source = "/dev/mapper/ana--laptop-root".into();
        s.swaps.push("/dev/ana-laptop/swap".into());
        let dm = s.block_devices.last_mut().unwrap();
        dm.dm = Some(DmInfo {
            name: "ana--laptop-root".into(),
            uuid: "LVM-abcdef-ana-laptop".into(),
            kind: DmKind::Lvm,
        });
        let out = serde_json_free(&scrub(&s));
        assert!(out.contains("kind: Lvm"), "the dm kind is kept: {out}");
        for secret in ["ana--laptop", "ana-laptop", "abcdef", "0123456789"] {
            assert!(!out.contains(secret), "{secret} leaked in {out}");
        }
    }

    #[test]
    fn same_value_gets_the_same_placeholder_everywhere() {
        let s = scrub(&sensitive());
        let uuid = s.block("sda1").unwrap().prop("ID_FS_UUID").unwrap().to_string();
        assert_ne!(uuid, "1234-ABCD");
        assert!(
            s.block("sda1")
                .unwrap()
                .prop("DEVLINKS")
                .unwrap()
                .contains(&format!("by-uuid/{uuid}"))
        );
        assert_eq!(s.mounts[0].source, format!("/dev/disk/by-uuid/{uuid}"));
        let serial = s.block("sda").unwrap().prop("ID_SERIAL_SHORT").unwrap().to_string();
        assert!(
            s.block("sda")
                .unwrap()
                .prop("DEVLINKS")
                .unwrap()
                .contains(&format!("_{serial}-0:0"))
        );
    }

    #[test]
    fn keeps_essential_mounts_and_drops_unrelated_ones() {
        let s = scrub(&sensitive());
        assert!(s.mounts.iter().any(|m| m.mount_point == "/" && m.source == "/dev/sdb1"));
        assert!(s.mounts.iter().all(|m| m.fs_type != "tmpfs"));
        assert_eq!(s.swaps[1], "/dev/zram0");
    }

    #[test]
    fn scrubbing_does_not_change_system_disks() {
        let s = sensitive();
        assert_eq!(scrub(&s).system_disks(), s.system_disks());
    }

    #[test]
    fn unknown_udev_keys_are_dropped() {
        let s = scrub(&sensitive());
        assert!(!s.block("sda").unwrap().udev.contains_key("ID_SOMETHING_ELSE"));
    }

    /// The tests may not use `serde_json` in non-dev code; `Debug` output covers every field for a leak check.
    fn serde_json_free(s: &SystemSnapshot) -> String {
        format!("{s:?}")
    }
}
