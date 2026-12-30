# Daybreak: feasibility and experiment plan

**Verdict: build a pilot.** Handler timing and standby drain are both measurable. The weak link is attributing a slow *Explorer* menu to one handler, so Daybreak should report "associated with", never "caused by". Nothing here has been run; items marked **[pilot]** are assumptions.

## What can be measured

| Signal | Method | Limit |
|---|---|---|
| Handler cost | Disposable helper process times COM creation, `Initialize` and [`QueryContextMenu`][qcm] separately, using [QPC][qpc] | Helper is not Explorer: different loaded modules, caches and host behavior |
| Real menu delay | User right-clicks; an out-of-context [WinEvent hook][hook] notes menu open | Microsoft says menu popup events are ["not sent consistently"][events]; click timestamp source **[pilot]** |
| Standby drain | `powercfg /sleepstudy /xml`, imported per session | [Needs an administrator prompt; omits sessions under 10 minutes; no energy change on AC][sleepstudy] |
| Battery cross-check | [`BATTERY_STATUS`][battery] capacity before and after | May be unknown, or in [relative units][batteryinfo] rather than mWh |
| Resume | [Display-on][guids] plus [`PBT_APMRESUMEAUTOMATIC`][resume], stored separately | Resume does not imply a user is present; event order on Modern Standby **[pilot]** |

Scope: classic `IContextMenu` handlers only. In Windows 11 these sit under [Show more options][w11]; `IExplorerCommand` entries in the modern menu are not covered.

## Architecture

- **Tauri app:** unelevated UI, local storage, no network; exports redact paths.
- **Probe helper:** native Rust, one process per handler, STA thread, killed on timeout. Handlers are [in-process COM DLLs][handlers] that [run on the caller's thread][choose], so a hang or crash must not reach the UI. This is not a sandbox: handlers keep the user's rights. Never call `InvokeCommand`.
- **SleepStudy import:** separate, user-approved elevation, or import an existing report.
- **Changes:** the user makes them in the owning app; Daybreak only records them.

## Experiments

**Pilot gate.** On one Modern Standby PC (confirm with [`powercfg /a`][powercfg]), run 20 warm probes and 5 resumes. Continue only if resume is detected every time, helper timeouts leave the UI responsive, and SleepStudy sessions match Daybreak's timestamps. Set the smallest difference worth reporting from the observed noise.

**A. Is the first right-click after resume slower?**
Pair a standby cycle with an awake, idle period of equal length. Match target file, power source, network, delay before clicking, and time since boot. Randomize order within each pair; collect 10 pairs. Record first and second clicks.

Each resume has only one *first* click. Alternate real-menu and helper trials across resumes, because either may warm shared caches for the other. Likewise, randomize handler order and treat only the first handler probed as "first after resume".

**B. Does one change alter menu delay?**
Change one handler or setting. Use alternating before/after/after/before blocks, with 10 resumes per condition. Restart Explorer before every block, including unchanged ones, so the restart is not mistaken for the effect.

**C. Does the same change alter drain?**
Use on-battery sessions of at least 60 minutes, with similar duration, starting charge, temperature and network; 5 pairs. Report mWh/hour and SleepStudy's low-power residency. Minimum: 10 hours of standby.

**Analysis.** Show every run, the median paired difference and its range. Preserve timeouts as timeouts; do not drop or average them. Label results *difference observed*, *no clear difference* or *not comparable*. Menu delay and drain moving together does not show that either drives the other.

## Failure cases

| Failure | Response |
|---|---|
| Handler hangs, crashes or shows UI | Kill helper, record outcome, continue |
| Handler fast in helper, slow in Explorer | Report both; do not name a culprit |
| Desktop processes are [suspended in standby][dam] | Do not depend on probes or timers running then; timestamp on return |
| Elapsed time spans sleep | QPC [includes sleep][qpc]; discard any probe crossing a suspend |
| Hibernate, reboot, update, charger or dock change | Mark pair *not comparable* |
| Battery reading coarse or unchanged | Report "below resolution", not zero drain |
| S3-only PC or desktop | Offer menu timing only |

## Decision

Build in this order: pilot harness, menu timing, SleepStudy import, paired comparison. **Stop or narrow scope** if real-menu timing is unreliable: ship helper timings labeled "isolated handler cost" and make no claim about perceived first-click delay.

[qcm]: https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-icontextmenu-querycontextmenu
[qpc]: https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps
[hook]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook
[events]: https://learn.microsoft.com/en-us/windows/win32/winauto/event-constants
[sleepstudy]: https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-sleepstudy
[battery]: https://learn.microsoft.com/en-us/windows/win32/power/battery-status-str
[batteryinfo]: https://learn.microsoft.com/en-us/windows/win32/power/battery-information-str
[guids]: https://learn.microsoft.com/en-us/windows/win32/power/power-setting-guids
[resume]: https://learn.microsoft.com/en-us/windows/win32/power/pbt-apmresumeautomatic
[w11]: https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/integrate-packaged-app-with-file-explorer
[handlers]: https://learn.microsoft.com/en-us/windows/win32/shell/handlers
[choose]: https://learn.microsoft.com/en-us/windows/win32/shell/shortcut-choose-method
[powercfg]: https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/powercfg-command-line-options
[dam]: https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/prepare-software-for-modern-standby
