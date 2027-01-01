import { listen } from '@tauri-apps/api/event'
import { api } from './api'
import { button, h } from './dom'
import * as screens from './screens'
import { app, state, type View } from './state'

const VIEWS: [View, string, () => Promise<Node[]>][] = [
  ['start', 'Start', screens.start], ['morning', 'Morning report', screens.morning], ['sleep', 'SleepLens', screens.sleep],
  ['menu', 'MenuBench', screens.menu], ['retest', 'Retest', screens.retest], ['history', 'History', screens.history],
]
const nav = h('nav', { 'aria-label': 'Main' })
const main = h('main', { id: 'main', tabindex: -1 })
const badge = h('div', { class: 'badge' })
const toast = h('div', { class: 'toast', role: 'status', 'aria-live': 'polite', hidden: true })
let timer = 0
let turn = 0

// Errors, and anything marked `keep`, stay until they are dismissed.
app.say = (message, bad = false, keep = bad) => {
  window.clearTimeout(timer)
  toast.className = bad ? 'toast bad' : 'toast'
  toast.setAttribute('role', bad ? 'alert' : 'status')
  toast.replaceChildren(h('span', null, message), button('Dismiss', () => { toast.hidden = true }))
  toast.hidden = false
  if (!keep) timer = window.setTimeout(() => { toast.hidden = true }, 9000)
}

async function render(moveFocus: boolean) {
  const mine = ++turn
  let content: Node[]
  try {
    state.caps = await api.capabilities()
    content = await VIEWS.find((v) => v[0] === state.view)![2]()
  } catch (e) {
    content = [h('section', { class: 'body' }, h('h1', { tabindex: -1 }, 'This page could not be shown'), h('p', null, typeof e === 'string' ? e : 'Daybreak ran into a problem. Try again, or restart it.'), button('Try again', () => app.refresh()))]
    if (typeof e !== 'string') console.error(e)
  }
  if (mine !== turn) return // a newer page was asked for meanwhile
  const sample = state.workspace === 'sample'
  const label = VIEWS.find(([id]) => id === state.view)![1]
  document.title = sample ? `${label} - Sample data - Daybreak` : `${label} - Daybreak`
  document.body.classList.toggle('sample', sample)
  badge.replaceChildren(...(sample ? [h('strong', null, 'Sample data'), button('Back to my data', () => app.go('start', { workspace: 'real', caseId: null }))] : [h('span', null, 'Your data, on this PC only')]))
  nav.replaceChildren(...VIEWS.map(([id, label]) => button(label, () => app.go(id), 'tab', { 'aria-current': state.view === id ? 'page' : null })))
  main.replaceChildren(...content)
  if (moveFocus) {
    window.scrollTo(0, 0)
    main.querySelector('h1')?.focus()
  }
}
app.go = async (view, change = {}) => {
  Object.assign(state, change, { view })
  await render(true)
}
app.refresh = () => render(false)

document.querySelector('#app')!.replaceChildren(
  h('a', { class: 'skip', href: '#main' }, 'Skip to content'),
  h('header', null, h('span', { class: 'brand' }, h('b', { 'aria-hidden': 'true' }, '◒'), 'Daybreak'), badge), nav, main, toast)

await listen('changed', () => {
  // Never redraw under an open dialog or while someone is typing or choosing.
  const busy = document.querySelector('dialog') || document.activeElement?.matches('input, select')
  if (!busy && ['morning', 'menu', 'retest'].includes(state.view)) void app.refresh()
})
const first = await api.morning('real', null).catch(() => null)
await app.go(first ? 'morning' : 'start')
