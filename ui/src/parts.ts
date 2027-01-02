import { api, type Bar, type Evidence, type Finding, type Handler, type Imported, type Morning, type Probe } from './api'
import { button, h, modal, svg, table } from './dom'
import { app, attempt, state } from './state'

export const num = (v: number, digits = 1) => String(Number(v.toFixed(Math.abs(v) >= 100 ? 0 : digits)))
export const ms = (us: number | null) => (us === null ? '–' : us < 50 ? '< 0.1 ms' : `${num(us / 1000)} ms`)
export const pct = (v: number | null) => (v === null ? 'Not reported' : `${num(v)}%`)

export function tag(evidence: Evidence) {
  return h('span', { class: `tag ${evidence.split(' ')[0]!.toLowerCase()}` }, evidence)
}

export function bars(list: Bar[]) {
  const top = Math.max(...list.map((b) => b.value), 0)
  return list.map((b) => {
    const fill = h('span', { class: b.comparison ? 'fill cool' : 'fill' })
    fill.style.width = `${top > 0 ? Math.max((100 * b.value) / top, 0.5) : 0}%`
    return h('div', { class: 'bar' }, h('div', { class: 'row' }, h('span', null, b.label), h('span', { class: 'n' }, b.text)), h('div', { class: 'track', 'aria-hidden': 'true' }, fill))
  })
}

export function finding(kicker: string, f: Finding, ...actions: Node[]) {
  return h('article', null,
    h('div', { class: 'row' }, h('h2', { class: 'kicker' }, kicker), tag(f.evidence)),
    h('p', { class: 'big' }, f.value), h('p', null, f.text), h('div', { class: 'plot' }, bars(f.bars)),
    h('p', { class: 'next' }, h('b', null, 'Next: '), f.next_step), actions.length ? h('div', { class: 'actions' }, actions) : null)
}

export function hero(kicker: string, title: string, text: string, ...extra: Node[]) {
  const sun = svg('svg', { viewBox: '0 0 240 145', 'aria-hidden': 'true' },
    svg('defs', {}, svg('linearGradient', { id: 'sun', x2: 0, y2: 1 }, svg('stop', { 'stop-color': '#ffe6ad' }), svg('stop', { offset: 1, 'stop-color': '#fa9168' }))),
    svg('circle', { cx: 138, cy: 120, r: 102, stroke: '#ffe3bc44', fill: 'none' }),
    svg('path', { d: 'M66 120a72 72 0 0 1 144 0', fill: 'url(#sun)' }),
    svg('path', { d: 'M0 119H240M42 128H225M78 137H180', stroke: '#ffe3bc99' }))
  return h('section', { class: 'hero' }, sun as unknown as Node, h('p', { class: 'kicker' }, kicker), h('h1', { tabindex: -1 }, title), h('p', { class: 'lead' }, text), ...extra)
}
export function heading(title: string, text: string) {
  return h('section', { class: 'heading' }, h('h1', { tabindex: -1 }, title), h('p', { class: 'lead' }, text))
}

