mod support;

use blankslate::list::{DeviceList, build};
use blankslate::resolve::{ResolveError, resolve};
use support::load;

fn stick() -> DeviceList {
    build(&load("usb-stick-mounted"))
}

fn kernel(list: &DeviceList, query: &str) -> Result<String, ResolveError> {
    resolve(list, query).map(|e| e.device.platform.kernel_name.clone())
}

#[test]
fn matches_by_by_id_path() {
    let list = stick();
    let by_id = list.removable[0]
        .device
        .fingerprint
        .by_id
        .clone()
        .expect("fixture has a by-id link");
    assert_eq!(kernel(&list, &by_id).unwrap(), "sdb");
}

#[test]
fn matches_by_tag_suffix_with_or_without_dots_in_any_case() {
    let list = stick();
    for q in ["4F2A", "...4F2A", "…4f2a", "F2A"] {
        assert_eq!(kernel(&list, q).as_deref(), Ok("sdb"), "{q}");
    }
}

#[test]
fn matches_by_serial() {
    let list = stick();
    let serial = list.removable[0]
        .device
        .fingerprint
        .serial
        .clone()
        .expect("fixture has a serial");
    assert_eq!(kernel(&list, &serial).unwrap(), "sdb");
}

#[test]
fn matches_by_kernel_name_with_or_without_dev() {
    let list = stick();
    assert_eq!(kernel(&list, "sdb").unwrap(), "sdb");
    assert_eq!(kernel(&list, "/dev/sdb").unwrap(), "sdb");
    // Protected devices resolve too, so `show` can explain them.
    assert_eq!(kernel(&list, "sda").unwrap(), "sda");
}

#[test]
fn nothing_matching_is_not_found() {
    let list = stick();
    for q in ["zzzz", "", "...", "sdz", "/dev/sdbb"] {
        assert_eq!(kernel(&list, q), Err(ResolveError::NotFound(q.to_string())), "{q:?}");
    }
}

#[test]
fn several_matches_are_ambiguous_and_list_every_tag() {
    // The two sticks of this fixture have different tags; give them one serial so a single query hits both.
    let mut s = load("serialless-sticks-one-path");
    for name in ["sdb", "sdc"] {
        let b = s.block_devices.iter_mut().find(|b| b.name == name).unwrap();
        b.udev.insert("ID_SERIAL_SHORT".into(), "SAME".into());
    }
    let list = build(&s);
    let tags: Vec<String> = list.removable.iter().map(|e| e.device.display_tag.clone()).collect();
    match resolve(&list, "SAME") {
        Err(ResolveError::Ambiguous { query, matches }) => {
            assert_eq!(query, "SAME");
            assert_eq!(matches.len(), 2, "{matches:?}");
            assert!(matches.iter().all(|m| tags.contains(m)));
        }
        other => panic!("expected ambiguity, got {other:?}"),
    }
}

#[test]
fn ambiguity_message_names_the_matches() {
    let e = ResolveError::Ambiguous {
        query: "A".into(),
        matches: vec!["One · ...1A".into(), "Two · ...2A".into()],
    };
    assert_eq!(e.to_string(), "\"A\" matches 2 devices: One · ...1A; Two · ...2A");
}
