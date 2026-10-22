//! `blankslate unmount` (bs-shn, PRD §5.2, §8): exit codes 0, 2, 3, 4 and 5 over a fake platform. No D-Bus.

mod support;

use std::sync::Mutex;
use std::sync::mpsc::Sender;

use blankslate::exit::Exit;
use blankslate::run::{CliError, unmount};
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::{Device, Error, SystemSnapshot};
use support::load;

struct Fake {
    snapshot: Result<SystemSnapshot, Error>,
    answer: Result<(), Error>,
    unmounted: Mutex<Vec<String>>,
}

impl Fake {
    fn new(fixture: &str, answer: Result<(), Error>) -> Self {
        Self {
            snapshot: Ok(load(fixture)),
            answer,
            unmounted: Mutex::default(),
        }
    }
}

impl Platform for Fake {
    fn snapshot(&self) -> Result<SystemSnapshot, Error> {
        self.snapshot.clone()
    }
    fn watch(&self, _: Sender<PlatformEvent>) -> Result<WatchHandle, Error> {
        Err(Error::Io("no watch".into()))
    }
    fn unmount(&self, device: &Device) -> Result<Vec<String>, Error> {
        self.unmounted.lock().unwrap().push(device.platform.kernel_name.clone());
        self.answer.clone()?;
        Ok(device.partitions.iter().flat_map(|p| p.mount_points.clone()).collect())
    }
}

fn exit_of(result: &Result<(), CliError>) -> Exit {
    result.as_ref().map_or_else(CliError::exit, |()| Exit::Ok)
}

#[test]
fn exit_0_and_each_mount_point_is_printed() {
    let fake = Fake::new("usb-stick-mounted", Ok(()));
    let mut out = Vec::new();
    let result = unmount(&fake, "sdb", &mut out);
    assert_eq!(exit_of(&result), Exit::Ok);
    assert!(String::from_utf8(out).unwrap().contains("unmounted /media/ana/PHOTOS"));
    assert_eq!(*fake.unmounted.lock().unwrap(), ["sdb"]);
}

#[test]
fn exit_0_when_nothing_is_mounted() {
    let mut fake = Fake::new("usb-stick-mounted", Ok(()));
    fake.snapshot
        .as_mut()
        .unwrap()
        .mounts
        .retain(|m| m.mount_point != "/media/ana/PHOTOS");
    let mut out = Vec::new();
    let result = unmount(&fake, "sdb", &mut out);
    assert_eq!(exit_of(&result), Exit::Ok);
    assert!(String::from_utf8(out).unwrap().contains("nothing is mounted"));
}

#[test]
fn exit_3_for_a_protected_device_and_nothing_is_unmounted() {
    let fake = Fake::new("usb-stick-mounted", Ok(()));
    let result = unmount(&fake, "sda", &mut Vec::new());
    assert_eq!(exit_of(&result), Exit::Refused);
    assert!(fake.unmounted.lock().unwrap().is_empty());
}

#[test]
fn exit_4_when_polkit_refuses() {
    let fake = Fake::new("usb-stick-mounted", Err(Error::NotAuthorised));
    let result = unmount(&fake, "sdb", &mut Vec::new());
    assert_eq!(exit_of(&result), Exit::NotAuthorised);
}

#[test]
fn exit_5_for_any_other_error() {
    let fake = Fake::new("usb-stick-mounted", Err(Error::Unmount("busy".into())));
    assert_eq!(exit_of(&unmount(&fake, "sdb", &mut Vec::new())), Exit::Discovery);
    let mut fake = Fake::new("usb-stick-mounted", Ok(()));
    fake.snapshot = Err(Error::Io("no mountinfo".into()));
    assert_eq!(exit_of(&unmount(&fake, "sdb", &mut Vec::new())), Exit::Discovery);
}

#[test]
fn exit_2_for_an_unknown_device() {
    let fake = Fake::new("usb-stick-mounted", Ok(()));
    assert_eq!(exit_of(&unmount(&fake, "nope", &mut Vec::new())), Exit::Usage);
    assert!(fake.unmounted.lock().unwrap().is_empty());
}
