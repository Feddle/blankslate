# H2 — the helper serves several batches in one session (bs-5uxc)

Feature: after a batch settles, `crates/helper/src/session.rs` goes back to `Idle` and accepts another `Plan`, so the
app authorises (pkexec) once per app session. PRD §3.1; requirements story 2; operator 2026-11-02.

The design is `plans/m2-desktop-app/implementation-plan.md`, section "H2". This file only records what that section
leaves open and the decisions made. No wire change, `Version` stays 1, no new dependencies, no protocol golden edited.

## Decisions

1. **`Done` is removed.** `settle()` (Running with nothing pending and nothing active) moves straight to `Idle`.
   "Workers joined" holds there: a worker's result is the last thing it sends, and `active` is empty only once every
   result was received. `planned` and `pending` are already empty at that point (`Start` takes `planned`), so nothing
   needs clearing there beyond the next point.
2. **`known` (every job id of the current batch) is cleared at the start of the next `Plan`, not at settle.** This keeps
   today's tolerance: a `Cancel(Job(id))` that races the batch's end finds the id still known in `Idle` and does
   nothing, instead of ending the session with a protocol error. Ids may repeat across batches because the set is reset
   by the next `Plan`. (A late cancel arriving after the next `Plan` would hit the new batch; the driver already
   guards that, see the D1 test `a_late_job_cancel_never_reaches_the_next_batch`.)
3. **`Plan` takes a fresh snapshot** (already true: `plan()` calls `platform.snapshot()`), so a device the first
   batch wiped is classified again from the system as it is then.
4. **`Plan` in `Planned` or `Running` stays `out_of_order`** and ends the session as `ProtocolError`. Nothing
   changes there.
5. **Cancel in `Idle`**: `Cancel(All)` does nothing; `Cancel(Job(id))` does nothing for an id in `known` and is a
   protocol error otherwise. Before the first `Plan` the set is empty, so `Cancel(Job)` of anything stays an error;
   `Cancel(All)` after `Hello` and before any `Plan` becomes a no-op rather than the "cancel before start" error.
   That case moves out of the out-of-order test's list.
6. **Cancel in `Planned`** (D1 review comment on bs-5uxc, 2026-11-02 21:01): accepted for `Cancel(All)`. Every
   accepted job of the batch gets `Finished` with a cancelled outcome and an untouched report (as `cancel_pending`
   does for a job cancelled before it is opened), nothing is opened, and the state returns to `Idle`. This lets the
   app keep one `Session` after the commonest cancel, a whole-batch cancel in the grace period. `Cancel(Job(id))` in
   `Planned` stays `out_of_order`: D1 sends per-job cancels only after `Start`, and one job cancelled in the grace
   period leaves a Start for the rest. This is a behaviour change of the helper, not of the wire. D1's driver still
   ends the session on a whole-batch grace cancel; changing that is A1's, which will find this ready.
7. **`Bye`** is accepted in every state after `Hello`, as now, including between batches (ends `Bye`, exit 0).
8. **Module comment:** the state line becomes
   `AwaitHello -> Idle -> Planned -> Running -> Idle ...` with "one batch at a time: `Plan` is accepted in `Idle`
   only; a settled batch returns to `Idle`".

9. **A `Plan` that accepts no job stays `Idle`** (plan review 1). The driver sends neither `Start` nor `Bye` for a batch
   the helper refused whole, so `Planned` there would make the next `Plan` an error. A `Start` after it is an error
   (`Start` in `Idle`); "plan twice" is only an error once a job was accepted.
10. **The driver change for a whole-batch grace cancel is bead bs-ypju** (plan review 3, option b), blocking A1. The
    helper side is here and tested; `drive()` is untouched, as are the CLI's tests. `Cancel(Job)` in `Planned` staying an
    error is safe: the driver sends job cancels only after `Start` (`send_job_cancels`).
11. **`Cancel(All)` after the batch** (plan review 4a): the driver sends `Cancel(All)` only inside `wipe_loop` while a job
    is pending, and nothing after the last `Finished` is read, so it cannot send one after the batch's end; one that
    races the end lands in `Idle` before the next `Plan` on the same ordered pipe and does nothing.

## Finding: "the real helper binary on files" cannot be done as the bead words it

