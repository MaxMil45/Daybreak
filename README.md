# Daybreak

A Windows app that helps you look at two separate things after your laptop sleeps:

- **SleepLens** reads the sleep report Windows makes and compares a night's battery drain with similar nights.
- **MenuBench** times one classic right-click menu handler at a time, in a separate process that is stopped if it hangs.

It keeps the two apart. It never says one caused the other, and it gives no combined score.

## Run it

Download the zip from the [latest release](https://github.com/MaxMil45/Daybreak/releases/latest), extract all of it, and open `daybreak.exe`. Keep the files in that folder together. Do not run it as administrator: menu tests are turned off if you do.

There is no installer. The build is unsigned, so Windows may warn you the first time you open it. It needs 64-bit Windows and the WebView2 runtime, which Windows 11 includes.

To look around first, choose **Open sample**. Everything in the sample is made up and stays apart from your data.

### Get a sleep report

Windows only writes this report for an administrator, so you run the command yourself. Daybreak never asks for administrator rights. Open Command Prompt with **Run as administrator** and run:

```bat
powercfg /sleepstudy /output "%USERPROFILE%\Desktop\sleepstudy.xml" /xml
```

Then choose **Import sleep report**. The report needs a PC with Modern Standby. `powercfg /a` lists "Standby (S0 Low Power Idle)" if yours has it.

If you sign in to the administrator prompt with a different account, the file goes to that account's desktop.

### Test a menu handler

The **test handlers made for Daybreak** are safe to run. Handlers under **Installed on this PC** belong to other programs. Daybreak lists them from the registry without loading them, and runs one only after you select it and tick the consent box. The separate process limits hangs and crashes. It is not a security barrier.

## Your data

Daybreak keeps a SQLite database in `%LOCALAPPDATA%\local.daybreak.app`. Daybreak's own code makes no network requests. The WebView2 runtime that draws the window is a Microsoft component with its own behaviour. It stores nights, test results and your notes for 30 days unless you choose 7 or 90. It does not store the report file, your PC name or file paths. **History › Delete everything** clears it.

## Build it

You need Rust 1.99 or later with the MSVC toolchain, the Visual Studio C++ build tools, and Node 22 or later.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

This builds the interface, then the programs, and fills `dist\Daybreak` and zips it. By hand, build the interface first, because it is embedded in the program:

```powershell
cd ui; npm ci; npm run build; cd ..
cargo build --workspace
target\debug\daybreak.exe
```

## Test it

```powershell
cargo test --workspace     # rules, storage, import, worker and watchdog
cd ui; npm run e2e         # drives target\debug\daybreak.exe in a temporary data folder
```

For the packaged copy: `node e2e/app.mjs ..\dist\Daybreak\daybreak.exe`. Close Daybreak first, because only one copy runs at a time. All tests use the controlled handler only. They do not write to the registry.

## Layout

| Folder | What it holds |
|---|---|
| `crates/sleep-import` | Reads SleepStudy XML and groups intervals into nights |
| `crates/case-engine` | Matching rules, medians and pair verdicts |
| `crates/store` | SQLite storage and retention |
| `crates/casebook` | Builds the reports, history, retests, export and sample |
| `crates/session` | Everything the app can do, without a window |
| `crates/menu-worker` | The worker process, its watchdog and the handler list |
| `crates/test-handler` | The controlled COM handler: slow, failing, crashing, hanging and so on |
| `app` | The Tauri window |
| `ui` | The TypeScript interface and its end-to-end check |
| `docs` | The original design, feasibility notes and prototype |

## Controlled timing trial

After building the worker and bundled test handler, run
`cargo test -p menu-worker --test worker alternating_controlled_timings -- --ignored --nocapture`.
This times six pairs in alternating order. Record the output with the Windows
build and power mode. Repeat in a separate session and on another PC. The
controls differ by hundreds of milliseconds, so separating them cannot
establish whether the 20 ms boundary is reliable.

### Initial local result

On 30 December 2026, Windows build 26300 on AC power, the debug worker
completed six pairs. The fast control took a median 71.69 ms (71.21 to
71.96 ms), the slow control 701.07 ms (700.71 to 701.27 ms). There were no
timeouts, failures, ties or reversed pairs. This is a single-machine check.
The separate timeout test also confirmed the next probe could run.

### Near-threshold controls

Build with `cargo build -p daybreak-test-handler -p menu-worker`, then run
`cargo test -p menu-worker --test worker near_threshold_timings -- --ignored --nocapture`.
The test compares a 40 ms construction delay against 55 and 65 ms in both
orders. On the same PC, two local runs on 30 December gave median differences
of 15.16 and 14.93 ms for the 15 ms control, and 25.02 and 25.02 ms for the
25 ms control. All 24 pairs fell on the expected side of 20 ms. One 25 ms
pair measured 37.77 ms. Keep the threshold provisional pending another PC.

## Release roadmap

1. **Validate SleepLens on real hardware.** Compare two Modern Standby reports from different PCs with the Windows summaries. Check night boundaries, missing battery readings and duplicate imports. Keep only synthetic reproductions of discrepancies in Git.
2. **Calibrate MenuBench.** Repeat the controlled fast and slow handlers on both machines. Record the spread across runs before deciding whether the 20 ms threshold below is useful.
3. **Check the portable build.** Run the packaged test above on a clean Windows account. Verify that sample mode leaves personal history unchanged, deletion survives restart and the files work outside the build tree.

Scores and remaining work are in the [readiness review](docs/READINESS_REVIEW.md).

## Limits

- Menu times cover one classic handler in a new process. They are not the time File Explorer takes, and the Windows 11 menu is not covered.
- Battery values are what Windows reported. "Active for" is time, not energy.
- Fewer than five similar nights gives no median. Fewer than three matching pairs gives no claim that a difference repeats.
- Differences under 20 ms are called unclear. That number is an assumption.

## Licence

[MIT](LICENSE). The download also lists the licences of the libraries it uses.
