// Sites the user opened, for suggestions in the address bar. One entry per
// site (not per page), on this device only. Kept in localStorage until
// anymeplayr-store (SQLite) exists.
import { bookmarks, hostOf, isBookmarked, pageKey } from './bookmarks.svelte'

export type VisitedSite = { host: string; url: string; title: string; visits: number; last: number }
export type Suggestion = { host: string; url: string; title: string; starred: boolean }

const KEY = 'anymeplayr.sites'
const MAX = 100

function load(): VisitedSite[] {
  try {
    const list = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(list) ? list.filter((s) => typeof s?.host === 'string' && typeof s?.url === 'string') : []
  } catch {
    return []
  }
}

export const sites = $state<{ list: VisitedSite[] }>({ list: load() })

function save() {
  localStorage.setItem(KEY, JSON.stringify(sites.list))
}

/** A site was opened. Counts once per visit, not once per page on it. */
export function recordVisit(url: string) {
  if (!/^https?:\/\//.test(url)) return
  const host = hostOf(url)
  const now = Date.now()
  const old = sites.list.find((s) => s.host === host)
  // Pages on the same site within 30 minutes are one visit.
  if (old && now - old.last < 30 * 60_000) {
    old.last = now
  } else if (old) {
    old.visits += 1
    old.last = now
  } else {
    sites.list.push({ host, url: new URL(url).origin + '/', title: '', visits: 1, last: now })
    if (sites.list.length > MAX) {
      sites.list.sort((a, b) => b.last - a.last)
      sites.list.length = MAX
    }
  }
  save()
}

/** The page's title, as the site's name (the first word part is usually enough). */
export function recordTitle(url: string, title: string) {
  const s = sites.list.find((s) => s.host === hostOf(url))
  if (!s || !title.trim() || s.title) return
  s.title = title.trim().slice(0, 80)
  save()
}

export function forgetSite(host: string) {
  sites.list = sites.list.filter((s) => s.host !== host)
  save()
}

export function clearSites() {
  sites.list = []
  save()
}

/** What to offer for `query`: recent sites when it's empty, else the sites
 *  and starred pages that match, most visited first. */
export function suggest(query: string, limit = 6, history = true): Suggestion[] {
  const q = query.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/^www\./, '')
  const visited = history ? sites.list : []
  if (!q) {
    return [...visited]
      .sort((a, b) => b.last - a.last)
      .slice(0, 5)
      .map((s) => ({ host: s.host, url: s.url, title: s.title, starred: isBookmarked(s.url) }))
  }
  const all = new Map<string, Suggestion & { visits: number; rank: number }>()
  const rank = (host: string, title: string) =>
    host.startsWith(q) ? 0 : host.includes(q) ? 1 : title.toLowerCase().includes(q) ? 2 : -1
  for (const s of visited) {
    const r = rank(s.host, s.title)
    if (r >= 0) all.set(pageKey(s.url), { ...s, starred: false, rank: r })
  }
  for (const b of bookmarks.list) {
    const host = hostOf(b.url)
    const r = rank(host, b.title)
    if (r < 0) continue
    const seen = all.get(pageKey(b.url))
    if (seen) seen.starred = true
    else all.set(pageKey(b.url), { host, url: b.url, title: b.title, starred: true, visits: 0, rank: r })
  }
  return [...all.values()]
    .sort((a, b) => a.rank - b.rank || Number(b.starred) - Number(a.starred) || b.visits - a.visits)
    .slice(0, limit)
    .map(({ host, url, title, starred }) => ({ host, url, title, starred }))
}
