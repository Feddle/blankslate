# Plan: M2 D1 — run driver into `blankslate-core` (bead bs-jhxy; flow bs-4il9)

Feature: `Session` / `run_batch` / `Sink` in `crates/core/src/run/`, per-job cancel, confirm checks and shared texts in
core; the CLI renders the driver's events with byte-identical output (PRD §5.3, §5.4, §7, §8; requirements story 6).

The design is `plans/m2-desktop-app/implementation-plan.md` § D1 and is not restated. This file records what that
design leaves open, the decisions made here, and the Progress checklist. Main is `d3f78c0`. No new dependencies
(`ctrlc` stays in the CLI).

## Decisions

1. **`Final` carries a `Cause`, not an `Exit`.** The CLI's `run_exit` needs to tell "refused by the gate/helper",
   "discovery error" (`SnapshotFailed`, helper `Error`, spawn failure), "not authorised" and "plain failure", and
   `Outcome` alone cannot (`SnapshotFailed` and `NoSuchDevice` are both `RefusedByHelper`). So
   `Final { outcome, reason, cause: Cause }` with `Cause::{Ok, Refused, Discovery, NotAuthorised, Failed}` (renderer
   neutral; the app can use `NotAuthorised` for its own message). `run_exit(&BatchEnd) -> Exit` in the CLI maps it with
   today's rule (discovery beats all; 3 only if every job is `Refused`; any non-Ok is 1). `final_of` / `final_of_refusal`
   move to core.
2. **Warnings and chrome become events.** Everything `Env::warn`/`Env::chrome` prints inside the run today is a
   `RunEvent` so `CliSink` can reproduce the same stream (stdout vs stderr, `--json` rerouting):
   `Notice(String)` (was `warn`, e.g. "the helper reported: ..", "could not write <history>: ..");
   `Refused { job_id, tag, refusal, reason }`; `Countdown { seconds_left }`; `GraceCancelled`; `Started`;
   `Progress { job_id, phase, done, total, speed, eta }`; `Finished { job_id, fin, report }`;
   `CancelRequested { count }` (count 1 = "Cancelling every job...", >1 = "Still waiting..."); `JobCancelRequested { job_id }`.
   `CliSink` owns the per-job line state, redraw throttling and `mono_ms` use (same `Clock`), so the number and order
   of `mono_ms` / `unix_secs` / `sleep` calls stay as today (`FakeClock` in the tests is call-counting).
3. **Open failures.** `Session::open` returns `OpenError::{NotAuthorised, Discovery(String), Cancelled(&'static str),
   Closed...}` (cancel checked before spawn and while waiting for Ready, with today's reason strings). Because a failed
   open happens before `run_batch`, core also exports `fail_batch(batch, &OpenError, &mut RunCtx) -> BatchEnd`, which
   settles every job (events + history) exactly as `session()` did, so the CLI and app record the same lines.
4. **`BatchEnd`** = `{ jobs: Vec<JobEnd{job_id, fin, report, started, ended}>, broke: Option<Broke> }` (the CLI summary
   needs the seconds, and `--json` needs reports). Order = plan order.
5. **Whole-batch cancel in grace/plan ends the session** (today sends `Bye`). `Session` gets a `closed` flag; a later
   `run_batch` on it returns a `Broke::SessionEnded` batch. H2 (bs-5uxc) decides if the helper can instead return to
   Idle without Bye; D1 must not change the wire sequence the CLI tests pin. Noted for H2/A1 in the bead report.
6. **Per-job cancel.** `CancelToken` becomes `Arc<Inner { count: AtomicUsize, jobs: Mutex<Vec<JobId>> }>`;
   `trip()`/`count()`/`is_set()` unchanged, plus `cancel_job(id)` and `take_jobs() -> Vec<JobId>`. The driver drains the
   queue every tick (after Plan, in grace, in `wipe_loop`). Ids unknown or already finished are dropped. In grace the
   job is settled `Cancelled` ("cancelled in the grace period"), remembered, and `Cancel(Job(id))` is sent right after
   `Start`; the helper's later `Finished`/nothing for it is ignored (`settle` is idempotent). Mid-wipe: one
   `Cancel(Job(id))` per id, never repeated. If every pending job is cancelled in grace, it is a whole-batch grace
   cancel (decision 5). `token.trip()` still means all jobs; `CancelRequested` fires only for it.
7. **`METHOD_HELP` becomes `method_help() -> String`** in core `run::texts`, built from `FLASH_NOTE` and the five
   one-line method texts (`texts::method_line(Method)`); output must equal today's string byte for byte (tested against
   the old literal). `main.rs` already builds `after_help` with `format!`.
