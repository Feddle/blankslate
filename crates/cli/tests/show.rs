mod support;

use blankslate::exit::Exit;
use blankslate::list::build;
use blankslate::run::{CliError, show};
use blankslate_core::platform::{Platform, PlatformEvent, WatchHandle};
use blankslate_core::{Error, SystemSnapshot};
use serde_json::Value;
use std::sync::mpsc::Sender;
use support::{fixture_names, load, with_snapshots};

struct One(Result<SystemSnapshot, Error>);

impl Platform for One {
    fn snapshot(&self) -> Result<SystemSnapshot, Error> {
        self.0.clone()
    }
    fn watch(&self, _: Sender<PlatformEvent>) -> Result<WatchHandle, Error> {
        Err(Error::Io("no watch".into()))
    }
    fn unmount(&self, _: &blankslate_core::Device) -> Result<Vec<String>, Error> {
        unreachable!("show never unmounts")
    }
}

fn run(name: &str, query: &str, json: bool) -> Result<String, CliError> {
    let mut out = Vec::new();
    show(&One(Ok(load(name))), query, json, &mut out)?;
    Ok(String::from_utf8(out).unwrap())
}

#[test]
fn snapshots_of_show_for_every_device_of_every_fixture() {
    with_snapshots(|| {
        for name in fixture_names() {
            let list = build(&load(&name));
            for e in list.removable.iter().chain(&list.protected) {
                let kernel = &e.device.platform.kernel_name;
                let human = run(&name, kernel, false).unwrap();
                let json = run(&name, kernel, true).unwrap();
                insta::assert_snapshot!(format!("show.{name}.{kernel}.human"), human);
                insta::assert_snapshot!(format!("show.{name}.{kernel}.json"), json);
            }
        }
    });
}

#[test]
fn show_json_is_schema_2_with_one_device_entry() {
    let v: Value = serde_json::from_str(&run("usb-stick-mounted", "sdb", true).unwrap()).unwrap();
    assert_eq!(v["schema"], 2);
    assert_eq!(v["device"]["verdict"], "blocked");
    assert_eq!(v["device"]["blocks"][0]["block"], "mounted");
    assert!(v["device"]["warnings"].is_array());
}

#[test]
fn show_prints_every_block_and_the_protected_reason() {
    let blocked = run("usb-stick-mounted", "sdb", false).unwrap();
    assert!(blocked.contains("  Block:  mounted at "), "{blocked}");
    let protected = run("usb-stick-mounted", "sda", false).unwrap();
    assert!(protected.contains("  Reason: system disk"), "{protected}");
}

#[test]
fn an_unknown_device_is_a_usage_error() {
    let e = run("usb-stick-mounted", "nonesuch", false).unwrap_err();
    assert_eq!(e.exit(), Exit::Usage);
    assert_eq!(e.message().unwrap(), "no device matches \"nonesuch\"");
}

#[test]
fn an_ambiguous_device_is_a_usage_error_listing_the_matches() {
    let mut s = load("serialless-sticks-one-path");
    for name in ["sdb", "sdc"] {
        let b = s.block_devices.iter_mut().find(|b| b.name == name).unwrap();
        b.udev.insert("ID_SERIAL_SHORT".into(), "SAME".into());
    }
    let tags: Vec<String> = build(&s)
        .removable
        .iter()
        .map(|e| e.device.display_tag.clone())
        .collect();
    let mut out = Vec::new();
    let e = show(&One(Ok(s)), "SAME", false, &mut out).unwrap_err();
    assert_eq!(e.exit(), Exit::Usage);
    assert_eq!(
        e.message().unwrap(),
        format!("\"SAME\" matches 2 devices: {}", tags.join("; "))
    );
    assert_eq!(out, Vec::<u8>::new());
}

#[test]
fn a_failing_snapshot_is_a_discovery_error() {
    let mut out = Vec::new();
    let e = show(&One(Err(Error::Io("boom".into()))), "sdb", false, &mut out).unwrap_err();
    assert_eq!(e.exit(), Exit::Discovery);
    assert_eq!(out, Vec::<u8>::new());
}
