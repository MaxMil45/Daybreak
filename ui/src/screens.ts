import { api, type Entry, type Experiment, type Morning, type Pairs, type Probe, type TrendPoint } from './api'
import { button, confirmDelete, details, h, modal, svg, table } from './dom'
import { bars, captureButton, day, exportCase, finding, handlerPicker, heading, hero, limits, MENU_LIMITS, menuBlocked, ms, num, pct, pickReport, probeTable, sampleOnly, sinceResume, tag, target } from './parts'
import { app, attempt, state } from './state'

const COMMAND = 'powercfg /sleepstudy /output "%USERPROFILE%\\Desktop\\sleepstudy.xml" /xml /duration 28'

function howToGetReport() {
  const blocked = state.caps.modern_standby === false
  return details('How do I get a sleep report?',
    blocked ? null : h('p', null, '“Get report from Windows” asks Windows for the last 28 days. Windows makes the report only for an administrator, so it shows its own permission prompt first. That permission goes to the Windows tool powercfg, not to Daybreak.'),
    h('p', null, blocked ? 'To make a report on another PC:' : 'To make the report yourself instead:'),
    h('ol', null,
      h('li', null, 'Open Start, type cmd, right-click Command Prompt and choose “Run as administrator”.'),
      h('li', null, 'Run this command:', h('pre', { class: 'command', tabindex: 0 }, COMMAND), button('Copy command', async () => {
        try { await navigator.clipboard.writeText(COMMAND); app.say('Command copied.') } catch { app.say('The command could not be copied. Select it and press Ctrl+C.', true) }
      })),
      h('li', null, 'Come back here and import sleepstudy.xml from your desktop. If your desktop is in OneDrive, look in your user folder’s Desktop instead. You can delete the file afterwards.')),
    h('p', null, 'Only PCs with Modern Standby produce this report. Type powercfg /a to see whether yours lists “Standby (S0 Low Power Idle)”.'))
}

export async function start(): Promise<Node[]> {
  const desktop = state.caps.has_battery === false
  const card = (title: string, text: string, action: (Node | null)[], more?: Node) => h('article', null, h('h2', null, title), h('p', null, text), h('div', { class: 'actions' }, action), more)
  const standbyNote = state.caps.modern_standby === false
    ? h('p', { class: 'muted' }, 'Daybreak checked this PC: Modern Standby (S0 Low Power Idle) is not available, so SleepStudy will not produce a useful battery report.')
    : state.caps.modern_standby === true
      ? h('p', { class: 'muted' }, 'Daybreak checked this PC: Modern Standby is supported.')
      : null
  const sleep = card('Look at last night', 'See battery drain from the Windows sleep report and compare it with similar nights. Daybreak reads the report on this PC and does not keep the file.',
    [captureButton(desktop ? 'plain' : 'primary'), button('Import sleep report', pickReport, desktop || state.caps.modern_standby !== false ? 'plain' : 'primary')], standbyNote ? h('div', null, standbyNote, howToGetReport()) : howToGetReport())
  const menu = card('Time a right-click menu', 'Measure one classic menu handler in a separate process that Daybreak stops if it hangs.',
    [button('Test a menu', () => app.go('menu', { workspace: 'real' }), desktop ? 'primary' : 'plain')])
  const sample = card('Explore the sample', 'See a finished investigation. All of its values are made up and it stays separate from your data.',
    [button('Open sample', () => app.go('morning', { workspace: 'sample', caseId: null }))])
  return [
    hero('Start', 'What changed between closing the lid and getting back to work?', desktop ? 'This PC has no battery, so start with a menu test.' : 'Start with a sleep report or a menu test. Each one works without the other.'),
    h('section', { class: 'grid three' }, desktop ? [menu, sleep, sample] : [sleep, menu, sample]),
  ]
}

function empty(title: string): Node[] {
  return [heading(title, 'No nights are stored yet. Get a Windows sleep report, or open the sample to see what this looks like.'),
    h('section', { class: 'body' }, h('div', { class: 'actions' }, captureButton('primary'), button('Import sleep report', pickReport, state.caps.modern_standby === false ? 'primary' : 'plain'), button('Open sample', () => app.go(state.view, { workspace: 'sample', caseId: null }))), howToGetReport())]
}
function nightNav(m: Morning) {
  const to = (id: number | null, label: string) => button(label, () => app.go(state.view, { caseId: id }), 'plain', { disabled: id === null })
  return h('div', { class: 'actions' }, to(m.older, '← Previous night'), to(m.newer, 'Next night →'))
}

