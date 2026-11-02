# Plan: bs-16ge — M2 A1, the app backend and the mock backend

Work bead: bs-16ge. Flow bead: bs-f3xf. PRD §3.1, §5.3, §7, §9; requirements stories 1-6.

The design is `plans/m2-desktop-app/implementation-plan.md` section "A1" (approved 2026-11-02): do not restate it. This
file records what that design leaves open, the decisions made while reading the code at `29bac70`, and the Progress
checklist.

## Decisions the design leaves open

1. **One worker thread owns the `Session`.** `Session` holds a `Box<dyn HelperLink>`, which is not `Send`, so it cannot
   move into a thread per batch. `wipe.rs` starts one worker thread on the first `start_batch`; the worker owns
   `Option<Session>` and receives `Work { plan, cancel, sink }` over an `mpsc` channel. `Session::open` and the spawn
   closure run on the worker, so a pkexec prompt never blocks a command. When the app state drops, the channel closes
   and the worker calls `Session::close()` (the `Bye`). No change to `HelperLink`'s bounds and no core `Send` churn.
2. **`Session::is_ready()` is added to the core** (a `bool` accessor on the private `State`, one test beside the
   existing run tests). After each `run_batch` the worker keeps the session only if it is ready; otherwise it calls
   `close()` and sets `None`, so a helper that died is reopened by the next batch. `NotAuthorised` at open never
   produces a session, so nothing is kept. This is the only core change in A1 besides decision 3.
3. **`Type` is derived in the core for the wire types the events carry:** `protocol::{Method, Verify, Phase, BadRange,
   VerifyOutcome}` and `history::{Outcome, Record}`. `specta` is already a core dependency (`model.rs`), so no new
   dependency; the alternative, mirror types in the app, would duplicate the core's vocabulary (invariant 3). No serde
   attribute changes, so the protocol goldens and history lines stay byte-identical.
4. **Testable seam.** The commands are thin. The logic is in functions over a `Ports` value (platform `&dyn Platform`,
   `spawn: Arc<dyn Fn() -> Result<Box<dyn HelperLink>, Error> + Send + Sync>`, `HistoryCfg`, `Arc<dyn Clock + Send +
   Sync>`, `grace_secs`, `emit: Arc<dyn Fn(BatchEvent) + Send + Sync>`) and the `Wipe` state. The Tauri wrappers build
   `Ports` from `current()`, `spawn_helper` + `Threaded`, `history_path`, `/proc/sys/kernel/hostname`, `SystemClock`
   and `BatchEvent::emit`. Tests build it from a fixture `Platform`, a scripted link and a collecting emitter.
5. **Plan store.** `Wipe` keeps only the latest plan: `plan_id` is a counter, and `plan_batch` replaces the stored
   plan. A `start_batch` with another id fails with "that plan is no longer current; confirm again".
6. **`start_batch` order of checks** (each its own error string, each under test): current `plan_id`, then "a wipe is
   running", then `confirm::check_answer` over the planned targets, then one `check_large_answer` per large job, then
   the re-snapshot. The re-snapshot runs `discover` and `classify` again and requires, per planned job, a device whose
   whole `Fingerprint` is equal **and** whose fresh verdict is still admitted with the same `large` flag; otherwise
   "the devices changed; confirm again". Checking the verdict as well as the fingerprint covers a stick mounted
   between the sheet and the click. The helper re-checks everything on its own snapshot regardless.
7. **`acks` is `Vec<LargeAck { job_id, answer }>`**, not booleans: the core's `check_large_answer` decides, the UI only
   sends the typed text (invariant 3). An ack for a job that is not large or not in the plan is refused (fail closed).
8. **Running flag.** `Wipe.running: Mutex<Option<CancelToken>>` is set in `start_batch` (under the lock that checks
   it, so two clicks cannot both pass) and cleared by the worker after the batch, through a drop guard so a panic
   clears it too. `cancel_job` and `cancel_all` with nothing running are no-ops returning `Ok`.
9. **Progress coalescing** lives in the event `Sink`: per job, forward if at least 100 ms of the injected clock's
   `mono_ms` passed since the last forwarded progress or the phase changed; `Finished` always goes and resets the job.
   The helper's own 4 Hz floor is untouched.
