import type {Snapshot} from '../src/watchlist.ts'

const names = ['Agra','Cuttack','Delhi','Hyderabad','Pune','Mumbai','Principal','Kolkata','Nagpur','Thane','Sambhajinagar','Visakhapatnam','Vijayawada','Ranchi','Jammu','Srinagar','Bengaluru']
const start = Date.UTC(2026, 11, 25, 18, 0)
const groups: Record<string,string[]> = {
  Principal: ['Principal'], Delhi: ['Delhi'], Telangana: ['Hyderabad'],
  Maharashtra: ['Mumbai','Pune','Nagpur','Thane','Sambhajinagar'], Odisha: ['Cuttack'],
  'West Bengal, Sikkim & Andaman and Nicobar Islands': ['Kolkata'],
  'Andhra Pradesh': ['Vijayawada','Visakhapatnam'], Jharkhand: ['Ranchi'],
  'Jammu and Kashmir & Ladakh': ['Jammu','Srinagar'], Karnataka: ['Bengaluru'],
  'Uttar Pradesh': ['Agra']
}
export const snapshot: Snapshot = {
  revision: 8,
  rows: names.map((name, i) => ({
    bench: {name, id: name.toLowerCase(), jurisdiction: Object.keys(groups).find(g => groups[g].includes(name))!, path: name.toLowerCase()},
    counts: name==='Ranchi' ? null : [10240 - i*45, i*100000, i, 16-i],
    time: name==='Ranchi' ? null : start + i*600000,
    stale: name === 'Cuttack',
  })),
  groups: Object.entries(groups).map(([name, members]) => ({
    name, members: members.map(m => m.toLowerCase()), counts: [12345678, 80, 0, 43],
    earliest: start, latest: start + 3600000, stale: name === 'Odisha'
  }))
}
