// Continue watching: one entry per show and site, with the episode page and
// where the user stopped. Kept in localStorage until anymeplayr-store (SQLite)
// exists.
import { hostOf } from './bookmarks.svelte'
import { listChanged, markRemoved, removed } from './changes'

export type Watched = {
  /** Site + show: one card per show. */
  key: string
  show: string
  number: number | null
  name: string | null
  /** The episode page, to open it again. */
  pageUrl: string
  position: number
  duration: number
  /** Next episode's page, once this one is (nearly) over. */
  nextUrl: string | null
  updated: number
}

const KEY = 'anymeplayr.watching'
const MAX = 40
/** Shorter videos are trailers or ads, not episodes. */
const MIN_DURATION = 120
/** This close to the end counts as watched. */
const END_MARGIN = 90

function load<T>(key: string, empty: T): T {
  try {
    return JSON.parse(localStorage.getItem(key) ?? 'null') ?? empty
  } catch {
    return empty
  }
}

export const watching = $state<{ list: Watched[] }>({ list: load(KEY, []) })
// Older versions also kept the last page of every site.
localStorage.removeItem('anymeplayr.lastBySite')

function save() {
  localStorage.setItem(KEY, JSON.stringify(watching.list))
}

export function keyFor(pageUrl: string, show: string): string {
  return `${hostOf(pageUrl)}|${(show || pageUrl).trim().toLowerCase()}`
}

export function isFinished(w: Pick<Watched, 'position' | 'duration'>): boolean {
  return w.duration > 0 && w.position >= w.duration - Math.min(END_MARGIN, w.duration * 0.1)
}

/** Save progress; the newest entry goes first. */
export function record(w: Omit<Watched, 'key' | 'updated'>) {
  if (!/^https?:/.test(w.pageUrl) || w.duration < MIN_DURATION || w.position < 5) return
  const key = keyFor(w.pageUrl, w.show)
  const { show, number, name, pageUrl, position, duration, nextUrl } = w
  const entry: Watched = { key, show, number, name, pageUrl, position, duration, nextUrl, updated: Date.now() }
  watching.list = [entry, ...watching.list.filter((e) => e.key !== key)].slice(0, MAX)
  save()
  listChanged(true)
}

export function forget(key: string) {
  watching.list = watching.list.filter((e) => e.key !== key)
  save()
  markRemoved(`w:${key}`)
}

/** The list of all devices, except for what changed here after `since`. */
export function applyWatching(all: Watched[], since: number) {
  const here = watching.list.filter((w) => w.updated >= since)
  const keep = (w: Watched) => !here.some((h) => h.key === w.key) && !(removed[`w:${w.key}`] >= since)
  const list = [...here, ...all.filter(keep)].sort((a, b) => b.updated - a.updated).slice(0, MAX)
  if (JSON.stringify(list) === JSON.stringify(watching.list)) return
  watching.list = list
  save()
}

/** Where to start a video on this page, if the user stopped part-way. */
export function savedPosition(pageUrl: string): number {
  const e = watching.list.find((w) => w.pageUrl === pageUrl)
  return e && !isFinished(e) ? e.position : 0
}
