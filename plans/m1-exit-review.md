# Plan: M1 exit review on loop devices (bs-dbh)

Work bead: bs-dbh (X in `plans/m1-safe-cli-wipes/implementation-plan.md`, section "X. Exit review"). That section is
the design; this file records only what it leaves open, the decisions, and the Progress checklist. Spec: PRD §12 row
M1, §5.1, §11; requirements stories 1-9. No code is written: the output is the review in bead notes, any `-l m2`
findings, and the PRD §12 mark if nothing new misses.

## Decisions

- **Evidence is run, not recalled.** Every pass/miss cites a test name, a commit or captured command output. Outputs
  go to the scratchpad and the relevant lines are pasted into the notes.
- **Tooling:** `export CARGO_TARGET_DIR=$(scripts/target-dir resolve)`; a debug build with
  `cargo build -p blankslate -p blankslate-helper --features blankslate/test-devices,blankslate-helper/test-devices`
  (check the exact feature spelling against `scripts/verify`) for the test-build runs; loops only from
  `sudo -n /usr/local/sbin/blankslate-loop attach|detach|list`, always detached afterwards (a trap).
- **Load:** print `/proc/loadavg` beside every throughput, RSS or timing figure; re-measure when 1-minute load < 6, or
  say plainly it never was.
- **Interactive vs scripted:** wipes run non-interactively (`--yes --confirm <suffix>`). The grace period is 5 s.
- **Stale fingerprint run:** `loop_devices.rs` already covers it in-process; the exit run does it by hand with the
  CLI: start `wipe`, detach and re-attach within the grace period (same `/dev/loopN` if the kernel gives it back; if
  not, record that and cite the suite test). It must exit 3 or 1 with the helper's refusal in `history`.
- **Detach mid-wipe (story 9, third bullet):** run it by hand and in the suite. Per the mayor's note, on loops the
  victim ends `completed` (`losetup -d` on an open loop only sets autoclear), so `Removed` is proven only by the
  helper's `MemDevice` engine tests (`crates/helper/tests/engine.rs`). Judge it honestly in the review: the PRD §12 M1
  exit criterion names only parallel loop wipes, every refusal by a fixture and the stale-fingerprint refusal, so
  `Removed` is not an exit criterion, but story 9's bullet is a **partial miss on real devices**. Decide pass/miss
  there; do not hide it. Whether the real-device proof moves to M2's real-stick run is stated in the review and filed
  as an `m2` bead if it does (a stick can be physically pulled).
- **Release build:** `target/release/blankslate wipe --dry-run <wrapper loop>` must be refused (the loop is not a
  USB stick without `test-devices`) and `spawn_helper` must name `pkexec` (cite the unit test and the string in the
  binary). `--dry-run` only; never run the release helper.
- **Measurements:** per-loop throughput of `zero` in the parallel run against `dd bs=4M oflag=direct` to a spare
  loop; helper RSS per active device from `/proc/<helper pid>/status` (VmHWM) sampled during 1 and 4 devices, with
  the 16 MiB budget stated against the per-device figure.
- **Known M1 limit (mayor comment on bs-dbh):** AppImage on a FUSE mount, PRD §5.1.4 rule on the helper side, is
  bs-jbsa (m2). Listed as a known limit, not a new miss.
- **verify's hang on bs-10bq** is recorded as fixed (5bf06d4 / bbef32f), with verify's wall time from this run.
- **PRD §12 mark:** only if no story misses and nothing new misses. The story 9 detach decision is made first; a
  miss that the operator has already accepted into M2 is listed, not hidden. If anything blocks, §12 is not edited.
- **Files touched:** `blankslate_prd.md` (§12 M1 row) and `README.md` (status line) only if the mark is made.
  Findings and the review live in the bead notes (`gc bd update bs-dbh --notes`).

## The §5.1 table

Built from `fixtures/snapshots/*.json`, `crates/core/tests/{fixtures,verdict,property}.rs` and the helper's
`gate.rs` tests: for each of rules 1-7 the triggering fixture (or loop-suite test for rule 7), its near miss, and the
test that asserts both. A rule with no near miss or no trigger is a finding.

## Progress

- [x] Build the test-device debug binaries and the release binaries; note commit and load
- [x] Run list --all, show, --json on this machine (vda protected, snap loops refused, wrapper loops wipeable)
- [x] Dry run of a wipe on a wrapper loop
- [x] 4 loops wiped in parallel, zero with full verify; capture output, throughput and helper RSS
- [x] random with sampled verify on one loop
- [x] Stale fingerprint by detach/re-attach in the grace period: refused
- [x] Detach mid-wipe: record the outcome and make the story 9 judgement
- [x] `blankslate history` shows the jobs
- [x] Release build: `wipe --dry-run` against a wrapper loop refused; spawn uses pkexec
- [x] dd comparison and RSS figures recorded with load averages
- [x] Stories 1-9 reviewed item by item with evidence
- [x] §5.1 refusal table with fixture and near miss for every rule
- [x] File `-l m2` findings and name them; no loops left attached (`blankslate-loop list` empty)
- [x] Review written to bead notes of bs-dbh
- [x] M1 NOT marked in PRD §12: bs-hxww is a new miss (same-size serial-less swap undetected); filed m2
- [x] `scripts/verify` green (619 s wall, load 9-20), rebase; the land step pushes
