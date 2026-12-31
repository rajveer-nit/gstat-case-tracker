import {invoke} from '@tauri-apps/api/core'
import {listen} from '@tauri-apps/api/event'
import {getCurrentWindow} from '@tauri-apps/api/window'
import {collected, entries, move, overall, preferences, sections, sort, themes,
  type Entry, type Mode, type Snapshot} from './watchlist'

interface Update { snapshot: Snapshot; busy: boolean }
interface Initial extends Update { autostart: boolean; pinned: boolean; preferences: string | null }

const el = (id: string) => document.getElementById(id)!
const search = document.querySelector('input')!
const dialog = document.querySelector('dialog')!
const output = document.querySelector('output')!
const download = el('download') as HTMLButtonElement
const number = new Intl.NumberFormat('en-IN')
const esc = (text: string) => text.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;')
const icon = (d: string) => `<svg aria-hidden="true" viewBox="0 0 24 24"><path d="${d}"/></svg>`

let snapshot: Snapshot = {revision: -1, rows: [], groups: []}
let prefs = preferences(null)
let autostart = true
let moving = false
let drag: {row: HTMLElement; target?: HTMLElement} | null = null
let pending: Update | undefined
let saving = Promise.resolve()
let timer = 0

function notify(message: unknown) {
  clearTimeout(timer)
  output.textContent = String(message)
  output.hidden = false
  timer = window.setTimeout(() => output.hidden = true, 4000)
}

function save() {
  const preferences = JSON.stringify(prefs)
  saving = saving.then(() => invoke<void>('save_preferences', {preferences})).catch(notify)
}

function toggle(keys: string[], id: string) {
  if (keys.includes(id)) keys.splice(keys.indexOf(id), 1)
  else keys.push(id)
}

function htmlRow(row: Entry, child = false): string {
  const name = esc(row.name)
  const id = esc(row.id)
  const movable = !child && !row.principal
  const handle = moving && movable ? `<button class="handle" aria-label="Move ${name} with arrow keys or drag">${icon('M9 6h.1M15 6h.1M9 12h.1M15 12h.1M9 18h.1M15 18h.1')}</button>` : ''
  const options = !moving && movable ? `<button aria-haspopup="dialog" class="options" aria-label="Options for ${name}">···</button>` : ''
  const multi = row.children.length > 1
  const expanded = multi && prefs.expanded.includes(row.id)
  const crumb = row.children.length === 1 && row.name !== row.children[0].name
    ? ` <span class="crumb">› ${esc(row.children[0].name)}</span>` : ''
  const label = multi
    ? `<button class="disclose" aria-expanded="${expanded}">${icon(expanded ? 'm6 9 6 6 6-6' : 'm9 6 6 6-6 6')}${name}</button>`
    : `<span>${name}${crumb}</span>`
  const stale = row.stale ? '<span class="old" role="img" aria-label="Older reading" title="Older reading"></span>' : ''
  const cells = [0,1,2,3].map(i => `<span role="cell">${row.counts ? number.format(row.counts[i]) : '—'}</span>`).join('')
  return `<div role="row" tabindex="0" class="grid data${child ? ' child' : ''}" data-id="${id}"
      data-name="${name}" data-time="${collected(row)}">
    <div role="rowheader" class="name">${handle}${label}${stale}${options}</div>${cells}
    </div>` + (expanded ? row.children.map(c => htmlRow(c, true)).join('') : '')
}

const scroller = el('rows')
const backTop = el('backTop')
function updateScrollControls() {
  backTop.hidden = scroller.scrollTop < el('principal').offsetHeight || scroller.scrollTop === 0
  detail(document.querySelector('.data:hover') ?? document.activeElement)
}
scroller.onscroll = updateScrollControls
backTop.onclick = () => {
  scroller.scrollTop = 0
  el('principal').querySelector<HTMLElement>('.data')?.focus({preventScroll: true})
}