export async function morning(): Promise<Node[]> {
  const m = await api.morning(state.workspace, state.caseId)
  if (!m) return empty('Morning report')
  return [
    hero(`${m.date} · ${m.window} · ${m.power}`, m.headline, m.summary, ...(m.newer_short_sleep ? [h('p', { class: 'small' }, m.newer_short_sleep)] : [])),
    h('section', { class: 'grid' },
      finding('Battery during sleep', m.sleep, button('Open SleepLens', () => app.go('sleep', { caseId: m.case_id }))),
      finding('Menu test after waking', m.menu, button(m.probes.length ? 'Open menu timings' : 'Test a menu', () => app.go('menu')))),
    h('section', { class: 'body' },
      h('h2', null, 'Test one thing at a time'),
      h('p', null, 'These two findings are separate. Neither shows that one caused the other.'),
      h('div', { class: 'actions' }, button('Plan a retest', () => app.go('retest'), 'primary'), button('Export report', () => exportCase(m))),
      nightNav(m),
      limits(...(state.workspace === 'sample' ? ['Everything here is made up. Cloud Box is not a real product.'] : []), 'Battery figures come from the Windows sleep report. Daybreak did not measure them.', ...MENU_LIMITS)),
  ]
}

const STATE_NAMES: Record<string, string> = { awake: 'Awake', screen_off: 'Screen off', sleep: 'Sleep', hibernate: 'Hibernate', off: 'Off', unknown: 'Not recognised' }

function batteryChart(m: Morning) {
  const total = m.intervals.reduce((s, i) => s + i.hours + i.gap_before_min / 60, 0)
  const levels = m.intervals.flatMap((i) => [i.start_pct, i.end_pct]).filter((v) => v !== null)
  if (!levels.length || total <= 0) return h('p', null, 'The report has no battery levels to draw.')
  const top = Math.min(100, Math.ceil((Math.max(...levels) + 1) / 5) * 5)
  const low = Math.max(0, Math.floor((Math.min(...levels) - 1) / 5) * 5)
  const y = (v: number) => 100 - (100 * (v - low)) / (top - low)
  const lines: SVGElement[] = []
  const band = h('div', { class: 'band' })
  let x = 0
  for (const i of m.intervals) {
    if (i.gap_before_min > 0) {
      const w = (100 * i.gap_before_min) / 60 / total
      const gap = h('span', { class: 'seg gap' })
      gap.style.width = `${w}%`
      band.append(gap)
      x += w
    }
    const w = (100 * i.hours) / total
    if (i.start_pct !== null && i.end_pct !== null) lines.push(svg('line', { x1: x, x2: x + w, y1: y(i.start_pct), y2: y(i.end_pct), 'vector-effect': 'non-scaling-stroke' }))
    const seg = h('span', { class: `seg ${i.state}` }, w > 12 ? STATE_NAMES[i.state] : '')
    seg.style.width = `${w}%`
    band.append(seg)
    x += w
  }
  const grid = [0, 50, 100].map((g) => svg('line', { class: 'guide', x1: 0, x2: 100, y1: g, y2: g, 'vector-effect': 'non-scaling-stroke' }))
  return h('figure', { class: 'chart', 'aria-label': 'Battery level by interval. The table below has the same values.' },
    h('div', { class: 'axis', 'aria-hidden': 'true' }, h('span', null, `${top}%`), h('span', null, `${num((top + low) / 2)}%`), h('span', null, `${low}%`)),
    h('div', { class: 'area', 'aria-hidden': 'true' }, svg('svg', { viewBox: '0 0 100 100', preserveAspectRatio: 'none' }, ...grid, ...lines) as unknown as Node, band,
      h('div', { class: 'row small' }, h('span', null, m.intervals[0]!.from), h('span', null, m.intervals.at(-1)!.to))),
    h('figcaption', null, 'Lines join the start and end levels Windows reported for each interval. Nothing is known about the path between them.'))
}

