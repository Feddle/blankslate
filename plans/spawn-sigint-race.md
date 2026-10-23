# bs-10bq: spawn.rs SIGINT test race that can hang verify

Bug: `helper_pid()` in `crates/cli/tests/spawn.rs` returns the first `fake-helper` child of the test process, which can
be a sibling test's helper (the three tests are threads of one process). `kill -INT` then fails, the `assert!` panics
in the killer thread before `t.trip()`, and `run()` waits forever. No PRD section changes; this is test and verify
plumbing only (PRD §11). No new dependencies.

## Decisions

1. **Own helper.** `helper_pid(script: &Path)` scans `/proc/<pid>/environ` of our child `fake-helper` processes and
   matches `FAKE_HELPER_SCRIPT=<script>` exactly (the wrapper `helper.sh` sets it and `exec`s the fake helper, so the
   variable is in its environ). `scripted()` already makes a per-test dir (`bs-fake-<name>-<pid>`), so the script path is
   unique per test. The test passes `helper.parent()/script.json`. Keeps the parent-pid check.
2. **Never hang on a failed kill.** The killer thread does its work in a closure returning `Result<(), String>` (no
   panics, no unwraps) and calls `t.trip()` unconditionally afterwards. The test joins the thread after `run()` and
   asserts on the result, so a failure fails the test instead of hanging. `helper_pid` returns `Option<String>`
   (None after its 5 s search) rather than panicking.
3. **Timeout on the unit-test stage.** In `scripts/verify`, `timeout 1800` before the `cargo test --workspace`, and the
   two `--features test-devices` test runs, with a comment like the loop suite's. Clippy and build are not wrapped.

## Test

- Run `cargo test -p blankslate --features test-devices --test spawn` 50 times in a loop at default threads: no hang,
  no failure (each run under `timeout 120`).
- `scripts/verify` green; report wall time.

## Progress

- [ ] `helper_pid` matches this test's script in `/proc/<pid>/environ`
- [ ] Killer thread always trips the token and reports its failure through `join`
- [ ] `timeout` around the unit-test stages in `scripts/verify`
- [ ] 50-run loop of spawn.rs clean
- [ ] `scripts/verify` green
