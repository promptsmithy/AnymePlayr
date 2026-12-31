// Bookmarks ("My sites"): single pages. Kept in localStorage until anymeplayr-store (SQLite)
// exists.
import { listChanged, markRemoved, removed } from './changes'

export type Bookmark = { title: string; url: string; /** When. Older ones only have their place. */ added?: number }

const KEY = 'anymeplayr.bookmarks'

function load(): Bookmark[] {
  try {
    const list: Bookmark[] = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return list.map((b, i) => ({ ...b, added: b.added ?? i + 1 }))
  } catch {
    return []
  }
}

export const bookmarks = $state<{ list: Bookmark[] }>({ list: load() })

function save() {
  localStorage.setItem(KEY, JSON.stringify(bookmarks.list))
}

export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, '')
  } catch {
    return url
  }
}

/** The same for two addresses of one page (www, a slash at the end). */
export function pageKey(url: string): string {
  try {
    const u = new URL(url)
    return hostOf(url) + (u.port && ':' + u.port) + u.pathname.replace(/\/+$/, '') + u.search + u.hash
  } catch {
    return url
  }
}

export function isBookmarked(url: string): boolean {
  const key = pageKey(url)
  return bookmarks.list.some((b) => pageKey(b.url) === key)
}

/** Keeps exactly this page; a site can have several. */
export function toggleBookmark(url: string, title?: string) {
  const key = pageKey(url)
  if (isBookmarked(url)) {
    bookmarks.list = bookmarks.list.filter((b) => pageKey(b.url) !== key)
    save()
    markRemoved(`f:${key}`)
    return
  }
  const added = Math.max(Date.now(), (removed[`f:${key}`] ?? 0) + 1)
  bookmarks.list = [...bookmarks.list, { title: title?.trim() || hostOf(url), url, added }]
  save()
  listChanged()
}

export function removeBookmark(url: string) {
  bookmarks.list = bookmarks.list.filter((b) => b.url !== url)
  save()
  markRemoved(`f:${pageKey(url)}`)
}

/** The list of all devices, except for what changed here after `since`. */
export function applyFavourites(all: { key: string; title: string; url: string; added: number }[], since: number) {
  const here = bookmarks.list.filter((b) => (b.added ?? 0) >= since)
  const keep = (f: { key: string }) => !here.some((h) => pageKey(h.url) === f.key) && !(removed[`f:${f.key}`] >= since)
  const list = [...all.filter(keep).map(({ title, url, added }) => ({ title, url, added })), ...here]
  if (JSON.stringify(list) === JSON.stringify(bookmarks.list)) return
  bookmarks.list = list
  save()
}