export function sinceResume(p: Probe) {
  if (p.since_resume_ms === null) return 'Wake time not known'
  const s = Math.round(p.since_resume_ms / 1000)
  const t = s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}` : `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`
  return `${t} after waking${p.resume_verified ? '' : ' (wake time from the report)'}`
}
const conditions = (p: Probe) => [p.on_ac === null ? 'power not known' : p.on_ac ? 'plugged in' : 'on battery', p.network ?? 'network not known'].join(', ')
export const day = (p: Probe) => new Date(p.started_utc + p.offset_min * 60000).toLocaleDateString('en-GB', { timeZone: 'UTC', weekday: 'short', day: 'numeric', month: 'short' })

/** What was right-clicked: a file type as it is, a place by its name. */
export const target = (fixture: string) => (fixture.startsWith('.') ? fixture : (state.caps.file_types.find(([id]) => id === fixture)?.[1] ?? fixture))

export function probeTable(caption: string, probes: Probe[], extraHead = '', extra?: (p: Probe) => Node) {
  return table(caption, ['When', 'Handler', 'Opened on', 'Create', 'Initialize', 'Build menu', 'Total', 'Result', 'Conditions', ...(extra ? [extraHead] : [])],
    probes.map((p) => [`${day(p)} ${p.time}`, `${p.handler_name}${p.handler_version ? ` ${p.handler_version}` : ''}`, target(p.fixture), ms(p.activation_us), ms(p.initialization_us), ms(p.construction_us),
      ms(p.total_us), p.outcome, `${sinceResume(p)}; ${conditions(p)}`, ...(extra ? [extra(p)] : [])]), true)
}

export function limits(...lines: string[]) {
  return h('details', { class: 'limits' }, h('summary', null, 'Evidence and limits'), h('ul', null, lines.map((l) => h('li', null, l))))
}
export const MENU_LIMITS = [
  'Each test runs one classic handler in its own process. It does not measure how long File Explorer takes to open a menu, or the Windows 11 menu.',
  'A new process can still benefit from files Windows has cached.',
  'Times of separate handlers are never added together.',
]

async function showImported(r: Imported) {
  const plural = (n: number) => `${n} ${n === 1 ? 'night' : 'nights'}`
  const parts = [
    r.added ? `Added ${plural(r.added)}.` : r.nights_found ? 'No new nights in this report.' : 'This report has no sleep of 10 minutes or more.',
    r.already_known ? `${plural(r.already_known)} already stored.` : '',
    r.too_old ? `${plural(r.too_old)} older than your storage limit.` : '',
    ...r.warnings,
  ]
  app.say(parts.filter(Boolean).join(' '), false, r.warnings.length > 0)
  if (r.latest_case !== null) await app.go('morning', { workspace: 'real', caseId: r.latest_case })
}

let capturing = false
/** Has Windows make the report. Only Windows' own tool gets administrator rights. */
export async function captureReport() {
  if (capturing) return app.say('Windows is already making a report.')
  capturing = true
  app.say('Windows will ask for permission, then make the report. This can take a minute.', false, true)
  const r = await attempt(api.captureReport)
  capturing = false
  if (r === null) app.say('You did not give permission, so no report was made.')
  else if (r) await showImported(r)
}
/** Nothing where Windows cannot make a useful report. */
export const captureButton = (kind = 'plain') => (state.caps.modern_standby === false ? null : button('Get report from Windows', captureReport, kind))

export async function pickReport() {
  const input = h('input', { type: 'file', accept: '.xml,text/xml' })
  input.addEventListener('change', async () => {
    const file = input.files?.[0]
    if (!file) return
    if (file.size > 32 * 1024 * 1024) return app.say('This file is larger than 32 MB, so it was not read.', true)
    const r = await attempt(async () => api.importReport(new Uint8Array(await file.arrayBuffer())))
    if (r) await showImported(r)
  })
  input.click()
}

export async function exportCase(m: Pick<Morning, 'case_id'>) {
  const workspace = state.workspace
  const preview = h('pre', { tabindex: 0, 'aria-label': 'Report preview' })
  const names = h('input', { type: 'checkbox' })
  const load = async () => {
    const text = await attempt(() => api.exportPreview(workspace, m.case_id, names.checked))
    if (text !== undefined) preview.textContent = text
  }
  names.addEventListener('change', load)
  await load()
  const answer = await modal('Export this report', [
    h('p', null, 'This is the whole file. PC and user names, file paths and your notes are left out. Check it before you share it.'),
    h('label', { class: 'check' }, names, 'Include the names of activity Windows reported. These can name your own devices.'), preview,
  ], [{ label: 'Close', value: '' }, { label: 'Save as Markdown', value: 'save', kind: 'primary' }])
  if (answer === 'save' && (await attempt(() => api.saveExport(workspace, m.case_id, names.checked)))) app.say('Report saved.')
}

/** What to right-click, handler and consent. `value()` is null until the choice can be run. */
export function handlerPicker(onchange: (h: Handler | null) => void) {
  let handlers: Handler[] = []
  const consentBox = h('input', { type: 'checkbox' })
  const consent = h('label', { class: 'check warn' }, consentBox, h('span', null,
    'Run this handler on my PC. It is code from another program. It can use the network or change files while Windows builds a menu. A separate process limits hangs and crashes, but it is not a security barrier.'))
  const about = h('div', { class: 'about' })
  const types = h('select', { id: 'file-type' }, state.caps.file_types.map(([e, n]) => h('option', { value: e }, e.startsWith('.') ? `${n} (${e})` : n)))
  const list = h('select', { id: 'handler' })
  const skipped = h('div')
  types.value = state.extension
  const current = () => handlers.find((x) => x.id === list.value) ?? null
  const changed = () => onchange(current())
  const show = () => {
    const c = current()
    state.handler = c?.id ?? ''
    consentBox.checked = false
    consent.hidden = !c || c.controlled
    about.replaceChildren(...(c ? [h('p', null, c.controlled ? c.note : [`File: ${c.file_name ?? 'not known'}. `, `Version: ${c.version ?? 'not stated'}. `, `The file names its company as “${c.company ?? 'not stated'}”. Daybreak has not verified this.`]),
      c.registered_for.length ? h('p', null, `Registered for: ${c.registered_for.join(', ')}.`) : ''] : []))
    changed()
  }
  let loadTurn = 0
  let loading = false
  const load = async () => {
    const mine = ++loadTurn
    loading = true
    list.disabled = true
    state.extension = types.value
    if (mine > 1) changed()
    const found = (await attempt(() => api.handlers(types.value))) ?? []
    if (mine !== loadTurn) return
    loading = false
    list.disabled = false
    handlers = found
    const usable = handlers.filter((x) => !x.unsupported)
    const group = (label: string, some: Handler[]) => (some.length ? h('optgroup', { label }, some.map((x) => h('option', { value: x.id }, x.name))) : null)
    list.replaceChildren(...[group('Test handlers made for Daybreak', usable.filter((x) => x.controlled)), group('Installed on this PC', usable.filter((x) => !x.controlled))].filter((x) => x !== null))
    if (usable.some((x) => x.id === state.handler)) list.value = state.handler
    const no = handlers.filter((x) => x.unsupported)
    skipped.replaceChildren(...(no.length ? [h('details', null, h('summary', null, `${no.length} that cannot be tested`), h('ul', null, no.map((x) => h('li', null, h('b', null, x.name), ` · ${x.unsupported}`))))] : []))
    show()
  }
  types.addEventListener('change', load)
  list.addEventListener('change', show)
  consentBox.addEventListener('change', changed)
  const ready = load()
  return {
    ready,
    element: h('div', { class: 'picker' }, h('div', { class: 'fields' }, h('label', { for: 'file-type' }, 'Right-click on', types), h('label', { for: 'handler' }, 'Handler', list)), about, consent, skipped),
    value: () => {
      if (loading) return null
      const c = current()
      return c && (c.controlled || consentBox.checked) ? { handler_id: c.id, extension: types.value, consent: c.controlled ? null : c.id } : null
    },
  }
}

export function menuBlocked(): string | null {
  if (state.caps.elevated) return 'Daybreak is running as administrator, so it will not run menu tests. Close it and start it normally.'
  if (!state.caps.worker_ready) return 'The test worker is missing. Keep daybreak-worker.exe and the test handler files in the same folder as Daybreak.'
  return null
}
export function sampleOnly(what: string) {
  return h('div', { class: 'note' }, h('p', null, `${what} You are looking at sample data, so this is turned off.`), button('Switch to my data', () => app.go(state.view, { workspace: 'real', caseId: null })))
}
