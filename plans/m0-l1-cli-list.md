# L1 — CLI `blankslate list` (bead bs-a90, plan bead bs-5ak)

Feature: `blankslate list [--all] [--json] [--watch]`. Design: `plans/m0-scaffold/implementation-plan.md` §L1; spec PRD §4.1, §4.3,
§8 and requirements stories 3 and 5. This file adds only what that design leaves open. Scope: `crates/cli` (plus at most a
tiny additive change in `crates/core`); `app/` is untouched (U2 runs in parallel).

## Decisions (revised after plan review bs-zpo; the numbers are the review's)

1. **Layout.** `crates/cli` gets `src/lib.rs` (lib target `blankslate` beside the bin) with `list.rs` (pure build + renderers) and `run.rs`
   (`run<P: Platform>`). Tests are integration tests in `crates/cli/tests/`, snapshots in `crates/cli/tests/snapshots/`. Every snapshot
   assertion goes through one helper that binds `insta::Settings::set_snapshot_path(CARGO_MANIFEST_DIR read with std::env::var at run time
   + "/tests/snapshots")`, so a reused test binary never reads or writes another worktree. No `cargo-insta`: create snapshots once with
   `INSTA_UPDATE=always`, review the diff, and check no `*.snap.new` is committed.
2. **JSON entry shape (schema 1).** An entry is the core `Device` flattened plus the core `Verdict` flattened, verbatim serde of the core types:
   candidate `{ ...device fields, "verdict": "candidate" }`; protected
   `{ ...device fields, "verdict": "protected", "reason": { "reason": "system_disk", "mounts": ["/"] } }`.
   Top level: `{ "schema": 1, "removable": [Entry], "protected": [Entry], "empty_slots": [EmptySlot] }`; `empty_slots` is part of schema 1 from
   the start. The group and the `verdict` key are redundant (harmless; a consumer can read either). A test pins an entry's key set for one
   candidate and one protected entry, and checks flattening leaves the `u64` byte fields as plain numbers.
3. **Live acceptance.** `crates/cli/tests/live.rs`, same pattern as `crates/core/tests/live.rs`: in-process `build(&platform::current().snapshot())`,
   find the disk backing `/`, assert it is in `protected` with `system_disk` and absent from `removable`; SKIP with a message when `/` has no
   backing device (container). No spawned binary. Manual `blankslate list --all` is still run once and its output pasted in the DONE note.
4. **`--watch`.** `run<P: Platform>(&P, &Opts, &mut impl Write, &mut impl Write) -> Result<(), CliError>`. In watch mode the monitor is started
   **first**, then the first snapshot is taken and printed, so nothing plugged in between is missed. Each `Changed` event (plus any already
   queued, drained with `try_recv`) triggers one fresh snapshot and print. Errors: snapshot or `watch()` failing before the first print,
   or the channel disconnecting, are `CliError::Discovery` (exit 4); a snapshot failing after the first print is written to the error sink
   and the loop continues. Output uses `writeln!`; a `BrokenPipe` write error ends the command quietly with exit 0 (`... --watch | head -1`),
   any other write error exits 1. Tests use a fake `Platform` (scripted snapshots/events, failing snapshot, failing watch, dropped sender) and a
   `Vec<u8>` sink; they cover the NDJSON loop, every exit-4 path, the start-watch-first order and BrokenPipe.
5. **Grouping: (a), the bead's literal wording.** `removable` = `Verdict::Candidate`, `protected` = everything else. Only the verdict is
   read (the CLI decides nothing). A write-protected card or no-medium USB/SD device therefore sits in the hidden group; the hint says so:
   `1 protected device hidden (1 read-only), --all shows them`. PRD §4.1/§5.1.6 want those shown with their reason in the default list: a
   gap to raise for M1 (noted in the DONE mail). A test snapshots the `usb-stick-mounted` fixture with `sdb.read_only = true` (a mutation in the
   test, as in core) for default and `--all`.
6. **U2 duplication accepted for M0, types stay CLI-local.** The split is a one-line `match` over `classify`, so there is nothing to drift; reason
   texts and connection labels are presentation. U2 (bs-hfg) depends only on bs-hov and bs-6b5, not on L1. `crates/core` is untouched.
