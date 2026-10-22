mod support;

use blankslate::list::{DeviceList, build, render_human, render_json};
use blankslate_core::SystemSnapshot;
use serde_json::Value;
use support::{fixture_names, load, with_snapshots};

fn read_only_stick() -> SystemSnapshot {
    let mut s = load("usb-stick-mounted");
    s.block_devices.iter_mut().find(|b| b.name == "sdb").unwrap().read_only = true;
    s
}

fn json(list: &DeviceList) -> Value {
    serde_json::from_str(&render_json(list, false)).unwrap()
}

fn names(v: &Value, group: &str) -> Vec<String> {
    v[group]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["platform"]["kernel_name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn snapshots_of_every_fixture() {
    with_snapshots(|| {
        let mut all = fixture_names()
            .into_iter()
            .map(|n| (n.clone(), load(&n)))
            .collect::<Vec<_>>();
        all.push(("read-only-stick".into(), read_only_stick()));
        for (name, snapshot) in all {
            let list = build(&snapshot);
            insta::assert_snapshot!(format!("{name}.human"), render_human(&list, false));
            insta::assert_snapshot!(format!("{name}.human-all"), render_human(&list, true));
            insta::assert_snapshot!(format!("{name}.json"), render_json(&list, false));
        }
    });
}

#[test]
fn json_carries_schema_2_and_both_groups_for_every_fixture() {
    for name in fixture_names() {
        let v = json(&build(&load(&name)));
        assert_eq!(v["schema"], 2, "{name}");
        assert!(v["removable"].is_array(), "{name}");
        assert!(v["protected"].is_array(), "{name}");
        assert!(v["empty_slots"].is_array(), "{name}");
    }
}

#[test]
fn entry_shape_is_the_device_plus_the_verdict() {
    let v = json(&build(&load("usb-stick-mounted")));
    let keys = |e: &Value| e.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    // The verdict is flattened into the entry: a blocked one adds its blocks and warnings.
    let device_keys = [
        "blocks",
        "discard_supported",
        "display_tag",
        "fingerprint",
        "media",
        "mount_points",
        "partitions",
        "platform",
        "read_only",
        "removable_hint",
        "verdict",
        "warnings",
    ];

    let candidate = &v["removable"][0];
    assert_eq!(keys(candidate), device_keys);
    assert_eq!(candidate["verdict"], "blocked");
    // Flattening leaves byte counts as plain JSON numbers.
    assert_eq!(candidate["fingerprint"]["capacity_bytes"], 32_015_679_488_u64);
    assert!(candidate["partitions"][0]["capacity_bytes"].is_u64());

    let system = &v["protected"][0];
    let mut with_reason: Vec<&str> = device_keys
        .iter()
        .copied()
        .filter(|k| !matches!(*k, "blocks" | "warnings"))
        .collect();
    with_reason.push("reason");
    with_reason.sort_unstable();
    assert_eq!(keys(system), with_reason);
    assert_eq!(system["verdict"], "protected");
    assert_eq!(system["reason"]["reason"], "system_disk");
    assert_eq!(system["reason"]["mounts"][0], "/");
}

#[test]
fn the_vm_system_disk_is_protected_and_not_removable() {
    let list = build(&load("vm-virtio-root"));
    let v = json(&list);
    assert!(names(&v, "protected").contains(&"vda".to_string()));
    assert!(!names(&v, "removable").contains(&"vda".to_string()));
    assert!(render_human(&list, true).contains("Status: Protected - system disk"));
    assert!(!render_human(&list, false).contains("vda"));
}

#[test]
fn luks_root_on_usb_is_protected_as_a_system_disk() {
    let v = json(&build(&load("luks-root-on-usb")));
    assert!(!names(&v, "removable").contains(&"sdb".to_string()));
    assert!(names(&v, "protected").contains(&"sdb".to_string()));
}

#[test]
fn a_write_protected_card_is_shown_greyed_by_default_with_its_reason() {
    let list = build(&read_only_stick());
    let v = json(&list);
    // Greying is a rendering rule: the JSON keeps it in `protected`.
    assert_eq!(names(&v, "removable"), Vec::<String>::new());
    assert!(names(&v, "protected").contains(&"sdb".to_string()));
    let plain = render_human(&list, false);
    assert!(plain.contains("Status: Protected - write-protected"), "{plain}");
    assert!(!plain.starts_with("No removable devices found."), "{plain}");
    assert!(
        plain.contains("1 protected device hidden (1 system disk), --all shows them"),
        "{plain}"
    );
    assert!(!plain.contains("sda"), "{plain}");
    assert!(render_human(&list, true).contains("Status: Protected - system disk"));
}

#[test]
fn only_read_only_and_no_medium_on_removable_transports_are_greyed() {
    use blankslate::list::greyed;
    let list = build(&read_only_stick());
    let by_kernel = |k: &str| {
        list.protected
            .iter()
            .find(|e| e.device.platform.kernel_name == k)
            .unwrap()
    };
    assert!(greyed(by_kernel("sdb")));
    assert!(!greyed(by_kernel("sda")));
    let hdd = build(&load("usb-hdd-6tb"));
    assert!(hdd.protected.iter().all(|e| !greyed(e)));
}

#[test]
fn an_empty_reader_slot_is_listed_with_and_without_all() {
    let list = build(&load("empty-reader-slot"));
    for all in [false, true] {
        assert!(
            render_human(&list, all).contains("Empty slot: Generic STORAGE DEVICE (USB card reader)"),
            "all={all}"
        );
    }
    assert_eq!(json(&list)["empty_slots"].as_array().unwrap().len(), 1);
}

#[test]
fn warnings_are_listed_in_human_output_and_serialised_in_json() {
    use blankslate_core::{Verdict, Warning};
    let mut list = build(&load("usb-stick-mounted"));
    let warnings = vec![
        Warning::EfiSystemPartition,
        Warning::IsoHybrid,
        Warning::LinuxRoot {
            fs: Some("ext4".into()),
        },
        Warning::LinuxRoot { fs: None },
    ];
    list.removable[0].verdict = Verdict::Wipeable {
        warnings: warnings.clone(),
    };
    let human = render_human(&list, false);
    for line in [
        "  Warning: has an EFI system partition\n",
        "  Warning: looks like a bootable ISO image\n",
        "  Warning: holds a Linux root filesystem (ext4)\n",
        "  Warning: holds a Linux root filesystem\n",
    ] {
        assert!(human.contains(line), "{line:?} missing from\n{human}");
    }
    assert_eq!(
        json(&list)["removable"][0]["warnings"],
        serde_json::json!([
            { "warning": "efi_system_partition" },
            { "warning": "iso_hybrid" },
            { "warning": "linux_root", "fs": "ext4" },
            { "warning": "linux_root", "fs": null },
        ])
    );
}
