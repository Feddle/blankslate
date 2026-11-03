# Invariants

These hold from M0 on. A change that breaks one needs the PRD changed first.

1. **Only `blankslate-helper` ever opens a block device for writing** (from M1). Nothing else opens `/dev/*` at all.
   *Why:* a wiper's worst failure is writing to the wrong disk. One small, audited process holds that power, so the UI,
   the CLI and the core can be wrong without destroying data. The helper trusts nothing the caller sends: no protocol
   message carries a path, and it re-derives every verdict from its own snapshot (`helper/src/gate.rs`) at `Plan` and
   again per job just before it opens the device.
   One deliberate exception: `crates/cli/tests/loop_devices.rs` (run only with `BLANKSLATE_LOOP_TESTS=1`) opens the
   loop devices that `sudo -n /usr/local/sbin/blankslate-loop attach` hands to the user, to write signatures and a
   baseline and to read the result back. Its paths come only from that wrapper, and it closes them before the helper
   opens one `O_EXCL`. `crates/core/tests/feature_guard.rs` fails if any other test file opens a path under `/dev/`.
2. **All OS-specific code lives in `core::platform`** and the helper's `raw` module (`crates/helper/src/raw/`).
   `cfg(target_os)` and its relatives anywhere else fail `crates/core/tests/cfg_guard.rs`. `unsafe` is allowed only in
   `crates/helper/src/raw/linux.rs` (for `ioctl`, with a `// SAFETY:` comment per block); the same test fails on
   `unsafe` anywhere else, on any `allow`/`expect` of `unsafe_code`, and on a crate manifest that does not use
   `[lints] workspace = true`.
   One deliberate exception: the CLI reads `/proc/sys/kernel/hostname` with `std::fs` (falling back to `unknown`) for the
   history log, which is the only thing that wants a host name. It is a plain file read, not a device, and it needs no
   `cfg`; if a second reader of the host appears, it moves into `core::platform`.
   A second one: `core::history` creates `history.jsonl` (0600) and its directory (0700) with `std::os::unix::fs`
   (`OpenOptionsExt`, `DirBuilderExt`). It has no `cfg`, so `cfg_guard` cannot see it, and the crate builds on unix only; a
   second platform moves the file creation into `core::platform`.
   *Why:* a second platform must mean one new module, not a hunt through the code; the guard keeps the boundary honest.
3. **The UI never decides safety.** It renders the core's verdicts and sends commands.
   *Why:* a safety rule living in two places drifts apart. The core's `classify` is the only gate, and it is testable
   without a window.
4. **Discovery is a pure function of a snapshot.** `Platform::snapshot()` reads the OS; `discover` and `classify` take
   the resulting `SystemSnapshot` and are pure.
   *Why:* every classification rule can be tested on captured fixtures, including machines we do not own, without
   touching a real device.
5. **No network access anywhere** (PRD §2.2). The Tauri CSP allows no remote origin and `capabilities/default.json`
   grants only `core:event:allow-listen` and `core:event:allow-unlisten` (so the window can receive the core's events),
   so the window can render, listen, and nothing more.
   The app's own commands are allowed by name beside them (`allow-<command>`; the test in `app/src-tauri/src/lib.rs`
   pins the set). U2 added `confirm_close` (bs-a5er): it only lets a held window close go through, after which the
   exit cancels the batch and records it. No window or network permission was added for it.
   bs-fuf3 added `timing_mark`: it writes one sanitised line to stderr (a fixed event name and a kernel name of at most
   64 safe characters), and only when the app was started with `BLANKSLATE_TIMING=1`; otherwise it writes nothing and
   answers `false`. It reads and sends nothing else.
   *Why:* the tool handles data people are destroying on purpose; it must be provably unable to send any of it anywhere.
   Network is used only at build time (crates, npm, the Chromium download).
