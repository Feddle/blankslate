//! `test-devices` makes loop devices from the test wrapper look like USB sticks (PRD §11: it never ships). It must be
//! off by default, defined only by the crates that need it, and never turned on by the desktop app or a release path.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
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
        // Each mention is the feature's own definition, never a dependency's `features = [..]` list. The CLI's
        // `fake-helper` test binary may also name it in its `required-features`, so it is not built without it.
        for l in lines {
            let definition = l.starts_with("test-devices") && !l.contains("features");
            let bin_gate = rel.ends_with("crates/cli/Cargo.toml") && l.starts_with("required-features");
            assert!(definition || bin_gate, "{rel}: unexpected mention {l:?}");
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

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// PRD §11: a release helper is started only through pkexec. The direct spawn (`$BLANKSLATE_HELPER`) must sit under
/// `cfg(feature = "test-devices")`, and tests may name it. `cargo test --workspace` (default features) runs this
/// scan and `launch_plan_is_pkexec_without_test_devices`; the `--features test-devices` pass runs the direct-path test.
#[test]
fn the_direct_helper_spawn_exists_only_under_test_devices() {
    let root = root();
    let mut files = Vec::new();
    rust_sources(&root.join("crates"), &mut files);
    rust_sources(&root.join("app/src-tauri/src"), &mut files);
    for file in files {
        let rel = file.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        // This scan names the variable itself.
        if rel.ends_with("tests/feature_guard.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !line.contains("BLANKSLATE_HELPER") || line.trim_start().starts_with("//") {
                continue;
            }
            // In a test file, or within a dozen lines after a test-devices cfg attribute.
            let guarded = rel.contains("/tests/")
                || lines[..i]
                    .iter()
                    .rev()
                    .take(12)
                    .any(|l| l.contains(r#"feature = "test-devices""#) && !l.contains("not("));
            assert!(
                guarded,
                "{rel}:{}: BLANKSLATE_HELPER outside cfg(feature = \"test-devices\")",
                i + 1
            );
        }
    }
}

#[test]
fn the_polkit_reference_file_names_the_action_and_the_install_path() {
    let text = std::fs::read_to_string(root().join("packaging/polkit/org.blankslate.wipe.policy")).unwrap();
    assert!(text.contains(r#"<action id="org.blankslate.wipe">"#));
    assert!(text.contains(&format!(
        r#"<annotate key="org.freedesktop.policykit.exec.path">{}</annotate>"#,
        blankslate_core::platform::HELPER_INSTALL_PATH
    )));
    for default in ["allow_any", "allow_inactive", "allow_active"] {
        assert!(
            text.contains(&format!("<{default}>auth_admin_keep</{default}>")),
            "{default}"
        );
    }
}

/// docs/invariants.md 1: the loop-device suite is the one test file that opens a device; no other test line names a
/// `/dev/` path together with an open call.
#[test]
fn only_the_loop_suite_opens_a_dev_path_in_a_test() {
    let root = root();
    let mut files = Vec::new();
    rust_sources(&root.join("crates"), &mut files);
    for file in files {
        let rel = file.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if !rel.contains("/tests/") || rel.ends_with("tests/loop_devices.rs") || rel.ends_with("tests/feature_guard.rs")
        {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for (i, line) in text.lines().enumerate() {
            let opens = ["File::open", "File::create", "OpenOptions", "fs::read(", "fs::write("]
                .iter()
                .any(|o| line.contains(o));
            assert!(
                !(opens && line.contains("/dev/")),
                "{rel}:{}: opens a /dev/ path; only crates/cli/tests/loop_devices.rs may open a device",
                i + 1
            );
        }
    }
}