export async function sleep(): Promise<Node[]> {
  const m = await api.morning(state.workspace, state.caseId)
  if (!m) return empty('SleepLens')
  const active = m.intervals.flatMap((i) => i.activities.map((a) => ({ i, a })))
  const signed = (v: number | null, unit: string) => (v === null ? 'Not reported' : v === 0 ? `0 ${unit}` : `${v > 0 ? '−' : '+'}${num(Math.abs(v))} ${unit}`)
  return [
    heading('SleepLens', `${m.date} · ${m.window} · ${m.length} · ${m.power}`),
    h('section', { class: 'grid' },
      h('article', { class: 'wide' },
        h('div', { class: 'row' }, h('h2', null, 'Battery by interval'), tag(m.start_pct === null ? 'Unavailable' : 'Reported by Windows')),
        m.biggest_drop ? h('p', null, m.biggest_drop) : null, batteryChart(m),
        table('Intervals in this night', ['Time', 'State', 'Power', 'Battery', 'Change', 'Energy', 'Low power (software)', 'Low power (hardware)'],
          m.intervals.map((i) => [`${i.from} – ${i.to}`, STATE_NAMES[i.state], i.on_ac === null ? 'Not stated' : i.on_ac ? 'Plugged in' : 'Battery', i.start_pct === null && i.end_pct === null ? 'Not reported' : `${pct(i.start_pct)} → ${pct(i.end_pct)}`,
            signed(i.drop_pct, 'pts'), signed(i.drop_mwh, 'mWh'), pct(i.sw_low_power_pct), pct(i.hw_low_power_pct)]), true),
        m.intervals.some((i) => i.gap_before_min > 0) ? h('p', null, 'The report leaves part of this night uncovered. Those gaps are hatched in the chart.') : null),
      finding('Compared with similar nights', m.sleep),
      h('article', null, h('h2', null, 'Nights used'),
        h('p', null, 'Matches use the same PC, sleep mode and session rules, with usable battery readings in the previous 30 days and a duration within 25% of this night. Five matches are needed for a median.'),
        m.matches.length ? table('Similar nights', ['Night ending', 'Length', 'Drain', 'Windows'], m.matches.map((x) => [x.date, `${num(x.hours)} h`, `${num(x.pct_per_hour, 2)} pts/h`, x.os_differs ? 'Different build' : 'Same build']), true) : h('p', null, 'No similar nights are stored.'),
        m.excluded_text.length ? h('p', null, `Left out: ${m.excluded_text.join('; ')}.`) : null,
        m.excluded_nights?.length ? h('details', null, h('summary', null, 'Why individual nights were left out'),
          table('Excluded nights', ['Night ending', 'Reason'], m.excluded_nights, true)) : null,
        m.comparison.mwh_per_hour !== null ? h('p', null, `Energy: ${num(m.comparison.mwh_per_hour)} mWh per hour on this night. It is shown apart from the percentage because the two can disagree.`) : null),
      h('article', { class: 'wide' }, h('h2', null, 'Activity Windows reported'),
        h('p', null, 'Each row covers one interval; “On similar nights” shows how many matching nights listed the item and, for the nights that did, its median share of the whole night. Shares are time active, not energy used. Windows lists only its top items, so not being listed does not mean an item was inactive. The last column says where you could look, not what went wrong.'),
        active.length ? table('Reported activity', ['Name', 'Interval', 'Active for', 'Share of interval', 'On similar nights', 'Type', 'What to check'], active.map(({ i, a }) => [a.name, `${i.from} – ${i.to}`, a.active_ms === null ? 'Not reported' : `${num(a.active_ms / 60000)} min`, a.active_percent === null ? 'Not reported' : `${num(a.active_percent)}%`, a.similar_text, a.kind, a.check]), true)
          : h('p', null, 'The report lists no activity for this night.'))),
    h('section', { class: 'body' }, nightNav(m),
      details('Fields read from the report', table('Source fields', ['Interval', 'Element', 'Entry reason', 'Exit reason'], m.intervals.map((i) => [`${i.from} – ${i.to}`, i.source, i.entry_reason ?? 'Not reported', i.exit_reason ?? 'Not reported'])), h('p', null, `Windows build: ${m.os_build ?? 'not reported'}.`)),
      limits('A night is screen-off, sleep and hibernate time, joined across gaps of up to 2 minutes and awake periods of up to 5 minutes.',
        'Similar means the same PC, on battery throughout, the same sleep mode and a length within 25%, from the previous 30 days. A median needs five of them.', 'Reported activity does not show what used the battery. Windows lists only its top items, so not being listed does not mean an item was inactive.')),
  ]
}

function breakdown(p: Probe) {
  return bars([['Create handler', p.activation_us], ['Initialize', p.initialization_us], ['Build menu', p.construction_us]].filter((x): x is [string, number] => x[1] !== null).map(([label, v]) => ({ label, text: ms(v), value: v, comparison: false })))
}
function pairs(r: Pairs, first = 'First', second = 'Second') {
  return h('div', { class: 'pairs' }, h('div', { class: 'row' }, h('p', null, r.text), tag(r.evidence)),
    r.pairs.length ? table('Pairs', [first, 'Total', second, 'Total', `${first} minus ${second.toLowerCase()}`], r.pairs.map((p) => [`${day(p.first)} ${p.first.time}`, p.first.total_us === null ? p.first.outcome : ms(p.first.total_us), `${day(p.second)} ${p.second.time}`, p.second.total_us === null ? p.second.outcome : ms(p.second.total_us), p.difference]), true) : null,
    r.excluded.length ? details(`${r.excluded.length} left out`, h('ul', null, r.excluded.map((x) => h('li', null, x)))) : null)
}

async function redrawAndFocus(id: string) {
  await app.refresh()
  document.getElementById(id)?.focus()
}

