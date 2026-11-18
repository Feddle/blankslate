//! `unmount_device` (bs-shn, PRD §5.2): protected devices are never handed to the platform. A recording fake, no D-Bus.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::Sender;

use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::unmount::{UnmountError, unmount_device};
use blankslate_core::{Device, Error, Reason, Result, SystemSnapshot, Verdict, classify, discover};

struct Recorder {
    unmounted: Mutex<Vec<String>>,
    answer: Result<()>,
}

impl Recorder {
    fn ok() -> Self {
        Self {
            unmounted: Mutex::default(),
            answer: Ok(()),
        }
    }
}

impl Platform for Recorder {
    fn snapshot(&self) -> Result<SystemSnapshot> {
        unreachable!("unmount_device takes the snapshot it is given")
    }
    fn watch(&self, _: Sender<PlatformEvent>) -> Result<WatchHandle> {
        unreachable!()
    }
    fn unmount(&self, device: &Device) -> Result<Vec<String>> {
        self.unmounted.lock().unwrap().push(device.platform.kernel_name.clone());
        self.answer.clone()?;
        Ok(device.partitions.iter().flat_map(|p| p.mount_points.clone()).collect())
    }
}

fn fixtures() -> Vec<(String, SystemSnapshot)> {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../fixtures/snapshots");
    let mut all = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&path).unwrap();
            all.push((
                path.file_stem().unwrap().to_string_lossy().into_owned(),
                serde_json::from_str(&text).unwrap(),
            ));
        }
    }
    assert_ne!(all.len(), 0);
    all
}

#[test]
fn every_protected_device_of_every_fixture_is_refused_and_every_other_one_is_passed_on() {
    let (mut refused, mut passed) = (0, 0);
    for (name, snapshot) in fixtures() {
        for device in discover(&snapshot) {
            let platform = Recorder::ok();
            let result = unmount_device(&platform, &snapshot, &device);
            let calls = platform.unmounted.lock().unwrap().len();
            if let Verdict::Protected { reason } = classify(&snapshot, &device) {
                {
                    assert_eq!(
                        result,
                        Err(UnmountError::Refused(reason)),
                        "{name} {}",
                        device.display_tag
                    );
                    assert_eq!(calls, 0, "{name} {}", device.display_tag);
                    refused += 1;
                }
            } else {
                {
                    assert!(result.is_ok(), "{name} {}", device.display_tag);
                    assert_eq!(calls, 1, "{name} {}", device.display_tag);
                    passed += 1;
                }
            }
        }
    }
    assert!(refused > 0 && passed > 0, "refused {refused}, passed {passed}");
}

fn first(name: &str, want: impl Fn(&Verdict) -> bool) -> (SystemSnapshot, Device) {
    let snapshot = fixtures().into_iter().find(|(n, _)| n == name).unwrap().1;
    let device = discover(&snapshot)
        .into_iter()
        .find(|d| want(&classify(&snapshot, d)))
        .unwrap_or_else(|| panic!("{name} has no such device"));
    (snapshot, device)
}

#[test]
fn a_swap_device_is_refused_with_its_reason() {
    let (snapshot, device) = first("swap-on-stick", |v| {
        matches!(v, Verdict::Protected { reason: Reason::Swap })
    });
    let platform = Recorder::ok();
    assert!(matches!(
        unmount_device(&platform, &snapshot, &device),
        Err(UnmountError::Refused(Reason::Swap))
    ));
    assert!(platform.unmounted.lock().unwrap().is_empty());
}

#[test]
fn a_mounted_stick_is_unmounted_and_its_mount_points_returned() {
    let (snapshot, device) = first("usb-stick-mounted", |v| matches!(v, Verdict::Blocked { .. }));
    let platform = Recorder::ok();
    let released = unmount_device(&platform, &snapshot, &device).unwrap();
    assert_ne!(released, Vec::<String>::new());
}

#[test]
fn a_platform_failure_comes_through_unchanged() {
    let (snapshot, device) = first("usb-stick-mounted", |v| matches!(v, Verdict::Blocked { .. }));
    let platform = Recorder {
        unmounted: Mutex::default(),
        answer: Err(Error::NotAuthorised),
    };
    assert_eq!(
        unmount_device(&platform, &snapshot, &device),
        Err(UnmountError::Platform(Error::NotAuthorised))
    );
}
