// Downloaded episodes, as Rust reports them (src-tauri/src/downloads.rs).
import { downloads as api, type DownloadItem } from '../bridge'

export const downloads = $state<{ list: DownloadItem[]; open: string | null }>({
  list: [],
  /** The show folder being looked at. */
  open: null,
})

/** Keep the list up to date; returns a function that stops it. */
export function watchDownloads(): () => void {
  const set = (l: DownloadItem[]) => {
    downloads.list = l
  }
  const off = api.onChange(set)
  api.list().then(set)
  return () => void off.then((f) => f())
}

/** The download with this key (see `downloads.key`), if there is one. */
export const findDownload = (key: string): DownloadItem | undefined =>
  downloads.list.findLast((d) => !d.missing && !d.song && d.key === key)

/** A downloaded song by its key. */
export const songByKey = (key: string | undefined): DownloadItem | undefined =>
  key ? downloads.list.findLast((d) => d.song && !d.missing && d.key === key) : undefined

export const isReady = (d: DownloadItem) => d.status === 'done' && !d.missing

export function findByPage(pageUrl: string | null): DownloadItem | undefined {
  return downloads.list.findLast((d) => isReady(d) && !d.song && !!pageUrl && d.pageUrl === pageUrl)
}

/** The closest downloaded episode of the same show before or after `d`. */
export function neighbour(d: DownloadItem, dir: 'prev' | 'next'): DownloadItem | undefined {
  if (d.number == null) return undefined
  const n = d.number
  const same = downloads.list.filter(
    (o) => isReady(o) && o.number != null && o.folder === d.folder && (dir === 'next' ? o.number > n : o.number < n),
  )
  return same.sort((a, b) => (dir === 'next' ? a.number! - b.number! : b.number! - a.number!))[0]
}

export type ShowFolder = { key: string; show: string; items: DownloadItem[]; bytes: number }

/** One folder per show, in alphabetical order, with its episodes in order. */
export function folders(list: DownloadItem[]): ShowFolder[] {
  const all = new Map<string, ShowFolder>()
  for (const d of list) {
    if (d.song) continue // they have their own page
    const f = all.get(d.folder) ?? { key: d.folder, show: d.show, items: [], bytes: 0 }
    f.items.push(d)
    f.bytes += d.bytes
    all.set(d.folder, f)
  }
  for (const f of all.values()) {
    f.items.sort((a, b) => (a.number ?? Infinity) - (b.number ?? Infinity) || (a.name ?? '').localeCompare(b.name ?? ''))
  }
  return [...all.values()].sort((a, b) => a.show.localeCompare(b.show))
}

export const isActive = (d: DownloadItem) => d.status === 'downloading' || d.status === 'queued'
export const songCount = (n: number) => `${n} ${n === 1 ? 'song' : 'songs'}`
export const episodes = (n: number) => `${n} ${n === 1 ? 'episode' : 'episodes'}`

export function episodeName(d: Pick<DownloadItem, 'show' | 'number' | 'name'>): string {
  if (d.number == null) return d.name || d.show
  return `Episode ${d.number}${d.name ? ` · ${d.name}` : ''}`
}

export function size(bytes: number): string {
  const mb = bytes / 1e6
  return mb >= 1000 ? `${(mb / 1000).toFixed(1)} GB` : `${mb < 10 ? mb.toFixed(1) : Math.round(mb)} MB`
}