/** Runs one probe with a Cancel button and hands back the result. */
async function runWith(holder: HTMLElement, trigger: HTMLButtonElement, request: Parameters<typeof api.runProbe>[0]) {
  trigger.disabled = true
  const cancel = button('Cancel test', () => attempt(api.cancelProbe))
  holder.replaceChildren(h('p', { role: 'status' }, 'Testing. Daybreak stops the handler after 10 seconds.'), cancel)
  cancel.focus()
  const p = await attempt(() => api.runProbe(request))
  holder.replaceChildren()
  if (!p) trigger.disabled = false // otherwise the page is redrawn with a new button
  return p
}

export async function menu(): Promise<Node[]> {
  const isSample = state.workspace === 'sample'
  const all = await api.history(state.workspace)
  const probes = [...all.loose, ...all.entries.flatMap((e) => e.probes)].sort((a, b) => b.started_utc - a.started_utc || b.id - a.id)
  const ok = probes.filter((p) => p.status === 'completed')
  const other = probes.filter((p) => p.status !== 'completed')
  const shown = (isSample ? ok.find((p) => p.id === [...ok].sort((a, b) => day(a) === day(ok[0]!) && day(b) === day(ok[0]!) ? a.started_utc - b.started_utc : b.started_utc - a.started_utc)[0]?.id)  : probes[0]) ?? null

  let test: Node
  if (isSample) test = sampleOnly('Menu tests run real handlers.')
  else if (menuBlocked()) test = h('p', { class: 'note' }, menuBlocked())
  else {
    const holder = h('div', { class: 'actions' })
    let busy = false
    const syncRun = () => { run.disabled = busy || picker?.value() === null }
    const run = button('Run test', async () => {
      const choice = picker.value()
      if (!choice || busy) return
      busy = true
      const p = await runWith(holder, run, choice)
      busy = false
      if (!p) { syncRun(); return }
      await redrawAndFocus('run')
      app.say(p.outcome)
    }, 'primary', { id: 'run' })
    const picker = handlerPicker(syncRun)
    await picker.ready
    syncRun()
    test = h('div', null, picker.element, h('div', { class: 'actions' }, run), holder)
  }

  const chosen = new Set<number>()
  const outcome = h('div')
  const compare = button('Compare two tests', async () => {
    const [a, b] = [...chosen].sort((x, y) => probes.findIndex((p) => p.id === y) - probes.findIndex((p) => p.id === x))
    const r = await attempt(() => api.compareProbes(state.workspace, a!, b!))
    if (r) outcome.replaceChildren(pairs(r))
  }, 'plain', { disabled: true })
  const pick = (p: Probe) => {
    const box = h('input', { type: 'checkbox', 'aria-label': `Compare the ${p.time} test of ${p.handler_name}` })
    box.addEventListener('change', () => { box.checked ? chosen.add(p.id) : chosen.delete(p.id); compare.disabled = chosen.size !== 2 })
    return box
  }
  return [
    heading('MenuBench', 'Time one classic right-click menu handler on a file, a folder, a drive or the desktop.'),
    h('section', { class: 'grid' },
      h('article', null, h('h2', null, 'Choose a test'), test),
      h('article', null, shown
        ? [h('div', { class: 'row' }, h('h2', null, isSample ? 'First test of the latest morning' : 'Latest result'), tag(shown.total_us === null ? 'Unavailable' : 'Measured')),
            h('p', { class: 'big' }, shown.total_us === null ? 'No total' : ms(shown.total_us)), h('p', null, `${shown.handler_name} on ${target(shown.fixture)}, ${day(shown)} ${shown.time}. ${shown.outcome}`), h('p', null, sinceResume(shown)), h('div', { class: 'plot' }, breakdown(shown))]
        : [h('h2', null, 'Result'), h('p', null, 'Run a test to see how long the handler takes to create, initialize and build its menu entries. Daybreak counts the entries. It never clicks one.')])),
    h('section', { class: 'body' },
      h('h2', null, 'Completed tests'),
      ok.length ? [probeTable('Completed tests', ok, 'Compare', pick), h('div', { class: 'actions' }, compare), outcome] : h('p', null, 'None yet.'),
      h('h2', null, 'Stopped and failed tests'),
      other.length ? probeTable('Stopped and failed tests', other) : h('p', null, 'None.'),
      limits(...MENU_LIMITS, 'Test workers run without administrator rights and are closed after every test.')),
  ]
}

const REASONS: Record<string, string> = {
  missed_window: 'the 15-second window for a test was missed', desktop_locked: 'the PC was still locked', window_hidden: 'the Daybreak window was hidden or minimized',
  slept_again: 'the PC slept again', clock_changed: 'the clock changed', cancelled: 'you cancelled it', app_restarted: 'Daybreak was closed', probe_not_usable: 'a menu test gave no timing',
}
function armedText() {
  const a = state.caps.armed!
  const text = { armed: 'Ready. Put the PC to sleep when you like, and leave Daybreak open.', asleep: 'Waiting for the PC to wake.', running: 'Testing now.', complete: 'Finished.', unpaired: 'Stopped.',
    waiting: a.phase.slot === 1 ? 'First test done. The second runs 11 minutes after waking.' : 'The PC is awake. The first test runs 60 seconds after waking.' }
  return text[a.phase.state]
}

