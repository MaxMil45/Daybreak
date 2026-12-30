type Child = Node | string | number | null | undefined | false | Child[]
type Props = Record<string, unknown>

/** Builds an element. Text always goes in as text, never as HTML. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props?: Props | null, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag)
  for (const [key, value] of Object.entries(props ?? {})) {
    if (value === null || value === undefined || value === false) continue
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value as EventListener)
    else if (key === 'value') (el as HTMLInputElement).value = String(value)
    else el.setAttribute(key, value === true ? '' : String(value))
  }
  add(el, children)
  return el
}
function add(el: Element, children: Child[]) {
  for (const c of children) {
    if (Array.isArray(c)) add(el, c)
    else if (c !== null && c !== undefined && c !== false) el.append(c instanceof Node ? c : String(c))
  }
}

const SVG = 'http://www.w3.org/2000/svg'
export function svg(tag: string, props: Record<string, string | number>, ...children: Element[]): SVGElement {
  const el = document.createElementNS(SVG, tag)
  for (const [k, v] of Object.entries(props)) el.setAttribute(k, String(v))
  el.append(...children)
  return el
}

/** `rows` hold cells; the first cell of each row is its header. */
export function table(caption: string, heads: string[], rows: Child[][], hideCaption = false): HTMLElement {
  return h('div', { class: 'scroll', tabindex: 0, role: 'region', 'aria-label': caption },
    h('table', null,
      h('caption', { class: hideCaption ? 'sr' : null }, caption),
      h('thead', null, h('tr', null, heads.map((t) => h('th', { scope: 'col' }, t)))),
      h('tbody', null, rows.map((r) => h('tr', null, r.map((c, i) => (i === 0 ? h('th', { scope: 'row' }, c) : h('td', null, c))))))))
}

export function details(title: string, ...children: Child[]) {
  return h('details', null, h('summary', null, title), ...children)
}
export function button(label: Child, onclick: () => unknown, kind = 'plain', props: Props = {}) {
  return h('button', { type: 'button', class: kind, onclick, ...props }, label)
}

export async function confirmDelete(title: string, text: string, label = 'Delete') {
  return (await modal(title, [h('p', null, `${text} You cannot undo it.`)], [{ label: 'Keep it', value: '' }, { label, value: 'yes', kind: 'danger' }])) === 'yes'
}

/** A modal that resolves with the value of the button that closed it. */
export function modal(title: string, body: Child[], actions: { label: string; value: string; kind?: string }[]): Promise<string> {
  return new Promise((resolve) => {
    const opener = document.activeElement
    const box = h('dialog', { 'aria-labelledby': 'modal-title' },
      h('form', { method: 'dialog' }, h('h2', { id: 'modal-title' }, title), ...body,
        h('div', { class: 'actions' }, actions.map((a) => h('button', { value: a.value, class: a.kind ?? 'plain' }, a.label)))))
    box.addEventListener('close', () => {
      box.remove()
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus()
      resolve(box.returnValue)
    })
    document.body.append(box)
    box.showModal()
  })
}
