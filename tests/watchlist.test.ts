import {test} from '@playwright/test'
import assert from 'node:assert/strict'
import {collected, entries, move, overall, preferences, sections, sort} from '../src/watchlist.ts'
import {snapshot} from './data.ts'

test('sort both sections, keep principal first and missing counts last', () => {
  const prefs = preferences(null)
  const order = prefs.individual
  order.pins = ['agra','delhi','cuttack','principal']
  const list = entries(snapshot, 'individual')
  sort(order, 2)
  const rows = sections(list, order)
  assert.deepEqual(rows.principal.map(r => r.id), ['principal'])
  assert.deepEqual(rows.pinned.map(r => r.id), ['delhi','cuttack','agra'])
  assert.equal(rows.regular.at(-1)?.id,'ranchi')
  sort(order,2)
  assert.equal(sections(list, order).pinned[0].id,'agra')
  assert.equal(sections(list, order).regular.at(-1)?.id,'ranchi')
})

test('save moved order after sorting, restore across restart and replace on next move', () => {
  const prefs = preferences(null)
  const order = prefs.individual
  const list = entries(snapshot,'individual')
  order.pins = ['agra','cuttack','delhi']
  sort(order,2)
  move(list,order,'delhi','principal')
  move(list,order,'delhi','pune')
  assert.deepEqual(order.custom,[])
  move(list,order,'delhi','agra')
  assert.deepEqual(order.custom.slice(0,3),['cuttack','agra','delhi'])
  sort(order,0)
  const saved = preferences(JSON.stringify(prefs))
  assert.deepEqual(saved.grouped,preferences(null).grouped)
  saved.individual.sort = null
  assert.deepEqual(sections(list,saved.individual).pinned.map(r => r.id), ['cuttack','agra','delhi'])
  sort(saved.individual,0)
  move(list,saved.individual,'agra','delhi')
  assert.deepEqual(saved.individual.custom.slice(0,3),['cuttack','delhi','agra'])
})

test('search by jurisdiction or member keeps complete groups', () => {
  const prefs = preferences(null)
  const grouped = sections(entries(snapshot,'grouped'),prefs.grouped,'pune')
  assert.equal(grouped.regular[0].children.length, 5)
  const individual = sections(entries(snapshot,'individual'),prefs.individual,'Odisha')
  assert.equal(individual.regular[0].name, 'Cuttack')
  assert.equal(individual.principal[0].name,'Principal')
})

test('IST day boundaries and uncollected data', () => {
  assert.equal(overall(snapshot),'Collected 25 Dec 2026 · 23:30:00 – 26 Dec 2026 · 02:10:00 IST')
  assert.equal(collected({earliest: null, latest:null}), 'No collection yet')
  assert.equal(collected({earliest:0, latest:3600000}), '1 Jan 1970 · 05:30:00–06:30:00 IST')
})