function experiment(e: Experiment, i: number, all: Experiment[]) {
  // Wake pairs of one handler are compared together, so only its newest card shows them.
  const shownAbove = e.kind === 'resume_pair' && all.slice(0, i).some((x) => x.kind === e.kind && x.state !== 'armed' && x.handler_id === e.handler_id)
  const isSample = state.workspace === 'sample'
  const title = e.kind === 'resume_pair' ? `After waking: ${e.handler_name}` : e.kind === 'night' ? 'Compare later nights' : `${e.changed_text}: ${e.handler_name}`
  const status = e.kind === 'resume_pair' ? { armed: 'Waiting', complete: 'Pair complete', unpaired: `Pair incomplete: ${REASONS[e.reason ?? ''] ?? 'not known'}` }[e.state] ?? e.state : `Started ${e.created}`
  const holder = h('div', { class: 'actions' })
  const run = (role: string, count: number) => {
    const id = `run-${e.id}-${role}`
    const b = button(`Run a “${role}” test (${count} so far)`, async () => {
      const list = await attempt(() => api.handlers(e.fixture!))
      const target = list?.find((x) => x.id === e.handler_id)
      if (!target) return app.say('This handler is no longer registered there.', true)
      if (!target.controlled) {
        const answer = await modal(`Run ${target.name}?`, [h('p', null, 'This runs code from another program. It can use the network or change files. A separate process limits hangs and crashes, but it is not a security barrier.')], [{ label: 'Do not run', value: '' }, { label: 'Run once', value: 'yes', kind: 'primary' }])
        if (answer !== 'yes') return
      }
      if (await runWith(holder, b, { handler_id: target.id, extension: e.fixture!, consent: target.controlled ? null : target.id, experiment_id: e.id, role })) await redrawAndFocus(id)
    }, 'plain', { id })
    return b
  }
  return h('article', { class: 'wide' },
    h('div', { class: 'row' }, h('h3', null, title), h('span', { class: 'small' }, status)),
    e.note ? h('p', null, `Your note: ${e.note}`) : null,
    e.kind === 'night' ? [h('p', null, `${e.changed_text}. First night: ${e.baseline ?? 'no longer stored'}`), e.nights.length ? h('ul', null, e.nights.map((n) => h('li', null, h('b', null, n.date), ` · ${n.text}`))) : h('p', null, 'No later nights yet. Import another report after the next night on battery.')] : null,
    e.kind === 'change' && !isSample && !menuBlocked() ? [h('p', null, `Run three “before” tests, make the change, then run three “after” tests. Right-click on: ${target(e.fixture!)}.`), h('div', { class: 'actions' }, run('before', e.before.length), run('after', e.after.length)), holder] : null,
    e.result && e.state !== 'armed' ? (shownAbove ? h('p', null, `${e.created}. Compared with the other wake tests of this handler above.`) : e.kind === 'change' ? pairs(e.result, 'Before', 'After') : pairs(e.result, 'Early test', 'Later test')) : null,
    isSample || e.state === 'armed' ? null : h('div', { class: 'actions' }, button('Delete this retest', async () => {
      if (!(await confirmDelete('Delete this retest?', 'Its menu tests stay in your history.'))) return
      await attempt(() => api.deleteExperiment(e.id))
      await app.refresh()
    })))
}

