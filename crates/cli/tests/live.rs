//! Runs against this machine's own sysfs and `/proc` (read-only; nothing under `/dev` is opened). Prints what it
//! checked, or why it skipped: run with `--nocapture`.

use blankslate::list::build;
use blankslate_core::platform::{self, Platform};
use blankslate_core::{Reason, Verdict};

#[test]
fn the_disk_holding_root_is_listed_as_protected_and_never_as_removable() {
    let snapshot = platform::current().snapshot().expect("a snapshot of this machine");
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
    let disk = snapshot.disk_of(backing).name.clone();
    let list = build(&snapshot);
    let in_group = |g: &[blankslate::list::Entry]| g.iter().any(|e| e.device.platform.kernel_name == disk);
    if !in_group(&list.protected) && !in_group(&list.removable) {
        eprintln!("SKIP: the disk {disk} backing / is not listed by discover (not initialised by udev?)");
        return;
    }
    assert!(!in_group(&list.removable), "{disk} holds / and is listed as removable");
    let entry = list
        .protected
        .iter()
        .find(|e| e.device.platform.kernel_name == disk)
        .unwrap();
    eprintln!("CHECKED: / is on {} (disk {disk}): {:?}", backing.name, entry.verdict);
    assert!(matches!(
        &entry.verdict,
        Verdict::Protected { reason: Reason::SystemDisk { mounts } } if mounts.contains(&"/".to_string())
    ));
}