8. **CLI keeps its public paths** so `crates/cli/tests/*` compile with no edit beyond the support harness:
   `blankslate::{cancel::CancelToken, link::{HelperLink, Recv, Threaded}, wipe::{Env, Clock, SystemClock, run, Args,
   Format}}` become re-exports of core types; `Env` keeps its fields. `CancelToken::install` (needs `ctrlc`) becomes
   `cancel::install(&CancelToken)` in the CLI; `main.rs` is its only caller.
9. **Test harness.** `ScriptLink`, `FakeClock`, `B`, `report`, `Recv2` move to `crates/core/tests/common/script.rs`.
   `crates/cli/tests/support/harness.rs` includes it with `#[path]` and keeps `Case`, `Args`, `FixturePlatform`; no
   `wipe.rs` test or snapshot is touched. If any expected output must change, that is a finding: stop, do not edit.

## Amendments after plan review (bs-tckm; these override the Decisions above where they differ)

1. **Ends.** `BatchEnd { jobs: Vec<JobEnd>, end: End }`, `End::{Summary, Aborted(Cause)}`. `Summary` = the CLI prints the
   summary and exits `run_exit(jobs)` (cancel paths, all-refused, helper-broke, normal finish). `Aborted(cause)` = no
   summary, exit from the cause: `Discovery` -> 5, `NotAuthorised` -> 4 (the review said 5; `exit.rs` says 4),
   `Failed` -> 1 (abort before Start). `Broke` is dropped. Abort paths leave the `Session` ended with no `Bye`, so
   `close()` sends nothing; `Session` states are `Ready`, `Broken` (helper died mid-wipe: `close()` still sends the
   `Bye` today's CLI sends), `Ended { bye_sent }`. A cancel before Start sends its `Bye` at once and ends the Session.
   All-refused leaves it `Ready` (one `Bye`, from `close()`). Pinned by wipe.rs tests:
   `every_helper_outcome_prints_records_and_exits_as_specified`, `a_helper_that_cannot_be_authorised_is_exit_4_and_recorded_failed`,
   `a_helper_that_dies_mid_wipe_fails_every_open_job_with_exit_1`, `ctrl_c_while_waiting_for_ready_cancels_without_a_plan`,
   `ctrl_c_while_waiting_for_accepted_starts_no_write`, `ctrl_c_in_the_grace_period_starts_no_write`,
   `ctrl_c_mid_wipe_cancels_every_job_and_waits_for_them`, `human_summary_for_a_mixed_run`.
2. **Grace-time job cancel does not settle early.** The helper rejects `Cancel` in Planned, so the driver records the
   request, sends `Cancel(Job)` right after `Start`, and the job's history line comes from the helper's
   `Finished{Cancelled, report}` (real bytes). The sink gets `JobCancelRequested` at once. Fallback "cancelled in the
   grace period" (0 bytes) applies only if the helper closes or errors before answering, or if every pending job was
   cancelled in grace (then it is a whole-batch grace cancel and nothing was started). `run.rs` has a scenario where a
   grace-cancelled job reports bytes.
3. **`RunEvent::Tick`** on every `Recv::Timeout` in the wipe loop (sink: `draw(false)`), and **`GraceOver`** after the
   last countdown second (sink: erases the countdown line when tty or json), before `unix_secs` and `Start`.
4. **Orders (driver constraints):** `settle` = `unix_secs`, history write (its `Notice("could not write ..")`),
   `Finished`, in that order. `Refused` event before its settle. Spawn failure: settle pending, then `Notice`.
   `abort`: `Notice`, then settle pending. Broke in the wipe loop: `Notice`, then settle pending. Cancel while waiting
   for Ready: `Bye`, settle with "cancelled before the helper was ready", no notice. `OpenError` has separate variants:
   `Cancelled(reason)`, `Spawn(msg)` (settle, then notice), `Helper { cause, message }` (notice, then settle).
   `fail_batch` calls `unix_secs` once at its start, as `session()` did.
5. **Queue hygiene.** `run_batch` clears the job-cancel queue at entry and at every exit. The whole-batch count is
   not reset: a tripped token stays tripped, so a front end uses a fresh token per batch. Test: a late `cancel_job(3)`
   from batch 1 does not touch batch 2.
6. **H2 hand-off** posted as a comment on bs-5uxc: the helper must accept `Cancel(All)` (or a Bye-less return to Idle)
   in Planned. Until then a whole-batch grace cancel ends the Session (`End::Summary`, Session `Ended`), and A1 must
   open a new Session for the next batch; once H2 lands, A1 keeps the Session. The CLI wire sequence is unchanged.
7. (a) `Broke` removed (see 1). (b) `RunCtx.history: HistoryCfg { path, hostname, app_version }`, the CLI passes its own
   `CARGO_PKG_VERSION`. (c) Only `crates/cli/tests/support/harness.rs` is touched in the tests dir (imports and the
   `#[path]` include); `git diff d3f78c0 -- crates/cli/tests` must show nothing else.
- Also: `reason_text`, `block_text`, `connection`, `virtual_name` and `holder_name` move from `cli/src/list.rs` into
  `core::run::texts` (the core's refusal reasons use them; the app shows the same words); the CLI re-exports them.
- `wipe::run` still owns `Session::open`/`run_batch`/`close` because the tests call `wipe::run(&mut Env, &Args)`;
  `main` only builds the `Env`, as now.

## Files

- new: `crates/core/src/run/{mod,link,cancel,clock,texts}.rs`, `crates/core/src/confirm.rs`,
  `crates/core/tests/run.rs`, `crates/core/tests/common/script.rs`.
- edited: `crates/core/src/lib.rs`, `crates/cli/src/{wipe,main,lib,link,cancel,confirm}.rs`,
  `crates/cli/tests/support/harness.rs` (imports only).
- `confirm.rs` in the CLI keeps `Target` re-export and any prompt text; `suffix`, `check_answer`, `check_large_answer`,
  `check_flags` (+ their unit tests) move to core.

## Risks

- Byte-identical output: the interleaving of stdout/stderr and the redraw cursor codes. Mitigation: move code in small
  steps, run the 30 wipe tests and snapshots after each; `CliSink` is a transliteration of `Run`/`State`/`draw`.
- Clock call counts (`FakeClock` is deterministic on them): keep `unix_secs` calls in the driver at the same points
  (start, begun, per-settle) and `mono_ms` only in `CliSink`.
- `Session::open` ordering vs today's `session()` (cancel check, spawn, Hello, Ready): reproduce exactly.
- Invariants: no `/dev` access, no `cfg(target_os)`, no new deps; `Threaded` only wraps `HelperConn`.

## Tests

- `crates/cli/tests/` unchanged (30 wipe tests, snapshots, spawn, loop suite under verify).
- `crates/core/tests/run.rs` (scripted link): cancel one job in grace while others complete; cancel one mid-wipe while
  others complete (exactly one `Cancel(Job)` sent); helper `Error` mid-batch and `Closed`; `NotAuthorised` at open
  (plus `fail_batch` records history); history lines for every job including `RefusedByHelper`; two `run_batch` calls
  on one `Session` against a script answering both; `method_help()` equals the old text; unit tests for the moved
  confirm functions and `CancelToken` queue.
- Done: `scripts/verify` green (run detached, read from its log), report result, wall time and load average.

## Progress

- [x] Move `confirm` checks to `core::confirm`; CLI re-uses them
- [x] `core::run::{link,cancel,clock}` moved; CLI re-exports; `CancelToken` job queue + unit tests
- [x] `core::run::texts` (`FLASH_NOTE`, method lines, `method_help`); CLI uses them
- [x] `core::run` driver: `Session::open/run_batch/close`, `RunCtx`, `Sink`, `RunEvent`, `Final/Cause`, `BatchEnd`,
      `fail_batch`, `write_history`
- [x] `CliSink` + `run_exit`; `wipe.rs` reduced to args, resolution, prompts, rendering; `main.rs` opens/runs/closes
- [x] Test harness moved to `core/tests/common/script.rs`; CLI harness includes it
- [ ] `core/tests/run.rs` scenarios (list above)
- [ ] `scripts/verify` green; diff shows no edited expected output in `crates/cli/tests/`
- [ ] Rebase onto origin/main, push (landing, per the flow's later steps)