export async function retest(): Promise<Node[]> {
  const [list, hist] = await Promise.all([api.experiments(state.workspace), api.history(state.workspace)])
  const parts: Node[] = [heading('Retest', 'Change one thing, repeat the test, and compare like with like.')]
  if (state.workspace === 'sample') parts.push(h('section', { class: 'body' }, sampleOnly('New retests use your own PC.')))
  else {
    const blocked = menuBlocked()
    const wake = h('article', null, h('h2', null, 'Test after the next wake'))
    const change = h('article', null, h('h2', null, 'Test before and after a change'))
    if (state.caps.armed) wake.append(h('p', { role: 'status' }, h('b', null, state.caps.armed.handler_name)), h('p', null, armedText()), h('div', { class: 'actions' }, button('Cancel this test', async () => { await attempt(api.disarm); await app.refresh() })))
    else if (!state.caps.wake_tests) wake.append(h('p', null, 'Windows did not let Daybreak watch for sleep, so this is unavailable.'))
    if (blocked) wake.append(h('p', { class: 'note' }, blocked))
    else {
      const arm = button('Test after next wake', async () => {
        const v = picker.value()
        if (v && (await attempt(() => api.arm(v.handler_id, v.extension, v.consent))) !== undefined) await app.refresh()
      }, 'primary')
      const why = h('select', { id: 'change' }, state.caps.changes.map(([id, label]) => h('option', { value: id }, label)))
      const note = h('input', { id: 'note', type: 'text', maxlength: 200, autocomplete: 'off' })
      const create = button('Start a before-and-after test', async () => {
        const c = picker.choice()
        if (c && (await attempt(() => api.createExperiment({ kind: 'change', changed: why.value, note: note.value, handler_id: c.id, extension: state.extension, baseline_case: null }))) !== undefined) await app.refresh()
      })
      let choice: { id: string } | null = null
      let pickerReady = false
      const base = handlerPicker((x) => { choice = x; arm.disabled = !pickerReady || base.value() === null; create.disabled = !x })
      pickerReady = true
      const picker = { value: () => base.value(), choice: () => choice }
      await base.ready
      arm.disabled = base.value() === null
      parts.push(h('section', { class: 'grid' }, h('article', { class: 'wide' }, h('h2', null, 'Handler to test'), base.element)))
      if (!state.caps.armed && state.caps.wake_tests) wake.append(h('p', null, 'Daybreak tests this handler 60 seconds and 11 minutes after the PC wakes. Leave Daybreak open and sign in within a minute. It never wakes the PC. If a test is missed, it is not repeated.'), h('div', { class: 'actions' }, arm))
      change.append(h('div', { class: 'fields' }, h('label', { for: 'change' }, 'What will change?', why), h('label', { for: 'note' }, 'Note for yourself (optional)', note)), h('div', { class: 'actions' }, create))
    }
    const nights = hist.entries.filter((e) => e.rate !== null)
    const night = h('article', { class: 'wide' }, h('h2', null, 'Compare later nights'))
    if (nights.length) {
      const base = h('select', { id: 'base' }, nights.map((n) => h('option', { value: n.case_id }, `${n.date} · ${num(n.rate!, 2)} pts/h`)))
      if (nights.some((n) => n.case_id === state.caseId)) base.value = String(state.caseId)
      const what = h('select', { id: 'night-change' }, state.caps.changes.filter(([id]) => ['settings', 'windows_update', 'nothing'].includes(id)).map(([id, label]) => h('option', { value: id }, label)))
      const note = h('input', { id: 'night-note', type: 'text', maxlength: 200, autocomplete: 'off' })
      night.append(h('p', null, 'Pick a night, change one thing, then import another report after a similar night on battery.'),
        h('div', { class: 'fields' }, h('label', { for: 'base' }, 'First night', base), h('label', { for: 'night-change' }, 'What will change?', what), h('label', { for: 'night-note' }, 'Note for yourself (optional)', note)),
        h('div', { class: 'actions' }, button('Follow this night', async () => {
          if ((await attempt(() => api.createExperiment({ kind: 'night', changed: what.value, note: note.value, handler_id: null, extension: null, baseline_case: Number(base.value) }))) !== undefined) await app.refresh()
        })))
    } else night.append(h('p', null, 'Import a sleep report with at least one night on battery first.'))
    parts.push(h('section', { class: 'grid' }, wake, blocked ? null : change, night))
  }
  parts.push(h('section', { class: 'body' }, h('h2', null, state.workspace === 'sample' ? 'Sample retests' : 'Your retests'), list.length ? h('div', { class: 'stack' }, list.map(experiment)) : h('p', null, 'None yet.'),
    limits('One or two pairs are an observation. Three matching pairs are needed before Daybreak says whether a difference repeats.', 'A pair counts only if the handler version, right-clicked item, power, network state and Windows build match, apart from the one thing you said you changed.',
      'Differences under 20 ms are called unclear. That limit is an assumption, not a measured property of your PC.', 'A test that timed out stays in the comparison as “at least” that long.')))
  return parts
}

const TAGS: Record<string, string> = { high_drain: 'Drain above similar nights', menu_problem: 'Menu test stopped or failed', no_figure: 'No drain figure', short_sleep: 'Short sleep' }
let filter = ''

