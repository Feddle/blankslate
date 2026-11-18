#![allow(dead_code)]
//! Shared by the CLI tests: fixture loading and a snapshot helper pinned to this worktree.

pub mod harness;

use std::path::PathBuf;

use blankslate_core::SystemSnapshot;

pub fn manifest_dir() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
}

pub fn fixture_names() -> Vec<String> {
    let dir = manifest_dir().join("../../fixtures/snapshots");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".json").map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no fixtures in {}", dir.display());
    names
}

pub fn load(name: &str) -> SystemSnapshot {
    let path = manifest_dir().join(format!("../../fixtures/snapshots/{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Runs `f` with insta's snapshot directory bound to this worktree's `tests/snapshots`, resolved at run time.
pub fn with_snapshots<R>(f: impl FnOnce() -> R) -> R {
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path(manifest_dir().join("tests/snapshots"));
    settings.set_prepend_module_to_snapshot(false);
    settings.bind(f)
}