10. **`ended.broke`** is derived from the `BatchEnd` and the open error: `not_authorised` when the open failed with
    `is_not_authorised()` or any `Cause::NotAuthorised`; `helper_failed` for any other `End::Aborted`, a spawn/open
    failure, or `!session.is_ready()` after the batch; `null` otherwise. `Notice` events from the driver are
    forwarded as `batch_event::notice{message}` (the design's list lacks it; the driver emits them and a failed
    history write must not be silent).
11. **Grace.** `grace_secs = 5`, the CLI's value, as a constant in `wipe.rs`; U2 may change it with the countdown UI.
12. **History path** is `history_path($XDG_DATA_HOME, $HOME)`, as the CLI. `read_history(query)` returns
    `{ records (newest first, filtered by `history::matches` when the query is non-empty), skipped }`; an I/O error
    other than not-found is the command's `Err`.
13. **Settings** are as the design says. `get_settings` returns `{ settings, notice: Option<String> }`; the notice is
    set only for a corrupt file, and unknown fields in an otherwise valid file are ignored (forward compatible). The
    temp file is `settings.json.tmp` in the same directory (created with the directory), then `rename`.
14. **Seven commands** (`plan_batch`, `start_batch`, `cancel_job`, `cancel_all`, `read_history`, `get_settings`,
    `set_settings`) are added to `build.rs`, `capabilities/default.json` (`allow-*` plus the description) and
    `collect_commands!`, and nowhere else. The event `BatchEvent` joins `collect_events!`. An existing guard test, if
    any, that counts permissions is updated to nine; if none exists, one is added in `lib.rs` tests that reads
    `build.rs` and `default.json` and compares the names.

## Changes after plan review (bs-klc9), these supersede the decisions above where they differ

1. **Exit mid-batch.** `lib.rs` uses `build(...).run(callback)`. On `ExitRequested` while a batch runs the exit is
   prevented, `shutdown(&Wipe, deadline) -> bool` trips the batch token, waits (15 s) for the worker to settle, closes
   the session (`Bye`) and then exits. With nothing running it only closes the session. The "are you sure" prompt is
   U2's (bead filed); cancel-and-settle is A1's. Not in `Drop`.
2. **A plan is single-use.** `start_batch` takes the plan out of the store once the answer and ack checks pass; a wrong
   answer or ack keeps it, "devices changed" drops it.
3. **Typed errors.** `StartError` (specta tagged): `WrongAnswer`, `MissingLargeAck{job_id}`, `WrongLargeAck{job_id}`,
   `AckNotNeeded{job_id}`, `PlanNotCurrent`, `WipeRunning`, `DevicesChanged`, `Other{message}`. `plan_batch` returns
   `PlanError` (`Other{message}`-style tagged). Display text comes from Rust.
4. **The mock applies the core's checks** (option a): a small TS copy of `check_answer` / `check_large_answer` in the
   test double only, returning the same `StartError` variants. The Erase button enables on non-empty input and the sheet
   shows the core's refusal. Stated on the bead so U1 does not discover it.
5. **u64 fields** the events and history carry get `#[specta(type = f64)]` (`Vec<f64>` for the offsets), no serde
   change; the protocol goldens and history tests pass untouched. JS numbers are exact to 2^53, enough for byte counts.
   Files: `protocol.rs` (`BadRange`, `VerifyOutcome`), `history.rs` (`Record`).
6. **`ended.broke`** uses `Session::is_broken()` (new, true only for `State::Broken`): `helper_failed` for
   `End::Aborted(_)` or a broken session. A cancel before the plan is answered gives `null`; the session is not
   reused (it is over), the next batch opens.
7. **Order in the worker:** settle -> keep or close the session -> clear `running` -> emit `ended`. A drop guard covers
   a panic and still emits `ended{helper_failed}`.
8. **Generated files** `permissions/autogenerated/*.toml` and `gen/schemas/*.json` are in the commit. The permission
   guard is new: three-way equal sets of `permissions/autogenerated`, `capabilities/default.json` and `collect_commands!`.
9. **`cancel_job(batch_id, job_id)`**; `start_batch` returns the `batch_id` and a mismatch is ignored. Forwarded as
   events too: `grace_over`, `grace_cancelled`, `cancel_requested{first}`, `job_cancel_requested{job_id}`. Not
   forwarded: `Tick`.

## Files

- `crates/core/src/run/mod.rs` (`Session::is_ready`), `crates/core/src/protocol.rs`, `crates/core/src/history.rs`
  (`Type` derives).
- `app/src-tauri/src/wipe.rs` (new), `settings.rs` (new), `lib.rs`, `build.rs`, `capabilities/default.json`,
  `Cargo.toml` (`serde_json` to `[dependencies]`).
