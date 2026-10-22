//! The release check (PRD §11): a build without `test-devices` must hold nothing of it. `scripts/verify` builds
//! `cargo build --release -p blankslate -p blankslate-helper` before `cargo test --workspace` and sets
//! `BLANKSLATE_RELEASE_CHECK=1`; then missing binaries are a failure. Outside verify the scan prints a skip.

use std::path::PathBuf;
use std::process::Command;

/// Defined by core only under `test-devices` (`discover::TEST_DEVICES_MARKER`).
const MARKER: &[u8] = b"BLANKSLATE_TEST_DEVICES_BUILD";
/// The direct helper spawn's variable, which exists only under `test-devices` (`spawn.rs` `launch_plan`).
const DIRECT_SPAWN: &[u8] = b"BLANKSLATE_HELPER";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn release_binaries() -> Option<Vec<PathBuf>> {
    // target/<profile>/deps/release_build-<hash>: the release profile dir is a sibling of the profile dir.
    let exe = std::env::current_exe().unwrap();
    let target = exe.parent()?.parent()?.parent()?;
    let dir = target.join("release");
    let bins: Vec<PathBuf> = ["blankslate", "blankslate-helper"]
        .iter()
        .map(|b| dir.join(b))
        .collect();
    if bins.iter().all(|b| b.exists()) {
        return Some(bins);
    }
    assert!(
        std::env::var_os("BLANKSLATE_RELEASE_CHECK").is_none(),
        "verify's release build is missing: {bins:?}"
    );
    eprintln!(
        "skipped: no release binaries in {} (scripts/verify builds them)",
        dir.display()
    );
    None
}

#[test]
fn the_scan_finds_the_marker_where_it_is() {
    let mut buf = vec![0u8; 100];
    buf.extend_from_slice(MARKER);
    buf.extend_from_slice(b"tail");
    assert!(contains(&buf, MARKER));
    assert!(!contains(&buf[..110], MARKER));
    assert!(!contains(b"", MARKER));
}

#[test]
fn the_release_binaries_hold_no_test_devices_marker_or_direct_spawn() {
    let Some(bins) = release_binaries() else { return };
    for bin in bins {
        let data = std::fs::read(&bin).unwrap();
        assert!(
            !contains(&data, MARKER),
            "{} holds the test-devices marker",
            bin.display()
        );
        assert!(
            !contains(&data, DIRECT_SPAWN),
            "{} holds the direct helper spawn",
            bin.display()
        );
    }
}

#[test]
fn the_default_build_has_test_devices_off() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "tree",
            "-p",
            "blankslate",
            "-p",
            "blankslate-helper",
            "-e",
            "features",
            "--offline",
            "--locked",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(
        tree.contains("blankslate-core"),
        "unexpected cargo tree output:\n{tree}"
    );
    let on: Vec<&str> = tree
        .lines()
        .filter(|l| l.contains("feature \"test-devices\""))
        .collect();
    assert!(on.is_empty(), "test-devices is on in the default build: {on:?}");
}
