# Daybreak
## What changed between closing the lid and getting back to work?

Product draft • Windows 11 x64 • Working name, availability unchecked

Open prototype.html to explore the fictional morning report. See Feasibility.md for the Windows experiments. No measurements in the prototype came from a real PC.

### The product decision

Build one investigation around a single resume event. A laptop owner wakes up to a depleted battery and a sluggish desktop. They want to know what happened overnight, whether the delay persists, and what to test next. A single case keeps the overnight evidence, first post-wake sample, settled sample and next attempt together. Each measurement also works independently.

The distinctive feature is a repeatable comparison around the same transition. Microsoft SleepStudy already reports sleep activity. [ContextMenuDoctor](https://github.com/processingClouds/pCloudsContextMenuDoctor) already benchmarks COM creation. Our proposed value is measuring menu construction under two documented conditions, then letting someone repeat the test after a change. Novelty remains a hypothesis.

### First use and main screens

1. **Start** — Offer Explore sample, Import SleepStudy XML and Test a menu. Explain supported hardware before asking for data. On a desktop, lead with MenuBench. No administrator prompt at launch.
2. **Morning report** — Identify machine locally, time range, power source and actual sample times. Show two independent findings, each with value, comparator and evidence link. Missing data gets a specific next step. Imported history alone cannot reconstruct a past right-click.
3. **SleepLens** — Show battery endpoints and interval bars only at the source resolution. Separate screen-off, sleep and awake periods where available. List reported activity with duration and source. Never translate activity shares into energy shares. Offer a raw-field drawer and mark gaps.
4. **MenuBench** — Select one registered classic handler and a bundled local file type. Display publisher information when available, test scope, side-effect warning and cancellation. Break results into activation, initialization and menu construction. Keep skipped and failed runs in a separate list. No automatic handler disabling.
5. **Retest** — Pin one question, record a user-chosen change, duplicate the original test conditions and show differences. A paired test requires explicit opt-in before sleep, a visible running app and an unlocked desktop. Let the user abandon or reschedule. Never wake the PC. Manual tests show actual elapsed time.
6. **History and sharing** — Group by resume date, filter by symptom, compare two cases, preview a sanitized Markdown report, delete one case or clear all. Keep export and deletion accessible offline.

### Example investigation

At 07:00 the laptop resumes after eight unplugged hours. Battery fell from 84% to 72%, or 1.5 percentage points per hour. Five comparable nights have a median of 0.5. At 07:01 a fictional Cloud Box PDF handler takes 840 ms in a worker, including 700 ms constructing menu entries. At 07:11 another worker takes 90 ms total. The user repeats the pair next morning. If the delay repeats, offer a vendor report with both pairs and the conditions. Keep the battery investigation open independently.

**Counterexample** — If the next night has ordinary drain and the same menu delay, say exactly that. Avoid a combined health score or suspect ranking across unrelated signals.

### Measurement rules for v1

- Match locally by device, power mode, battery-only status, consistent session definition and duration within 25%. Use the previous 30 days. Require five valid matches to show a median, disclose count and exclusions. Flag OS changes. Exclude charging, missing endpoints and implausible readings. Keep energy rates separate from percentage points.
- Pair the same handler version, architecture, file fixture, flags and worker mode at +60 s and +11 min from verified resume. Record actual offsets. Mark missed windows outside ±15 s as unpaired. Record power and network state without network names. Use independent workers. A fresh process can still use cached data.
- Display single pairs as observations. Show repeatability only after three comparable pairs, with individual timings and median paired difference. Preserve timeouts as censored observations. Never sum isolated handler durations into an Explorer latency estimate.
- Use plain labels **Measured**, **Reported by Windows**, **Needs another test**, **Unavailable**. No claims about a particular application's power use based on timing alone.

### Visual and interaction system

Dark navy #101823, raised surfaces #192432, peach #FFB17E for current observations and teal #77DCCC for comparisons. A rising sun marks the resume boundary. Segoe UI for prose, tabular numerals for metrics. Use explicit units and text labels alongside colour. Keep a two-column overview on desktop, stack on narrow windows, support 200% zoom, keyboard navigation, visible focus, reduced motion and Windows high contrast. Charts need accessible data tables. No constant dashboard animation.

### Implementation outline

Rust workspace with a Tauri shell and TypeScript views. Keep calculations in pure Rust, UI behind typed commands and fixture playback available throughout development.

- **sleep-import** parses size-limited local XML without external entities or remote resources. Return typed intervals and warnings. Reject unknown schemas visibly. Start with manual import. Consider a separately authorized report generator later.
- **case-engine** normalizes UTC timestamps and local offsets, links a report only to an unambiguous resume, computes comparisons and tracks consent. A new sleep, clock discontinuity or cancellation invalidates pending tests.
- **menu-worker** runs one selected handler per disposable unelevated process. Pass only approved fixture IDs and discovered registrations. Validate result sizes, enforce deadlines and clean up. Executing a third-party handler can have side effects including network activity. Process separation limits hangs and crashes but provides no security guarantee.
- **store** uses per-user SQLite. Case(id, resume_utc, offset, source, power_mode), Interval(case_id, start, end, state, energy, battery, quality), Probe(case_id, handler_version, fixture, offset_ms, phase_times, status), Experiment(case_ids, changed_condition, exclusions). Store schema and algorithm versions. Keep raw XML in memory only, discard paths and identifying metadata, default to 30-day local retention. No telemetry. Export only allowlisted fields with preview.
- **UI boundary** exposes import_report, list_handlers, run_probe, cancel_probe, compare_cases, export_preview and delete_case. No arbitrary shell or DLL paths from the webview. No permanent service in v1.

### Build order and gates

1. **Prove the data.** Parse redacted reports from two supported PCs. Reconcile intervals against Windows. Benchmark a controlled test handler with known delays, failures and a hang. Stop attribution work if results cannot be reproduced.
2. **Deliver independent tools.** Ship read-only import and manual classic probes internally. Check unsupported hardware, packaged menus, empty results, malformed XML, mixed power, DST changes, timeout and worker cleanup.
3. **Connect the session.** Apply the five-resume pilot gate in Feasibility.md first. Test at least five sleep/resume cycles per device, delayed unlock, repeated sleep, cancelled runs and app restart. Compare nights with and without the opted-in observer to detect measurement interference.
4. **Pilot.** Ask five Windows users to explain each finding, identify what remains unknown and choose a retest without coaching. Target four successful users and zero reports that imply a proven common cause. Test sanitized exports with seeded names, paths and machine IDs before distribution.

Defer automatic fixes, registry edits, thumbnail providers, permanent monitoring and cloud analysis. If paired measurements prove unreliable, ship manual comparisons with explicit timestamps.

### Launch demonstration

0–5 s — Open the laptop to a surprising battery drop. 5–12 s — Reveal the matching nights and the interval with the biggest loss. 12–22 s — Expand the slow PDF handler and show its later result. 22–30 s — Save a repeat test and show the independent evidence labels. Mark sample footage throughout until real measurements exist.

