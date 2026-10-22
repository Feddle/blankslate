//! Runs against this machine's own sysfs and `/proc` (read-only; nothing under `/dev` is opened). Prints what it
//! checked, or why it skipped: run with `--nocapture`.

use blankslate_core::platform::{self, Platform};
use blankslate_core::{Reason, Verdict, classify, discover};

#[test]
fn the_disk_holding_root_is_protected_as_the_system_disk() {
    let snapshot = platform::current().snapshot().expect("a snapshot of this machine");
    let devices = discover(&snapshot);
    let root = snapshot
        .mounts
        .iter()
        .find(|m| m.mount_point == "/")
        .expect("snapshot() guarantees a / entry");
    let Some(backing) = snapshot.resolve_mount(root) else {
        eprintln!(
            "SKIP: / ({} on {}) has no backing block device in sysfs (container?)",
            root.fs_type, root.source
        );
        return;
    };
    let disk = snapshot.disk_of(backing);
    let Some(device) = devices.iter().find(|d| d.platform.kernel_name == disk.name) else {
        eprintln!(
            "SKIP: the disk {} backing / is not listed by discover (not initialised by udev?)",
            disk.name
        );
        return;
    };
    let verdict = classify(&snapshot, device);
    eprintln!(
        "CHECKED: / is on {} (disk {}, {}): {verdict:?}",
        backing.name, disk.name, device.display_tag
    );
    match verdict {
        Verdict::Protected {
            reason: Reason::SystemDisk { mounts },
        } => assert!(mounts.contains(&"/".to_string())),
        other => panic!("the disk holding / is {other:?}"),
    }
    assert!(
        devices
            .iter()
            .all(|d| !(d.platform.kernel_name == disk.name
                && matches!(classify(&snapshot, d), Verdict::Wipeable { .. })))
    );
}
