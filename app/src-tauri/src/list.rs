//! The wire types of the Devices screen and the one function that builds them. Pure over a snapshot (invariant 4);
//! the verdicts are the core's, the app adds none (invariant 3).

use blankslate_core::jobs::{Admission, admission};
use blankslate_core::{Device, EmptySlot, SystemSnapshot, Verdict, classify, discover, empty_slots};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DeviceEntry {
    pub device: Device,
    pub verdict: Verdict,
    /// The core's answer to "may this card be selected": `refused` gets no selection control, `needs_large_ack`
    /// is selectable and the sheet collects the acknowledgement. The UI renders it and never derives it (invariant 3).
    pub admission: Admission,
}

/// What `list_devices` returns and the `Ok` event carries: the full list every time, never a delta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DeviceList {
    /// Every device with media, candidates and protected alike; the UI groups them by verdict.
    pub entries: Vec<DeviceEntry>,
    /// Reader slots with no card (PRD §4.3): shown as slots, never as devices.
    pub empty_slots: Vec<EmptySlot>,
    /// Set when hotplug updates are not running (the monitor could not start): the list is a one-time read.
    pub updates_unavailable: Option<String>,
}

#[must_use]
pub fn build_list(snapshot: &SystemSnapshot) -> DeviceList {
    DeviceList {
        entries: discover(snapshot)
            .into_iter()
            .map(|device| {
                let verdict = classify(snapshot, &device);
                let admission = admission(&verdict);
                DeviceEntry {
                    device,
                    verdict,
                    admission,
                }
            })
            .collect(),
        empty_slots: empty_slots(snapshot),
        updates_unavailable: None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use blankslate_core::jobs::Admission;
    use blankslate_core::{Reason, SystemSnapshot, Verdict};

    use super::build_list;

    pub fn load(name: &str) -> SystemSnapshot {
        // Read at run time: the test binary may be reused from another worktree (CLAUDE.md).
        let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
        let path = dir.join("../../fixtures/snapshots").join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn a_mounted_stick_is_listed_beside_the_protected_system_disk() {
        let list = build_list(&load("usb-stick-mounted"));
        let blocked = list
            .entries
            .iter()
            .filter(|e| matches!(e.verdict, Verdict::Blocked { .. }))
            .count();
        assert_eq!(blocked, 1);
        assert!(list.entries.iter().any(|e| matches!(
            e.verdict,
            Verdict::Protected {
                reason: Reason::SystemDisk { .. }
            }
        )));
        assert_eq!(list.updates_unavailable, None);
    }

    #[test]
    fn a_reader_without_a_card_is_a_slot_not_a_device() {
        let list = build_list(&load("empty-reader-slot"));
        assert_eq!(list.empty_slots.len(), 1);
        assert!(list.entries.iter().all(|e| e.device.fingerprint.capacity_bytes > 0));
    }

    #[test]
    fn the_wire_shape_is_the_cores_tagged_json() {
        let list = build_list(&load("usb-stick-mounted"));
        let json = serde_json::to_value(&list).expect("serialises");
        let stick = json["entries"]
            .as_array()
            .and_then(|a| a.iter().find(|e| e["verdict"]["verdict"] == "blocked"))
            .expect("a blocked entry");
        assert!(stick["device"]["fingerprint"]["capacity_bytes"].is_u64());
        assert!(stick["device"]["fingerprint"]["sysfs_path"].is_string());
        let protected = json["entries"]
            .as_array()
            .and_then(|a| a.iter().find(|e| e["verdict"]["verdict"] == "protected"))
            .expect("a protected entry");
        assert_eq!(protected["verdict"]["reason"]["reason"], "system_disk");
    }

    #[test]
    fn every_fixture_builds_and_survives_a_json_round_trip() {
        for name in [
            "casper-live-usb",
            "emmc-boot-partitions",
            "empty-reader-slot",
            "luks-root-on-usb",
            "nvme-luks-laptop",
            "sd-card-reader",
            "usb-hdd-6tb",
            "usb-stick-mounted",
            "vm-virtio-root",
        ] {
            let list = build_list(&load(name));
            let json = serde_json::to_string(&list).expect("serialises");
            let back: super::DeviceList = serde_json::from_str(&json).expect("deserialises");
            assert_eq!(back, list, "{name}");
        }
    }

    #[test]
    fn admission_is_the_cores_answer_for_every_entry_of_every_fixture() {
        use blankslate_core::jobs::admission;
        for name in [
            "casper-live-usb",
            "emmc-boot-partitions",
            "luks-root-on-usb",
            "nvme-luks-laptop",
            "sd-card-reader",
            "usb-hdd-6tb",
            "usb-stick-mounted",
            "vm-virtio-root",
        ] {
            for e in build_list(&load(name)).entries {
                assert_eq!(e.admission, admission(&e.verdict), "{name}");
            }
        }
    }

    fn admissions(list: &super::DeviceList) -> Vec<(String, Admission)> {
        list.entries
            .iter()
            .map(|e| (e.device.display_tag.clone(), e.admission))
            .collect()
    }

    #[test]
    fn the_wire_admission_of_a_card_a_system_disk_and_a_too_large_disk() {
        let sd = admissions(&build_list(&load("sd-card-reader")));
        assert!(
            sd.iter()
                .any(|(t, a)| t.starts_with("SD card") && *a == Admission::Ready),
            "{sd:?}"
        );
        assert!(
            sd.iter()
                .any(|(t, a)| t.starts_with("ATA Samsung SSD 870") && *a == Admission::Refused),
            "the protected system disk: {sd:?}"
        );
        let big = admissions(&build_list(&load("usb-hdd-6tb")));
        assert!(
            big.iter()
                .any(|(t, a)| t.starts_with("WD Elements") && *a == Admission::Refused),
            "over 4 TB is protected, not acknowledgeable: {big:?}"
        );
    }

    #[test]
    fn a_stick_over_512_gb_needs_the_acknowledgement_on_the_wire() {
        let mut snapshot = load("sd-card-reader");
        let card = snapshot
            .block_devices
            .iter_mut()
            .find(|b| b.name == "mmcblk0")
            .expect("the card");
        card.size_sectors = 600_000_000_000 / 512;
        let list = build_list(&snapshot);
        let entry = list
            .entries
            .iter()
            .find(|e| e.device.display_tag.starts_with("SD card"))
            .expect("the card");
        assert_eq!(entry.admission, Admission::NeedsLargeAck);
        let json = serde_json::to_value(&list).expect("serialises");
        let wire = json["entries"]
            .as_array()
            .and_then(|a| a.iter().find(|e| e["admission"] == "needs_large_ack"))
            .expect("an entry that needs the acknowledgement");
        assert_eq!(wire["verdict"]["verdict"], "blocked");
    }

    #[test]
    fn a_blocked_by_mount_entry_is_refused_on_the_wire() {
        let json = serde_json::to_value(build_list(&load("usb-stick-mounted"))).expect("serialises");
        let stick = json["entries"]
            .as_array()
            .and_then(|a| a.iter().find(|e| e["verdict"]["verdict"] == "blocked"))
            .expect("a blocked entry");
        assert_eq!(stick["admission"], "refused");
    }

    #[test]
    fn sysfs_paths_are_unique_per_listed_device() {
        // The UI keys cards on fingerprint.sysfs_path (review point 6); it must be unique within one list.
        let snapshot = load("usb-stick-mounted");
        let list = build_list(&snapshot);
        let mut paths: Vec<_> = list
            .entries
            .iter()
            .map(|e| e.device.fingerprint.sysfs_path.clone())
            .collect();
        let total = paths.len();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), total);
    }
}