7. **Human output, pinned by the snapshots.**
   - Block per device: `<display_tag>`, then `  Connection: ...`, `  Capacity:   ...`, `  Media:      ...`, `  Write-protected` (only if read-only),
     `  Partitions:` rows `    sdb1  PHOTOS  vfat  32 GB  mounted at /media/ana/PHOTOS` (`-` for a missing label/fs, `not mounted`), and
     `  Status: Candidate` or `  Status: Protected - <reason>`. Blocks separated by a blank line. No colour.
   - Reason texts: system disk (holds /, /boot/efi) · not removable (SATA) · virtual device (loop) · write-protected · no medium.
   - Empty state (no candidates): `No removable devices found.` followed by the hidden-protected hint when there is one.
   - Empty reader slots are listed with and without `--all`, after the devices: `Empty slot: Generic STORAGE_DEVICE (USB card reader)`.
   - Connection: USB `12`->`USB 1.1`, `480`->`USB 2`, `5000`->`USB 3`, `10000`->`USB 3.1`, `20000`->`USB 3.2`, always with ` (N Mbit/s)`;
     `1.5` is not reported by the core (u32), other values `USB (N Mbit/s)`, `None` -> `USB`. SD host `SD card slot`, eMMC `eMMC`,
     SATA `SATA`, NVMe `NVMe`, Virtio `virtio`, SCSI `SCSI`, Virtual `virtual (loop)` etc., Other `unknown bus`.
   - Media: `USB stick`, `SD card` (native host) vs `SD card (in USB reader)` (Transport::Usb, Media::SdCard), `Disk`, `Optical drive`, `Virtual device`.
   - Sizes: decimal, `bytes_label` in the CLI (MB/GB/TB; the core's `size_label` is private and `crates/core` stays untouched).
8. **Exit codes.** 0 ok; 4 discovery failed; BrokenPipe 0; other write error 1; clap usage 2. The clash with PRD §8 (4 = not authorised) is recorded in a
   code comment at the exit-code constant and in `list --help` (`after_help`), for M1.
- **Dependencies.** Only `insta` (dev-dependency), named by the PRD stack table. No `ctrlc`: SIGINT's default action ends `--watch`.

## Testing

- `crates/cli/tests/list.rs`: `insta` snapshots of the human (default and `--all`) and JSON output for every `fixtures/snapshots/*.json` (fixture
  dir from `CARGO_MANIFEST_DIR` at run time) plus the read-only mutation; assertions: schema 1, both groups present, entry key sets,
  `vm-virtio-root` vda protected, `luks-root-on-usb` still Candidate (known M0 gap).
- `crates/cli/tests/run.rs`: fake-platform tests for `--watch` and the exit-4 paths (item 4). `crates/cli/tests/live.rs`: item 3.
- Finish with `scripts/verify` green (run before pushing and again after the land rebase).

## Risks

- Parallel U2 + shared cargo target: lock waits expected; Cargo.lock/bun.lock conflict at rebase is resolved by regenerating.
- Snapshot instability: output follows snapshot order; no timestamps or machine paths.
- The known LUKS-on-USB gap shows as Candidate; not fixed here (M1 bead bs-702).

## Progress

- [x] Add `insta` dev-dependency; `src/lib.rs`, `list.rs`: `DeviceList`/`Entry` types and `build`; bin uses the lib
- [x] Human renderer (labels, `--all`, hint, empty state, empty slots) and JSON renderer (schema 1)
- [x] `run.rs`: `run<P: Platform>`, `list` subcommand wiring, exit codes (4 + comment + `--help`), watch-first loop, NDJSON, BrokenPipe
- [x] Snapshot tests over every fixture + read-only mutation + key-set/flatten assertions (`tests/list.rs`)
- [x] Fake-platform tests for watch and exit paths (`tests/run.rs`) and the in-process live test (`tests/live.rs`)
- [x] Manual check on this machine; `scripts/verify` green; answer every review point on the bead
