# bs-5jy — M0 exit review (X)

Design: `plans/m0-scaffold/implementation-plan.md` section X; spec PRD §12 row M0, requirements stories 1-5.
This plan only adds what that design leaves open. No product code changes are planned; the output is evidence
(comments on bs-5jy), a README launch section, and m1-labelled beads for anything new.

## Decisions

- **Evidence lives on bs-5jy as comments**, not in the repo: list output, screenshots viewed, stories 1-5 verdicts.
- **CLI run:** `cargo run -q -p blankslate -- list`, `--all`, `--json` (unprivileged, read-only). Also `--watch`
  briefly (timeout) to confirm it starts and prints the initial list. Check that `--json` carries schema 1 and both groups,
  and that vda shows as protected: system disk.
- **Playwright:** the existing suite drives the Devices screen through the mock in both themes. Run it, then *view*
  the screenshots the suite writes (`app/screenshots/`) for each scenario in light and dark; no new spec unless a
  story has no coverage (story 5 hotplug is covered by `live.spec.ts`).
- **Stories 1-5:** each gets a verdict (met / met with caveat / not met) with evidence: story 1 the `scripts/verify`
  output and CLAUDE.md; story 2 the `cfg(target_os)` test and platform-module layout; story 3 the CLI output; story 4
  screenshots, the operator's window check and `cargo check -p blankslate-app`; story 5 `live.spec.ts` and `list --watch`.
- **Known m1 beads, cited and not duplicated:** bs-702, bs-eeb, bs-5nl, bs-6nq. Check `bd list --label m1` before
  filing anything; file the U2-deferred amber blocked badge with Unmount (needs a resolvable-block verdict) only if no
  existing bead covers it.
- **Operator window check:** the mayor builds and asks the operator and records the result as a comment on bs-5jy.
  Do not wait early: finish everything else, then if the comment is absent, mail the mayor
  "X waiting on operator window check" and poll bs-5jy comments every 5 min for up to 60 min, then stop BLOCKED.
- **README:** add a "Run the app (Linux)" section: `cd app && bun run build`, `cargo build -p blankslate-app`, run
  `~/.cache/blankslate-target/debug/blankslate-app` (needs a desktop session; `xvfb-run` for headless), and the CLI
  `cargo run -p blankslate -- list --all`. Verify the commands work as written before committing.

## Risks

- The app window cannot be viewed by this worker (no display): that is the operator's check, hence the wait.
- The shared target dir may be locked by concurrent cargo runs; builds wait.
- Screenshots directory may be gitignored; do not commit screenshots.

## Progress

- [ ] Run `blankslate list`, `--all`, `--json`, `--watch` (timeout) on this machine; record output on bs-5jy
- [ ] Run Playwright (`bun run test:e2e`); view the Devices screenshots in both themes; record on bs-5jy
- [ ] Review stories 1-5 with evidence; record verdicts on bs-5jy
- [ ] File new findings with the m1 label (no duplicates of bs-702, bs-eeb, bs-5nl, bs-6nq; blocked badge if uncovered)
- [ ] Add the build-and-run section to README.md and check the commands
- [ ] Operator window check recorded on bs-5jy (mail the mayor and poll if absent)
- [ ] `scripts/verify` green
- [ ] Remove this plan file when finished (as U2 did)