function draw(reset = false) {
  const mode = prefs.mode
  const order = prefs[mode]
  const grouped = mode === 'grouped'
  document.documentElement.style.colorScheme = prefs.theme === 'System' ? 'light dark' : prefs.theme.toLowerCase()
  el('order').textContent = moving ? 'Moving' : order.sort ? '' : 'Custom'
  el('restore').hidden = moving || !order.custom.length || !order.sort
  el('done').hidden = !moving
  el('find').hidden = moving
  for (const tab of ['individual','grouped']) el(tab).setAttribute('aria-pressed', String(tab === mode))
  el('titles').innerHTML = [grouped ? 'Jurisdiction' : 'Bench','Filed','Registered','Disposed','Pending'].map((name,i) => {
    const short = [grouped ? 'Group' : 'Bench','Filed','Reg.','Disp.','Pend.'][i]
    const direction = order.sort?.column === i && (order.sort.direction === 1 ? 'ascending' : 'descending')
    const arrow = direction ? direction === 'ascending' ? '↑' : '↓' : ''
    return `<div role="columnheader" ${direction ? `aria-sort="${direction}"` : ''}>
      <button data-column="${i}" aria-label="Sort by ${name}">${i ? arrow : ''}
        <span class="long">${name}</span><span class="short">${short}</span>${i ? '' : arrow}
      </button></div>`
  }).join('')
  const rows = sections(entries(snapshot, mode), order, search.value)
  for (const zone of ['principal','pinned','regular'] as const) {
    const content = rows[zone].map(row => htmlRow(row)).join('')
    el(zone).innerHTML = content || (zone === 'regular' && !rows.pinned.length && search.value.trim() ?
      '<div class="empty">No other matches</div>' : '')
  }
  if (reset) scroller.scrollTop = 0
  updateScrollControls()
}

function rowSelector(id: string) {
  return `.data:not(.child)[data-id="${CSS.escape(id)}"]`
}

function detail(element: Element | null) {
  const row = element?.closest<HTMLElement>('.data')
  el('stamp').textContent = row ? row.dataset.name + ' · ' + row.dataset.time : overall(snapshot)
}

function apply(update: Update) {
  if (drag) {
    pending = update
    return
  }
  if (update.snapshot.revision < snapshot.revision) return
  snapshot = update.snapshot
  download.disabled = !snapshot.rows.length
  el('refresh').setAttribute('aria-busy', String(update.busy))
  el('refresh').title = update.busy ? 'Refreshing' : 'Refresh'
  const focus = document.activeElement as HTMLElement | null
  const row = focus?.closest<HTMLElement>('.data')
  const column = focus?.dataset.column
  draw()
  if (row && focus) {
    const selector = row.classList.contains('child') ? '.child' : '.data:not(.child)'
    const action = focus === row ? '' : ' .' + focus.className
    document.querySelector<HTMLElement>(`${selector}[data-id="${CSS.escape(row.dataset.id!)}"]${action}`)?.focus({preventScroll: true})
    detail(document.querySelector('.data:hover') ?? document.activeElement)
  } else if (column) focusSort(column)
}

function focusSort(column: string) {
  document.querySelector<HTMLElement>(`[data-column="${column}"]`)?.focus({preventScroll: true})
}

