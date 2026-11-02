# bs-ypju — The driver keeps the Session after a whole-batch grace-period cancel (PRD §3.1; M2 story 2)

Design: `plans/m2-desktop-app/implementation-plan.md`, H2 and D1. This file records only what they leave open.

## Problem

`Session::drive` (`crates/core/src/run/mod.rs`) calls `self.bye()` when `b.grace()` returns true (token tripped, or every
pending job cancelled one by one). The session ends, so the next batch in the app runs pkexec again. Since H2 (bs-5uxc)
the helper accepts `Cancel(All)` in `Planned`, answers `Finished(cancelled)` per accepted job and returns to `Idle`.

## Decisions

1. **Opt-in, so the CLI wire does not change.** The CLI tests (`crates/cli/tests/wipe.rs`
   `ctrl_c_in_the_grace_period_starts_no_write`: `["hello","plan","bye"]`) and its scripted helper must stay as they
   are. `Session` gets a private `reusable: bool` (default false) and a builder `Session::reusable(self) -> Self`.
   - not reusable (CLI, today's behaviour): grace cancel sends `Bye`, state `Ended`, as now.
   - reusable (the app, A1): grace cancel sends `Cancel(All)`, drains `Finished`, state stays `Ready`.
   No `RunCtx` field, so no construction site in the CLI or its tests is edited. The CLI never calls `reusable()` and
   still ends with `Bye` from `close()`.
2. **Drain.** New `Session::cancel_planned(&mut self, b)`: send `Cancel(All)`, then `recv(TICK)` until no slot is
   pending. `Finished` settles the slot with `Final::cancelled("cancelled in the grace period")` (the helper's report
   is dropped: nothing was written; history keeps today's text and `bytes_written` 0). `Refused`/`Accepted`/other
   messages are ignored. `Timeout` loops (as `wipe_loop` does).
3. **Failures while draining.** `Closed`, `Failed(_)` or `Error`: the jobs were cancelled and never wrote, so
   `settle_pending(cancelled)`, a notice, and state `Broken` (a later `run_batch` fails without touching the helper).
   `End::Summary` either way, as today.
4. **Events unchanged.** `GraceCancelled` is emitted by `grace_cancelled()` already; the drain emits only the
   `Finished` events `settle` emits. No new `RunEvent`.
5. **Send failure of `Cancel(All)`** is treated like a dead link: same as 3.
6. The pre-plan cancel in `await_plan` (`cancelled before the wipe started`) is a different path (helper is `Planned`
   but jobs may still be unanswered); left as is (`bye`). Out of scope; noted for A1 if the app needs it.

## Files

- `crates/core/src/run/mod.rs`: `reusable` field, builder, `cancel_planned`, the branch in `drive`; doc comments on
  `Session`/`run_batch` updated.
- `crates/core/tests/run.rs`: tests below. No CLI test or golden edited.
- `crates/core/tests/common/script.rs`: if needed, make the scripted helper finish accepted jobs on `Cancel(All)`
  before `Start` (today only `B::Hang` jobs finish, and only if running). Check CLI tests stay green: they never send
  a `Cancel` before `Start`.

## Tests (`crates/core/tests/run.rs`)

- Rewrite `every_job_cancelled_in_the_grace_period_is_a_whole_batch_cancel_that_ends_the_session` into two:
  - non-reusable: unchanged expectation, `["hello","plan","bye"]`, later batch fails, one Bye (guards the CLI).
  - reusable: `["hello","plan","cancel(all)"]`, both jobs `Cancelled` with the grace reason, history `bytes_written`
    0, `Finished` events, a second `run_batch` on the same session completes (`start` sent), one `bye` from `close`.
- Reusable, token tripped in grace (`cancelling_everything...` variant): same sequence.
- Reusable, helper dies after `Cancel(All)`: jobs cancelled, state broken, next batch `Aborted(Failed)`.
- CLI check: `cargo test -p blankslate` unchanged and green.

## Risks

- Scripted helper behaviour for `Cancel(All)` pre-`Start` must match the real helper (`Finished(cancelled)` per
  accepted job, none for refused). Cover with one binary-level case if `crates/core/tests` already has the real-helper
  two-batch test from H2; otherwise the helper's own session tests (bs-5uxc) are the evidence.

## Progress

- [x] `Session::reusable` + field; non-reusable path unchanged
- [x] `cancel_planned` drain and its failure handling; branch in `drive`
- [x] Scripted helper answers `Cancel(All)` in Planned (if needed)
- [x] Tests: non-reusable guard, reusable cancel + second batch, token variant, helper dies
- [ ] `scripts/verify` green (detached, logged); CLI tests untouched
