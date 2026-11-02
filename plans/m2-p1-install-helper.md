# M2 P1 — install-helper and the release recipe (bead bs-t70y)

Feature: `scripts/host/install-helper` (install, uninstall, check) and the README's release recipe.
Design: `plans/m2-desktop-app/implementation-plan.md` section "P1" (PRD §3.1, §10, §12 M2; story 9). Not restated here.
Dependencies: none. No code in crates other than one new test file.

## Decisions the design leaves open

- **Order in `install`:** argument check, then the marker scan, then the root check, then any copy. The scan comes
  before the root check so the refusal of a test-devices binary is testable without root, and nothing is copied
  before either check passes.
- **Scan:** `grep -qaF` for each of `BLANKSLATE_TEST_DEVICES_BUILD` and `BLANKSLATE_HELPER` (the same two strings as
  `release_build.rs`). The script holds these strings itself; it is a script, not a scanned binary. A hit exits 1
  and names the marker. A missing or unreadable file exits 2.
- **Exit codes:** 0 ok, 1 refused (marker, or not root), 2 usage error.
- **Paths:** fixed (`/usr/libexec/blankslate/blankslate-helper`, `/usr/share/polkit-1/actions/org.blankslate.wipe.policy`),
  no prefix or override variable, so a typo cannot install elsewhere. The policy source is found relative to the
  script (`../../packaging/polkit/`), so the script works from any cwd. `install -D` creates `/usr/libexec/blankslate`
  (0755 root:root).
- **Output:** both installed paths and `sha256sum` of the installed helper, so the operator compares it with the
  hash the mayor names at X.
- **uninstall:** root required; `rm -f` both files, then `rmdir` the directory if empty (ignore failure). Idempotent.
- **Tests (`crates/cli/tests/install_helper.rs`)** run the script with `bash`, located through `CARGO_MANIFEST_DIR`
  at run time:
  - `check` on a synthetic file holding each marker (two cases): exit 1, stderr names the marker;
  - `check` on a clean synthetic file: exit 0;
  - `check` on the real release helper (`target/release/blankslate-helper`, found as `release_build.rs` finds it):
    exit 0. Skipped with a printed note when absent; a failure when `BLANKSLATE_RELEASE_CHECK=1`;
  - `install` as non-root (skipped if the test runs as root) with a marker file: exit 1 naming the marker; with a
    clean file: exit 1 naming root; neither touches the fixed paths (assert they are unchanged/absent as before);
  - no argument / unknown subcommand: exit 2.
  No test runs `install` or `uninstall` as root. No `/dev/*`, pkexec or sudo.
- **README "Real-device run"** section in `scripts/host/README.md`: the four steps of the design, the binary
  locations through `scripts/target-dir resolve` (`$T/release/blankslate`, `blankslate-helper`, `blankslate-app`),
  `sudo scripts/host/install-helper install "$T/release/blankslate-helper"`, `check` before it, `uninstall`, and the
  sha256 comparison. The existing loop-test section is untouched (the operator's).

## Risks

- `scripts/host/` is the operator's: add files only, do not edit `blankslate-loop` or the sudoers file.
- The release app build may need `app/dist` first: step 1 of the recipe covers it. The recipe is checked by running
  its commands 1 and 2 (and 3 if time allows) in this worktree; install is never run (no root).
- The executable bit must be committed (`git update-index --chmod=+x` if needed).

## Verification

`scripts/host/install-helper check <release helper>`, the new test, then `scripts/verify` run detached, read from its
log; report result, wall time and load average.

## Progress

- [ ] `scripts/host/install-helper` with install, uninstall, check; executable bit committed
- [ ] `crates/cli/tests/install_helper.rs`
- [ ] README "Real-device run" section; recipe commands run in the worktree
- [ ] `scripts/verify` green
- [ ] rebase onto origin/main, push to main