function menu(anchor: HTMLElement, x?: number, y?: number) {
  const row = anchor.closest<HTMLElement>('.data')
  const id = row?.dataset.id
  const order = prefs[prefs.mode]
  const rect = anchor.getBoundingClientRect()
  dialog.setAttribute('aria-label', row?.dataset.name ?? 'Settings')
  dialog.innerHTML = row && id ? `<p>${esc(row.dataset.name!)}<br>${row.dataset.time}</p>
    <button id="pin">${icon('M9 3h6l-1 7 4 4v1H6v-1l4-4-1-7ZM12 15v6')}${order.pins.includes(id) ? 'Unpin' : 'Pin'}</button>
    <button id="move">${icon('M12 3v18M7 8l5-5 5 5M7 16l5 5 5-5')}Move rows</button>` :
    `<p>Appearance</p>${themes.map(t => `<button aria-pressed="${prefs.theme === t}" data-theme="${t}">${prefs.theme === t ? '✓ ' : ''}${t}</button>`).join('')}
    <label class="startup"><input type="checkbox" ${autostart ? 'checked' : ''}> Start with Windows</label>
    <button id="import">Import signed rules…</button>
    <p>Grouped totals sum published counts. Cases may overlap between benches.</p>`
  dialog.showModal()
  dialog.style.left = Math.max(4, Math.min(x ?? rect.left, innerWidth - dialog.offsetWidth - 6)) + 'px'
  dialog.style.top = Math.max(4, Math.min(y ?? rect.bottom, innerHeight - dialog.offsetHeight - 6)) + 'px'
  const checkbox = dialog.querySelector('input')
  if (checkbox) checkbox.onchange = async () => {
    checkbox.disabled = true
    try {
      await invoke('set_autostart', {enabled: checkbox.checked})
      autostart = checkbox.checked
    } catch (e) {
      dialog.close()
      notify(e)
    } finally { checkbox.disabled = false }
  }
  dialog.onclick = event => {
    const button = (event.target as Element).closest('button')
    if (!button) {
      if (event.target === dialog) dialog.close()
      return
    }
    dialog.close()
    if (button.id === 'import') {
      void invoke<boolean>('import_rules').then(ok => { if (ok) notify('Rules updated') }).catch(notify)
      return
    }
    const theme = themes.find(t => t === button.dataset.theme)
    if (theme) prefs.theme = theme
    if (button.id === 'pin' && id) toggle(order.pins, id)
    if (button.id === 'move') {
      moving = true
      search.value = ''
    }
    draw()
    save()
    if (id) document.querySelector<HTMLElement>(rowSelector(id) + (moving ? ' .handle' : ' .options'))?.focus()
  }
}

function relocate(row: HTMLElement, destination?: HTMLElement) {
  if (!destination || row === destination || row.parentElement !== destination.parentElement) return
  const id = row.dataset.id!
  move(entries(snapshot, prefs.mode), prefs[prefs.mode], id, destination.dataset.id!)
  draw()
  save()
  document.querySelector<HTMLElement>(rowSelector(id) + ' .handle')?.focus()
}

const table = document.querySelector('main')!
table.oncontextmenu = e => {
  e.preventDefault()
  const trigger = (e.target as Element).closest('.data')?.querySelector<HTMLElement>('.options')
  if (trigger) menu(trigger, e.clientX || undefined, e.clientY || undefined)
}
table.onclick = e => {
  const target = e.target as HTMLElement
  const button = target.closest('button')
  const row = target.closest<HTMLElement>('.data')
  if (row) detail(row)
  if (!button) return
  if (button.classList.contains('options')) menu(button)
  if (button.classList.contains('disclose')) {
    const id = row!.dataset.id!
    toggle(prefs.expanded, id)
    draw()
    save()
    document.querySelector<HTMLElement>(rowSelector(id) + ' .disclose')?.focus({preventScroll: true})
  }
  const column = button.dataset.column
  if (column !== undefined) {
    sort(prefs[prefs.mode], Number(column))
    moving = false
    draw(true)
    save()
    focusSort(column)
  }
}

function finishMove() {
  moving = false
  draw()
  el(prefs.mode).focus()
}

document.onkeydown = e => {
  if (dialog.open) return
  if (e.key === 'Escape' && moving) finishMove()
  const row = (e.target as HTMLElement).closest('.handle')?.closest<HTMLElement>('.data')
  if (!row || !['ArrowUp','ArrowDown'].includes(e.key)) return
  e.preventDefault()
  const rows = [...row.parentElement!.querySelectorAll<HTMLElement>('.data:not(.child)')]
  relocate(row, rows[rows.indexOf(row) + (e.key === 'ArrowUp' ? -1 : 1)])
}