function drainChart(points: TrendPoint[], otherPcs: boolean) {
  if (points.length < 2) return null
  const H = 150
  const maxRate = Math.max(...points.map((p) => p.rate), 0)
  const top = maxRate <= 0 ? 1 : maxRate <= 5 ? Math.ceil(maxRate * 1.1 * 2) / 2 : maxRate <= 20 ? Math.ceil(maxRate * 1.1) : Math.ceil((maxRate * 1.1) / 5) * 5
  const t0 = points[0]!.resume_utc
  const span = points.at(-1)!.resume_utc - t0
  const dense = points.length > 40
  const r = dense ? 3 : 4
  const d = dense ? 5 : 6
  const xPct = (p: TrendPoint, i: number) => (span > 0 ? (p.resume_utc - t0) / span : i / (points.length - 1)) * 100
  const yPx = (rate: number) => H - (H * Math.max(0, Math.min(rate, top))) / top
  // Nested <svg> at percentage x keeps circular/diamond markers unstretched at any viewport width.
  const dot = (p: TrendPoint, i: number) => {
    const title = svg('title', {})
    title.textContent = `${p.date}: ${num(p.rate, 2)} pts/h${p.high_drain ? ' (above similar nights)' : ''}`
    const shape = p.high_drain
      ? svg('polygon', { class: 'dot high', points: `0,${-d} ${d},0 0,${d} ${-d},0` }, title)
      : svg('circle', { class: 'dot', cx: 0, cy: 0, r }, title)
    return svg('svg', { x: `${xPct(p, i).toFixed(3)}%`, y: yPx(p.rate).toFixed(2), overflow: 'visible' }, shape)
  }
  const indexed = points.map((p, i) => [p, i] as const)
  const dots = [...indexed.filter(([p]) => !p.high_drain), ...indexed.filter(([p]) => p.high_drain)].map(([p, i]) => dot(p, i))
  const grid = [0, H / 2, H].map((y) => svg('line', { class: 'guide', x1: '0%', x2: '100%', y1: y, y2: y }))
  const key = (shape: SVGElement, text: string) =>
    h('span', { class: 'legend-item' }, svg('svg', { class: 'legend-icon', width: 14, height: 14, viewBox: '-7 -7 14 14', 'aria-hidden': 'true' }, shape) as unknown as Node, text)
  const hasHigh = points.some((p) => p.high_drain)
  const hasRise = points.some((p) => p.rate < 0)
  const note = [
    'Positioned by date.',
    otherPcs ? 'Showing the latest PC only; sleeps from other PCs are in the list below.' : '',
    hasRise ? 'A small reported battery rise is plotted at 0.' : '',
  ].filter(Boolean).join(' ')
  return h('article', { class: 'trend-card' },
    h('h2', null, 'Drain over time'),
    h('figure', { class: 'chart trend', 'aria-label': 'Battery drain over time in percentage points per hour for sleeps of 3 hours or longer. The list below has the same values.' },
      h('div', { class: 'axis', 'aria-hidden': 'true' }, h('span', null, `${num(top)} pts/h`), h('span', null, `${num(top / 2)} pts/h`), h('span', null, '0 pts/h')),
      h('div', { class: 'area', 'aria-hidden': 'true' },
        h('div', { class: 'trend-plot' }, svg('svg', { class: 'trend-svg' }, ...grid, ...dots) as unknown as Node),
        h('div', { class: 'row small trend-dates' }, h('span', null, points[0]!.date), h('span', null, points.at(-1)!.date))),
      h('figcaption', null,
        h('span', { class: 'legend' },
          key(svg('circle', { class: 'dot', cx: 0, cy: 0, r: 4 }), 'Sleep of 3 hours or longer'),
          hasHigh ? key(svg('polygon', { class: 'dot high', points: '0,-6 6,0 0,6 -6,0' }), 'Drain above similar nights') : null),
        h('span', null, note))))
}

