type Counts = [number, number, number, number] | null

export interface Row {
  bench: { id: string; name: string; jurisdiction: string; path: string }
  counts: Counts
  time: number | null
  stale: boolean
}

interface Range {
  earliest: number | null
  latest: number | null
}

interface Group extends Range {
  name: string
  members: string[]
  counts: Counts
  stale: boolean
}

export type Snapshot = { revision: number; rows: Row[]; groups: Group[] }

export interface Entry extends Range {
  id: string
  name: string
  jurisdiction: string
  counts: Counts
  stale: boolean
  children: Entry[]
  principal: boolean
}

export type Mode = 'individual' | 'grouped'
export const themes = ['System', 'Light', 'Dark'] as const
export type Theme = (typeof themes)[number]
export interface Order {
  pins: string[]
  custom: string[]
  sort: { column: number; direction: number } | null
}
export type Preferences = Record<Mode, Order> & {
  mode: Mode
  theme: Theme
  expanded: string[]
}

function readOrder(input?: Partial<Order>): Order {
  return {
    pins: strings(input?.pins),
    custom: strings(input?.custom),
    sort: input?.sort === null && strings(input.custom).length ? null :
      (input?.sort && [0,1,2,3,4].includes(input.sort.column) && [1,-1].includes(input.sort.direction)
        ? input.sort : {column: 0, direction: 1})
  }
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter(x => typeof x === 'string') : []
}

export function preferences(saved: string | null): Preferences {
  let obj: Partial<Preferences> = {}
  try {
    obj = JSON.parse(saved ?? '{}') ?? {}
  } catch { /* Continue with defaults when the saved JSON is unreadable. */ }
  return {
    mode: obj.mode === 'grouped' ? obj.mode : 'individual',
    theme: themes.find(t => t === obj.theme) ?? 'System',
    expanded: strings(obj.expanded),
    individual: readOrder(obj.individual),
    grouped: readOrder(obj.grouped),
  }
}

function benchEntry({bench, counts, time, stale}: Row): Entry {
  return { ...bench, counts, earliest: time, latest: time, stale, children: [], principal: bench.id === 'principal' }
}

export function entries(snapshot: Snapshot, mode: Mode): Entry[] {
  const benches = snapshot.rows.map(benchEntry)
  if (mode === 'individual') return benches
  const byId = new Map(benches.map(b => [b.id, b]))
  return snapshot.groups.map(g => ({
    ...g, id: g.name, jurisdiction: g.name,
    principal: g.members.includes('principal'),
    children: g.members.flatMap(id => byId.get(id) ?? []),
  }))
}

export function sections(items: Entry[], order: Order, search = '') {
  const query = search.trim().toLowerCase()
  const visible = items.filter(r => !r.principal && (
    !query || [r.name, r.jurisdiction, ...r.children.map(c => c.name)]
      .some(label => label.toLowerCase().includes(query))
  ))
  const rank = new Map(order.custom.map((id, index) => [id, index]))
  visible.sort((a,b) => {
    const byName = a.name.localeCompare(b.name, 'en-IN') || a.id.localeCompare(b.id)
    if (!order.sort) return (rank.get(a.id) ?? rank.size) - (rank.get(b.id) ?? rank.size) || byName
    const {column, direction} = order.sort
    if (column === 0) return direction * byName
    // Unknown readings always sort last, even when a valid reading is zero.
    if (!a.counts || !b.counts) return Number(!a.counts) - Number(!b.counts) || byName
    return direction * (a.counts[column-1] - b.counts[column-1]) || byName
  })
  return {
    principal: items.filter(x => x.principal),
    pinned: visible.filter(x => order.pins.includes(x.id)),
    regular: visible.filter(x => !order.pins.includes(x.id)),
  }
}

export function move(items: Entry[], order: Order, from: string, to: string) {
  if (from === to) return
  const {pinned, regular} = sections(items, order)
  const section = order.pins.includes(from) ? pinned : regular
  const src = section.findIndex(r => r.id === from)
  const dest = section.findIndex(r => r.id === to)
  if (src < 0 || dest < 0) return
  section.splice(dest, 0, section.splice(src, 1)[0])
  order.custom = [...pinned, ...regular].map(r => r.id)
  order.sort = null
}

export function sort(order: Order, column: number) {
  const direction = order.sort?.column === column ? -order.sort.direction : column === 0 ? 1 : -1
  order.sort = {column, direction}
}

const date = new Intl.DateTimeFormat('en-GB', {timeZone: 'Asia/Kolkata', day: 'numeric', month:'short', year:'numeric'})
const clock = new Intl.DateTimeFormat('en-GB', {timeZone:'Asia/Kolkata', timeStyle:'medium'})

export function collected({earliest, latest}: Range) {
  if (earliest === null || latest === null) return 'No collection yet'
  let value = date.format(earliest) + ' · ' + clock.format(earliest)
  if (latest !== earliest) {
    value += date.format(latest) === date.format(earliest) ? '–' : ' – ' + date.format(latest) + ' · '
    value += clock.format(latest)
  }
  return value + ' IST'
}

export function overall(snapshot: Snapshot) {
  const times = snapshot.rows.flatMap(r => r.time ?? [])
  return times.length ? 'Collected ' + collected({earliest: Math.min(...times), latest: Math.max(...times)}) : 'No collection yet'
}