table.onpointerdown = e => {
  const handle = (e.target as Element).closest<HTMLElement>('.handle')
  if (!handle || e.button !== 0) return
  handle.setPointerCapture(e.pointerId)
  const row = handle.closest<HTMLElement>('.data')!
  drag = {row}
  row.classList.add('dragging')
}
table.onpointermove = e => {
  if (!drag) return
  const zone = drag.row.parentElement!
  const box = scroller.getBoundingClientRect()
  if (e.clientY < box.top + 14) scroller.scrollTop -= 10
  if (e.clientY > box.bottom - 14) scroller.scrollTop += 10
  const target = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('.data')
  drag.target?.classList.remove('dest')
  drag.target = target?.parentElement === zone && target !== drag.row && target.querySelector('.handle') ? target : undefined
  drag.target?.classList.add('dest')
}
function endDrag(commit: boolean) {
  if (!drag) return
  const {row, target} = drag
  drag = null
  row.classList.remove('dragging')
  target?.classList.remove('dest')
  if (commit) relocate(row, target)
  if (pending) {
    apply(pending)
    pending = undefined
  }
}
table.onpointerup = () => endDrag(true)
table.onpointercancel = () => endDrag(false)
table.onmouseover = e => detail(e.target as Element)
table.onmouseleave = () => detail(null)
document.addEventListener('focusin', e => detail(e.target as Element))
table.addEventListener('focusout', () => detail(null))
search.oninput = () => draw(true)
el('done').onclick = finishMove
el('restore').onclick = () => {
  prefs[prefs.mode].sort = null
  draw(true)
  save()
}
for (const mode of ['individual','grouped'] as Mode[]) {
  el(mode).onclick = () => {
    prefs.mode = mode
    search.value = ''
    moving = false
    draw(true)
    save()
  }
}

const widgetPin = el('widgetPin') as HTMLButtonElement
function showPin(pinned: boolean) {
  widgetPin.setAttribute('aria-pressed', String(pinned))
  widgetPin.title = pinned ? 'Return to desktop mode' : 'Keep widget above other apps'
  widgetPin.querySelector('span')!.textContent = pinned ? 'On top' : 'Desktop'
  widgetPin.disabled = false
}
widgetPin.onclick = async () => {
  const enabled = widgetPin.getAttribute('aria-pressed') !== 'true'
  widgetPin.disabled = true
  try {
    await invoke('set_pinned', {enabled})
    showPin(enabled)
  } catch (error) {
    widgetPin.disabled = false
    notify(error)
  }
}

function showSize(big: boolean) {
  widgetPin.hidden = big
  el('size').hidden = !big
  el('expand').innerHTML = big ? 'Compact view' + icon('M3 9h6V3M21 15h-6v6M9 9 3 3m12 12 6 6') :
    'Expand table' + icon('M14 4h6v6M4 14v6h6M20 4l-7 7M4 20l7-7')
}
const updateSize = () => getCurrentWindow().isMaximized().then(showSize).catch(notify)
window.onresize = () => {
  dialog.close()
  void updateSize()
}
el('size').onclick = el('expand').onclick = () => void invoke('toggle_expand').then(updateSize).catch(notify)
el('settings').onclick = () => menu(el('settings'))
el('refresh').onclick = () => void invoke('refresh').catch(notify)
el('close').onclick = () => void saving.then(() => invoke('close_widget')).catch(notify)
download.onclick = () => {
  // Send both views from exactly the revision on screen, including filtered-out rows.
  void invoke<boolean>('download', {snapshot}).then(ok => { if (ok) notify('Workbook saved') }).catch(notify)
}

async function start() {
  let ready = false
  let latest: Update | undefined
  await listen<Update>('update', event => {
    if (ready) apply(event.payload)
    else latest = event.payload
  })
  const initial = await invoke<Initial>('state')
  prefs = preferences(initial.preferences)
  autostart = initial.autostart
  showPin(initial.pinned)
  ready = true
  apply(latest && latest.snapshot.revision > initial.snapshot.revision ? latest : initial)
  void updateSize()
}
showSize(false)
void start().catch(notify)