`blankslate-helper` main wires `platform::current_with_helper` (a `/sys` snapshot) and `SystemOpener` (`/dev/<name>`).
`test-devices` changes nothing there (only `drop_cache` tolerating PermissionDenied), so a spawned binary cannot be
pointed at files, and invariant 1 forbids a test opening `/dev/*` (the loop suite is the one exception and is
outside this bead). Adding a test hook to the binary would be a new feature in code that must not take paths from
anyone. Instead:

- Two batches on `FileDevice`/`MemDevice` (writes, wipes, re-plan of a wiped device) are tested in
  `crates/helper/tests/session.rs`, the existing in-process harness with the fake platform and opener.
- The **core run test** runs two `run_batch` calls on one `Session` against the **real helper binary** (spawned
  through `Launch::Direct`, `$BLANKSLATE_HELPER`) with batches whose jobs the real helper refuses (`no_such_device`:
  fingerprints no real device has). It covers the actual process boundary: the protocol, one `Ready`, two
  `Plan`/`Start` rounds answered, one `Bye`, exit 0. It writes to nothing and opens no `/dev`. If the `Session` open
  API cannot take a path under `test-devices`, set `BLANKSLATE_HELPER` in the test process (the existing
  `binary.rs` pattern reads `CARGO_BIN_EXE_…` at run time). If that needs a core change beyond a test, stop and
  file a bead.

The real-binary case therefore lives in `crates/helper/tests/binary.rs` (plan review 2), where `CARGO_BIN_EXE` is
available; core cannot depend on the helper binary. `core/tests/run.rs` keeps a scripted-helper case for a
refused-whole batch followed by a second batch. "On files" is not done, for the reason above.

## Files

- `crates/helper/src/session.rs`: remove `State::Done`; `settle()` -> `Idle`; clear `known` at `Plan`; `Cancel` in
  `Idle` and `Planned` (decisions 5, 6); module comment.
- `crates/helper/tests/session.rs`: new cases below; adjust the "cancel before start" out-of-order case.
- `crates/core/tests/run.rs`: the real-binary two-batch case, behind `test-devices` as the other helper-spawning
  tests are (check the `required-features`/cfg in `Cargo.toml`).
- `docs/invariants.md` / CLAUDE.md: none expected.

## Tests

In `crates/helper/tests/session.rs`:

- two batches in one session, the second planning the device the first wiped (`Accepted`/`Finished` for both,
  `opened()` lists it twice, the second Plan sees the snapshot in force then, job id 1 reused);
- a Plan while Running is refused as out of order, and the running job is cancelled and the session returns;
- a Plan while Planned is refused (already covered by "plan twice"; kept);
- Cancel after settle does nothing: `Cancel(All)` and `Cancel(Job(1))` in Idle, then a further Plan works;
- `Bye` between batches ends the session `Bye` with nothing running;
- `Cancel(All)` in Planned: every accepted job `Finished` cancelled, nothing opened, then a new Plan works;
- `Cancel(Job)` in Planned and `Cancel(Job(unknown))` in Idle stay protocol errors.

In `crates/core/tests/run.rs`: the real-binary case above (skipped from nothing; no env gate).

Unchanged: the protocol goldens and the CLI's tests (the CLI sends one batch, then Bye). `git diff` touches no file
in `crates/cli/tests/` or `crates/core/tests/protocol/`.

## Risks

- `Cancel` handling in `Idle` loosens a protocol error into a no-op: bounded to `Cancel(All)` and known ids; the
  tests above pin both edges.
- Clearing `known` at `Plan` while `done_rx` could still hold a stale result: not possible, `settle()` fires only
  after every result was received.
- The load on the machine: `scripts/verify` is run detached with `setsid nohup` and a log, per decision 0010; its
  wall time is reported with the 1-minute load average.

## Progress

- [x] session.rs: drop `Done`, `settle()` -> `Idle`, `known` cleared at `Plan`, module comment
- [x] session.rs: `Cancel` accepted in `Idle` (All; known ids) and `Cancel(All)` in `Planned`
- [x] helper tests: two batches, the second on a wiped device
- [x] helper tests: Plan while Running refused; Cancel after settle; Bye between batches
- [x] helper tests: Cancel(All) in Planned; Cancel(Job) in Planned and unknown in Idle stay errors; fix the out-of-order list
- [x] real-binary two-batch test in helper/tests/binary.rs; core scripted refused-whole + second batch test
- [x] `cargo test -p blankslate-helper` green
- [x] `scripts/verify` green (detached): "verify: all green", about 865 s wall, load average 0.83 at the end (2.82 at the start; nproc 6). The wrapper wrote no exit= line (session restart); the loop suite passed 8 of 8.
