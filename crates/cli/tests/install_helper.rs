//! `scripts/host/install-helper` (PRD §3.1, §10): `check` refuses a test-devices helper and accepts a release one;
//! `install` refuses a test-devices binary, and refuses without root, before it copies anything. No test runs
//! `install` or `uninstall` as root.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const MARKER: &str = "BLANKSLATE_TEST_DEVICES_BUILD";
const DIRECT_SPAWN: &str = "BLANKSLATE_HELPER";
const HELPER_DEST: &str = blankslate_core::platform::HELPER_INSTALL_PATH;

fn script() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../scripts/host/install-helper")
}

fn run(args: &[&Path]) -> Output {
    Command::new("bash").arg(script()).args(args).output().unwrap()
}

/// A fresh scratch dir under the system temp dir, removed on drop (no tempfile dependency).
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bs-install-helper-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A fake binary: padding, then `content`, then padding.
fn fake(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    let mut bytes = vec![0u8; 4096];
    bytes.extend_from_slice(content.as_bytes());
    bytes.extend_from_slice(&[0u8; 4096]);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn is_root() -> bool {
    let out = Command::new("id").arg("-u").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim() == "0"
}

/// The release helper, found as `release_build.rs` finds it; None (skipped) when it is not built.
fn release_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().unwrap();
    let helper = exe.parent()?.parent()?.parent()?.join("release/blankslate-helper");
    if helper.exists() {
        return Some(helper);
    }
    assert!(
        std::env::var_os("BLANKSLATE_RELEASE_CHECK").is_none(),
        "verify's release build is missing: {}",
        helper.display()
    );
    eprintln!(
        "skipped: no release helper at {} (scripts/verify builds it)",
        helper.display()
    );
    None
}

#[test]
fn check_refuses_each_marker_and_names_it() {
    let dir = Scratch::new();
    for marker in [MARKER, DIRECT_SPAWN] {
        let bin = fake(dir.path(), "helper", &format!("abc {marker} def"));
        let out = run(&["check".as_ref(), bin.as_ref()]);
        assert_eq!(code(&out), 1, "{marker}: {}", stderr(&out));
        assert!(stderr(&out).contains(marker), "{}", stderr(&out));
    }
}

#[test]
fn check_accepts_a_clean_file() {
    let dir = Scratch::new();
    let bin = fake(dir.path(), "helper", "nothing of interest");
    let out = run(&["check".as_ref(), bin.as_ref()]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
}

#[test]
fn check_accepts_the_release_helper() {
    let Some(helper) = release_helper() else { return };
    let out = run(&["check".as_ref(), helper.as_ref()]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
}

#[test]
fn check_with_a_missing_file_or_bad_usage_is_exit_2() {
    let dir = Scratch::new();
    let missing = dir.path().join("nope");
    assert_eq!(code(&run(&["check".as_ref(), missing.as_ref()])), 2);
    assert_eq!(code(&run(&["check".as_ref()])), 2);
    assert_eq!(code(&run(&["frobnicate".as_ref()])), 2);
    assert_eq!(code(&run(&[])), 2);
}

#[test]
fn install_refuses_a_test_devices_binary_before_the_root_check() {
    let dir = Scratch::new();
    let bin = fake(dir.path(), "helper", MARKER);
    let out = run(&["install".as_ref(), bin.as_ref()]);
    // Root or not, the scan comes first: nothing is copied.
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains(MARKER), "{}", stderr(&out));
}

#[test]
fn install_and_uninstall_refuse_without_root() {
    if is_root() {
        eprintln!("skipped: running as root, and no test installs for real");
        return;
    }
    let before = Path::new(HELPER_DEST).exists();
    let dir = Scratch::new();
    let bin = fake(dir.path(), "helper", "clean");
    let out = run(&["install".as_ref(), bin.as_ref()]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains("needs root"), "{}", stderr(&out));
    let out = run(&["uninstall".as_ref()]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains("needs root"), "{}", stderr(&out));
    assert_eq!(
        Path::new(HELPER_DEST).exists(),
        before,
        "a refused run touched {HELPER_DEST}"
    );
}

#[test]
fn the_scripts_helper_dest_is_the_path_pkexec_launches() {
    let text = std::fs::read_to_string(script()).unwrap();
    assert!(
        text.lines().any(|l| l == format!("HELPER_DEST={HELPER_DEST}")),
        "install-helper's HELPER_DEST differs from spawn.rs HELPER_INSTALL_PATH ({HELPER_DEST})"
    );
}

#[test]
fn check_refuses_the_real_test_devices_helper() {
    // The debug build holds the marker (scripts/verify builds it before this runs); a renamed marker fails here.
    let exe = std::env::current_exe().unwrap();
    let Some(helper) = exe
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("blankslate-helper"))
    else {
        return;
    };
    if !helper.exists() {
        eprintln!("skipped: no debug helper at {}", helper.display());
        return;
    }
    let data = std::fs::read(&helper).unwrap();
    if !data.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()) {
        eprintln!("skipped: {} is not a test-devices build", helper.display());
        return;
    }
    let out = run(&["check".as_ref(), helper.as_ref()]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains(MARKER), "{}", stderr(&out));
}
