# Critical review · 30 December 2026

`crates/sleep-import/tests/parse.rs` already covers DST, clock-shift, and missing-reading fixtures. The Copy command button and `powercfg /a` guidance already exist (`ui/src/screens.ts:6-15`), and Markdown export already has name redaction (`export.rs:17`).

- **ADD (`partial`):** Add an automatic Modern Standby check before import (PCs without Modern Standby won't produce a useful SleepStudy report).
- **CUT:** Freeze feature/UI expansion beyond the ADD above, and strictly avoid any combined SleepLens + MenuBench score or Explorer shell-hooking work.
- **Real-world run:** Run a release build on one other person's battery-powered laptop to verify both SleepLens and MenuBench timing variance before tuning any threshold.

## Readiness review · 30 December 2026

**6/10** across core usefulness (2.5/3), reliability evidence (1.5/3), ease of use (1.5/2) and release readiness (0.5/2).

The two diagnostics have clear limits and synthetic tests. The menu threshold and packaged build still need independent Windows runs.

- [ ] For milestone 2, alternate fast and slow handlers in both orders on each PC. Reserve a second session to check the proposed threshold without tuning it again.
- [ ] Record median, spread, timeouts and incorrect classifications for both sessions. If the fast and slow ranges overlap, show an unclear result for that range. Verify the same labels in the portable build.

## What would earn 10/10

A Windows user can investigate a night of battery drain or a slow classic menu handler without confusing correlation with cause.

- [ ] **Core usefulness (3 points)** — In SleepLens show why each comparison night qualified or was excluded. In MenuBench separate worker startup, handler timing and timeout. Explain when the available data cannot support a conclusion.
- [ ] **Reliability evidence (3 points)** — Add fixtures for clock changes, duplicate imports, missing charge readings and the exact minimum sample counts. Check that a timed-out worker exits and the following measurement still completes.
- [ ] **Ease of use (2 points)** — Walk through sample mode, a real import, an inconclusive comparison and deletion. Ensure each view identifies the data source and units. Confirm sample data never changes personal history.
- [ ] **Release readiness (2 points)** — Complete the two-PC calibration above and record Windows versions, power mode and run order. On a clean account exercise the portable package offline from a path with spaces. Check restart, deletion and recovery from a damaged import.

Reassess from 6/10 against the four categories above. Keep credit for existing evidence. For each completed check, record the build, environment, expected and observed result, and a link to the test or anonymised notes. Reserve full marks for demonstrated results with no unresolved critical failures in the supported workflow.

## Update · 1 January 2027

Done since the review, with automatic tests:

- [x] Modern Standby is checked, and the report can be captured from the app for the last 28 days.
- [x] A damaged database can be set aside and kept, so Daybreak still opens.
- [x] Overlapping sleep sessions, clock changes during a wait and a deleted baseline night no longer give wrong results.
- [x] Each cause of activity has a place to look, worded as a suggestion.
- [x] Menus can be tested on folders, the Windows drive, empty space and the desktop.
- [x] Short sleeps under 3 hours no longer displace a recent main sleep on Morning report or after import, and History tags them and plots drain over time for sleeps of 3 hours or longer.
- [x] SleepLens shows how often each reported activity appeared on similar nights (and its whole-night median share), without claiming a cause.
- [x] GitHub builds and tests each pull request and checks the libraries. The package has a checksum.

Still open, so the score stays at **6/10** until they are done:

- [ ] Accept and refuse the Windows permission prompt on a laptop with Modern Standby, and compare the result with the Windows report.
- [ ] Repeat the two-PC menu calibration, including one folder and one desktop handler.
- [ ] Run the packaged build on a clean Windows account.