export async function history(): Promise<Node[]> {
  const isSample = state.workspace === 'sample'
  const { entries, loose, trend, trend_other_pcs } = await api.history(state.workspace)
  const chosen = new Set<number>()
  const outcome = h('div', { 'aria-live': 'polite' })
  const compare = button('Compare two nights', async () => {
    const [a, b] = [...chosen].sort((x, y) => entries.findIndex((e) => e.case_id === y) - entries.findIndex((e) => e.case_id === x))
    const r = await attempt(() => api.compareCases(state.workspace, a!, b!))
    if (!r) return
    const rate = (m: Morning) => (m.comparison.pct_per_hour === null ? 'No figure' : `${num(m.comparison.pct_per_hour, 2)} pts/h`)
    outcome.replaceChildren(h('article', null, h('h3', null, 'Two nights compared'), h('p', null, r.text), table('Two nights compared', ['', r.a.date, r.b.date], [
      ['Length', r.a.length, r.b.length], ['Power', r.a.power, r.b.power], ['Battery', `${pct(r.a.start_pct)} → ${pct(r.a.end_pct)}`, `${pct(r.b.start_pct)} → ${pct(r.b.end_pct)}`], ['Drain', rate(r.a), rate(r.b)],
      ['Menu test', r.a.menu.value, r.b.menu.value], ['Windows build', r.a.os_build ?? 'Not reported', r.b.os_build ?? 'Not reported']], true)))
  }, 'plain', { disabled: true })
  const entry = (e: Entry) => {
    const label = `${e.date}, ${e.window}`
    const box = h('input', { type: 'checkbox', 'aria-label': `Compare ${label}` })
    box.addEventListener('change', () => { box.checked ? chosen.add(e.case_id) : chosen.delete(e.case_id); compare.disabled = chosen.size !== 2 })
    return h('article', { class: 'entry' },
      h('div', { class: 'row' }, h('h3', null, e.date), h('span', null, e.tags.map((t) => h('span', { class: 'tag plain-tag' }, TAGS[t])))),
      h('p', null, `${e.window} · ${e.length} · ${e.power}${e.drop ? ` · ${e.drop}` : ''}${e.rate === null ? '' : ` · ${num(e.rate, 2)} pts/h`}`),
      e.probes.length ? h('p', null, `${e.probes.length} menu ${e.probes.length === 1 ? 'test' : 'tests'} after waking`) : null,
      h('div', { class: 'actions' }, button('Open', () => app.go('morning', { caseId: e.case_id }), 'plain', { 'aria-label': `Open ${label}` }), button('Export', () => exportCase(e), 'plain', { 'aria-label': `Export ${label}` }),
        isSample ? null : button('Delete', async () => {
          const extra = e.probes.length ? ` and its ${e.probes.length} menu ${e.probes.length === 1 ? 'test' : 'tests'}` : ''
          if (!(await confirmDelete('Delete this night?', `This removes ${e.date}${extra} from this PC.`))) return
          await attempt(() => api.deleteCase(e.case_id))
          await app.go('history', { caseId: null })
          app.say('Night deleted.')
        }, 'plain', { 'aria-label': `Delete ${label}` }), h('label', { class: 'check inline' }, box, 'Compare')))
  }
  const holder = h('div', { class: 'stack' })
  const count = h('p', { class: 'small', role: 'status', 'aria-live': 'polite' })
  const show = () => {
    chosen.clear()
    compare.disabled = true
    const some = entries.filter((e) => !filter || (filter === 'long' ? !e.tags.includes('short_sleep') : e.tags.includes(filter)))
    count.textContent = entries.length ? `Showing ${some.length} of ${entries.length} ${entries.length === 1 ? 'night' : 'nights'}.` : ''
    holder.replaceChildren(...(some.length ? some.map(entry) : [h('p', null, entries.length ? 'No nights match this filter.' : 'No nights are stored yet.')]))
  }
  const filters = h('select', { id: 'filter' }, h('option', { value: '' }, 'All nights'), h('option', { value: 'long' }, '3 hours or longer'), Object.entries(TAGS).map(([v, l]) => h('option', { value: v }, l)))
  filters.value = filter
  filters.addEventListener('change', () => { filter = filters.value; show() })
  show()
  const keep = h('select', { id: 'keep' }, [7, 30, 90].map((d) => h('option', { value: d }, `${d} days`)))
  keep.value = String(state.caps.retention_days)
  keep.addEventListener('change', async () => {
    const days = Number(keep.value)
    if (days < state.caps.retention_days && (await modal('Keep less history?', [h('p', null, `Anything older than ${days} days will be deleted now. You cannot undo it.`)], [{ label: 'Keep as it is', value: '' }, { label: `Delete older than ${days} days`, value: 'yes', kind: 'danger' }])) !== 'yes') {
      keep.value = String(state.caps.retention_days)
      return
    }
    await attempt(() => api.setRetention(days))
    await app.refresh()
  })
  return [
    heading('History', isSample ? 'Sample nights. They are made up and cannot be changed.' : 'Everything Daybreak has stored, on this PC only.'),
    h('section', { class: 'body' },
      drainChart(trend, trend_other_pcs),
      h('div', { class: 'fields' }, h('label', { for: 'filter' }, 'Show', filters)), count, holder, h('div', { class: 'actions' }, compare, isSample ? null : [captureButton(), button('Import sleep report', pickReport)]), outcome,
      loose.length ? [h('h2', null, 'Menu tests without a stored night'), probeTable('Menu tests without a stored night', loose, '', isSample ? undefined : (p) => button('Delete', async () => { if (await confirmDelete('Delete this test?', `This removes the ${p.time} test of ${p.handler_name}.`)) { await attempt(() => api.deleteProbe(p.id)); await app.refresh() } }, 'plain', { 'aria-label': `Delete the ${p.time} test` }))] : null,
      isSample ? null : [h('h2', null, 'Storage'), h('div', { class: 'fields' }, h('label', { for: 'keep' }, 'Keep history for', keep)),
        h('p', null, 'Daybreak stores nights, tests and your notes. It does not store the report file, your PC name or file locations. Daybreak sends none of it anywhere.'),
        h('div', { class: 'actions' }, button('Delete everything', async () => {
          if (!(await confirmDelete('Delete all Daybreak history?', 'This removes every night, test and note from this PC, and cancels a waiting test. Reports you exported are not touched.', 'Delete everything'))) return
          if ((await attempt(async () => { await api.clearAll(); return true }))) { await app.go('history', { caseId: null }); app.say('Everything was deleted.') }
        }, 'danger'))]),
  ]
}