- `app/src/ipc/bindings.ts` (regenerated), `backend.ts`, `tauriBackend.ts`, `mockBackend.ts`, `scenarioKit.ts`, and a
  new `scenarios/batch-*.ts` or two to prove the scripts typecheck and run.

## Mock backend

A scenario gains an optional `batch` script: `rate` per device (bytes per second of mock time) and an `end`
(`completed`, `bad_ranges`, `verify_failed`, `failed`, `removed_at`, `unresponsive`, `refused`), `auth: "refused"`,
`history` records and `settings`. `mockBackend.planBatch` builds its answer from the scenario's list with the same
shape as the Rust `BatchPlan` (display data from the entries; `large` and `discard_supported` read from the device and
verdict, never decided). `startBatch` replays the script with `setTimeout` (so `page.clock` drives it), emitting the
same `BatchEvent` variants in the same order the Rust sink would: `countdown` per second, `started`, `progress`,
`finished`, `ended`. The mock checks no confirmation answer (the Rust tests do); it only honours `auth` and "a wipe is
running". Builders in `scenarioKit.ts`: `batchScript`, `deviceRun`, `historyRecord`, `settings`.

## Testing

- Rust unit tests in `wipe.rs` (fixture `Platform`, scripted `HelperLink` written in the app's test module: the core's
  `tests/common/script.rs` is not reachable from another crate, and promoting it to a public testkit is outside this
  bead): wrong answer; missing large ack; wrong large ack; ack for a non-large job; stale plan_id; changed
  fingerprint; device mounted after planning; start while running; simulate (event, no helper opened, no history
  line); NotAuthorised at open (`ended.broke = not_authorised`, next batch opens again); helper death mid-batch (next
  batch reopens); one `Session` serves two batches (spawn closure called once); progress coalescing with a fake
  clock; `cancel_job` reaches the job; `read_history` newest first, filtered, skipped count.
- `settings.rs`: round trip, missing file gives defaults and no notice, corrupt gives defaults plus a notice and
  leaves the file, atomic write leaves no temp file, `XDG_CONFIG_HOME` versus `HOME` path choice (pure function over
  the two values, as `history_path`).
- Core: `Session::is_ready` after a normal batch, after a helper death, after a plain session's grace cancel.
- `bindings_are_up_to_date` after regenerating; the permission-list guard of decision 14.
- `bun run check` holds the mock to the bindings. A Playwright smoke spec drives a two-device batch with `page.clock`
  against a scenario, through `window.__blankslateMock`, to prove the timers run; the screens themselves are U1-U3.
- Gate: `scripts/verify` green, run detached (`setsid nohup`, decision 0010).

## Risks

- `specta` may reject a derive on `Phase`/`VerifyOutcome` (internally tagged with `deny_unknown_fields`). Fallback:
  mirror just that type in the app with a `From` impl, and say so in the bead.
- `u64` fields in the TypeScript export: `Fingerprint.capacity_bytes` already exports, so the current setup handles
  them; check `bytes_written`, `done`, `total` come out as `number`.
- `Session` and the driver have no cancel path for a job before the Plan is answered (`await_plan` ends with `Bye`).
  Out of scope; if the app needs it, file an m2 bead rather than change the driver here.

## Progress

- [x] Core: `Session::is_ready`/`is_broken` with tests; `Type` derives on the wire types (decisions 2, 3)
- [x] `settings.rs` with tests (decision 13)
- [x] `wipe.rs`: `Ports`, `Wipe` state, worker thread, `BatchEvent`, coalescing sink (decisions 1, 4, 8, 9, 10, 11)
- [x] `wipe.rs`: `plan_batch`, `start_batch` checks, `simulate`, cancel commands, `read_history` (decisions 5, 6, 7, 12)
- [x] Rust unit tests for every case under Testing
- [x] Wiring: `lib.rs`, `build.rs`, `capabilities/default.json`, `Cargo.toml`, permission guard, regenerated bindings
      (decision 14)
- [ ] Frontend: `backend.ts`, `tauriBackend.ts`
- [ ] Mock: `mockBackend.ts`, `scenarioKit.ts`, batch scenarios, Playwright smoke spec
- [ ] `scripts/verify` green; result and wall time with the 1-minute load average reported on the bead
- [ ] Delete this plan file in the final commit once the work is verified (as `bs-ypju` did)
