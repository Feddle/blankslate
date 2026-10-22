//! `test-devices` makes loop devices from the test wrapper look like USB sticks (PRD §11: it never ships). It must be
//! off by default, defined only by the crates that need it, and never turned on by the desktop app or a release path.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (CLAUDE.md).
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR")).join("../..")
}

fn manifests() -> Vec<PathBuf> {
    let root = root();
    let mut out = vec![root.join("Cargo.toml"), root.join("app/src-tauri/Cargo.toml")];
    for entry in std::fs::read_dir(root.join("crates")).expect("crates/") {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        if manifest.exists() {
            out.push(manifest);
        }
    }
    out
}

fn mentions(manifest: &Path) -> Vec<String> {
    std::fs::read_to_string(manifest)
        .unwrap_or_else(|e| panic!("{}: {e}", manifest.display()))
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && l.contains("test-devices"))
        .map(str::to_string)
        .collect()
}

#[test]
fn test_devices_is_in_no_default_feature_set() {
    for manifest in manifests() {
        let text = std::fs::read_to_string(&manifest).unwrap();
        let mut in_features = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_features = line == "[features]";
            }
            if in_features && line.starts_with("default") {
                assert!(!line.contains("test-devices"), "{}: {line}", manifest.display());
            }
        }
    }
}

#[test]
fn only_the_crates_that_define_it_mention_it_and_the_app_never_does() {
    let root = root();
    let allowed = [
        "crates/core/Cargo.toml",
        "crates/cli/Cargo.toml",
        "crates/helper/Cargo.toml",
    ];
    for manifest in manifests() {
        let rel = manifest
            .strip_prefix(root.join("crates/.."))
            .unwrap_or(&manifest)
            .to_path_buf();
        let rel = rel.to_string_lossy().replace('\\', "/");
        let lines = mentions(&manifest);
        if lines.is_empty() {
            continue;
        }
        assert!(
            allowed.iter().any(|a| rel.ends_with(a)),
            "{rel} mentions test-devices: {lines:?}"
        );
        // Each mention is the feature's own definition, never a dependency's `features = [..]` list.
        for l in lines {
            assert!(
                l.starts_with("test-devices") && !l.contains("features"),
                "{rel}: unexpected mention {l:?}"
            );
        }
    }
}

#[test]
fn no_release_path_turns_it_on() {
    let root = root();
    for rel in [
        "scripts/release",
        ".github/workflows/release.yml",
        "app/src-tauri/tauri.conf.json",
    ] {
        let path = root.join(rel);
        if let Ok(text) = std::fs::read_to_string(&path) {
            assert!(!text.contains("test-devices"), "{rel} enables test-devices");
        }
    }
}
