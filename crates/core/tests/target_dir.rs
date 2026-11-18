//! scripts/target-dir gives every checkout its own cargo target dir and refuses one shared with another checkout
//! (bs-6ly3: a shared dir let verify test another worktree's binaries). The script runs under a temporary HOME; no cargo.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn script() -> PathBuf {
    // Read at run time: the test binary may be reused from another worktree (AGENTS.md).
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
        .join("../../scripts/target-dir")
}

/// A temporary HOME, removed when the test ends (also when it panics).
struct Home(PathBuf);

impl std::ops::Deref for Home {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_home(name: &str) -> Home {
    let home = std::env::temp_dir().join(format!("blankslate-target-dir-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    Home(home)
}

fn run(home: &Path, env_target: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = Command::new(script());
    cmd.args(args).env("HOME", home).env_remove("CARGO_TARGET_DIR");
    if let Some(dir) = env_target {
        cmd.env("CARGO_TARGET_DIR", dir);
    }
    cmd.output().expect("run scripts/target-dir")
}

fn ok(out: &Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap().trim().to_string()
}

fn fake_checkout(home: &Path, name: &str) -> PathBuf {
    let dir = home.join("checkouts").join(name);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    dir
}

#[test]
fn two_checkouts_never_share_a_dir_and_one_checkout_always_gets_the_same() {
    let home = temp_home("resolve");
    let a = fake_checkout(&home, "a/blankslate");
    let b = fake_checkout(&home, "b/blankslate");
    let dir_a = ok(&run(&home, None, &["resolve", a.to_str().unwrap()]));
    let dir_b = ok(&run(&home, None, &["resolve", b.to_str().unwrap()]));
    assert_ne!(dir_a, dir_b, "same name, different path");
    assert_eq!(dir_a, ok(&run(&home, None, &["resolve", a.to_str().unwrap()])));
    assert!(dir_a.starts_with(&format!("{}/.cache/blankslate-targets/blankslate-", home.display())));
}

#[test]
fn guard_claims_a_fresh_dir_and_refuses_another_checkouts() {
    let home = temp_home("guard");
    let a = fake_checkout(&home, "a");
    let b = fake_checkout(&home, "b");
    let dir = PathBuf::from(ok(&run(&home, None, &["resolve", a.to_str().unwrap()])));
    ok(&run(
        &home,
        None,
        &["guard", dir.to_str().unwrap(), a.to_str().unwrap()],
    ));
    ok(&run(
        &home,
        None,
        &["guard", dir.to_str().unwrap(), a.to_str().unwrap()],
    )); // idempotent
    let out = run(&home, None, &["guard", dir.to_str().unwrap(), b.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("belongs to"));
}

#[test]
fn guard_refuses_the_adhoc_shared_dir_a_dir_inside_the_checkout_and_a_non_empty_unmarked_dir() {
    let home = temp_home("refuse");
    let a = fake_checkout(&home, "a");
    let shared = home.join(".cache/blankslate-target");
    std::fs::create_dir_all(&shared).unwrap();
    let config = home.join(".cargo/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let configured = home.join("elsewhere");
    std::fs::write(&config, format!("[build]\ntarget-dir = \"{}\"\n", configured.display())).unwrap();
    let inside = a.join("target");
    let unmarked = home.join("unmarked");
    std::fs::create_dir_all(&unmarked).unwrap();
    std::fs::write(unmarked.join("stale"), "x").unwrap();
    for dir in [&shared, &configured, &inside, &unmarked] {
        let out = run(&home, None, &["guard", dir.to_str().unwrap(), a.to_str().unwrap()]);
        assert!(!out.status.success(), "{} should be refused", dir.display());
    }
}

#[test]
fn an_explicit_cargo_target_dir_is_honoured_and_guarded() {
    let home = temp_home("explicit");
    let a = fake_checkout(&home, "a");
    let mine = home.join("mine");
    assert_eq!(
        ok(&run(&home, Some(&mine), &["resolve", a.to_str().unwrap()])),
        mine.to_str().unwrap()
    );
    ok(&run(
        &home,
        Some(&mine),
        &["guard", mine.to_str().unwrap(), a.to_str().unwrap()],
    ));
    let b = fake_checkout(&home, "b");
    let out = run(
        &home,
        Some(&mine),
        &["guard", mine.to_str().unwrap(), b.to_str().unwrap()],
    );
    assert!(!out.status.success(), "a dir marked by a is not b's");
}

#[test]
fn prune_removes_only_dirs_whose_checkout_is_gone() {
    let home = temp_home("prune");
    let alive = fake_checkout(&home, "alive");
    let gone = fake_checkout(&home, "gone");
    let dir_alive = PathBuf::from(ok(&run(&home, None, &["resolve", alive.to_str().unwrap()])));
    let dir_gone = PathBuf::from(ok(&run(&home, None, &["resolve", gone.to_str().unwrap()])));
    ok(&run(
        &home,
        None,
        &["guard", dir_alive.to_str().unwrap(), alive.to_str().unwrap()],
    ));
    ok(&run(
        &home,
        None,
        &["guard", dir_gone.to_str().unwrap(), gone.to_str().unwrap()],
    ));
    let unmarked = home.join(".cache/blankslate-targets/hand-made");
    std::fs::create_dir_all(&unmarked).unwrap();
    std::fs::remove_dir_all(&gone).unwrap();

    ok(&run(&home, None, &["prune", "--dry-run"]));
    assert!(dir_gone.exists(), "a dry run removes nothing");
    ok(&run(&home, None, &["prune"]));
    assert!(!dir_gone.exists());
    assert!(dir_alive.exists());
    assert!(unmarked.exists(), "no marker, not ours to remove");
}
