// Sync: Continue watching and favourites on all of the user's devices (the
// work is in Rust, sync.rs). Off until set up in Settings.
import { sync as api, type Lists } from './bridge'
import { applyFavourites, bookmarks, pageKey } from './browse/bookmarks.svelte'
import { onListChange, removed, setRemoved } from './browse/changes'
import { applyWatching, watching } from './browse/history.svelte'

export const sync = $state({
  /** "owner/name", or null while it's off. */
  repo: null as string | null,
  busy: false,
  error: '',
  last: 0,
})

const SOON = 3_000
/** While a video plays its position changes all the time. */
const PLAYING = 120_000
/** Coming back to AnymePlayr asks for news, but not each time. */
const RETURN = 30_000

let timer: ReturnType<typeof setTimeout> | undefined
let due = Infinity
let dirty = false

const lists = (): Lists => ({
  watching: watching.list,
  favourites: bookmarks.list.map((b) => ({ key: pageKey(b.url), title: b.title, url: b.url, added: b.added ?? 0 })),
  removed,
})

/** What changed here while the answer was on its way stays as it is. */
function apply(all: Lists, since: number) {
  const here = Object.entries(removed).filter(([, at]) => at >= since)
  setRemoved({ ...all.removed, ...Object.fromEntries(here) })
  applyWatching(all.watching, since)
  applyFavourites(all.favourites, since)
}

export async function syncNow() {
  if (!sync.repo || sync.busy) return
  clearTimeout(timer)
  due = Infinity
  dirty = false
  sync.busy = true
  const since = Date.now()
  try {
    const all = await api.now(lists())
    // Turned off meanwhile?
    if (all && sync.repo) {
      apply(all, since)
      sync.last = Date.now()
    }
    sync.error = ''
  } catch (e) {
    dirty = true
    sync.error = String(e)
  } finally {
    sync.busy = false
  }
  if (dirty) plan(PLAYING)
}

function plan(wait: number) {
  if (!sync.repo || Date.now() + wait >= due) return
  clearTimeout(timer)
  due = Date.now() + wait
  timer = setTimeout(() => {
    due = Infinity
    // One is running: right after it.
    if (sync.busy) plan(SOON)
    else syncNow()
  }, wait)
}

/** The player closed: save where the user stopped. */
export const syncSoon = () => dirty && plan(SOON)

/** Throws what's wrong, in words for the user. */
export async function startSync(address: string, token: string, password: string) {
  const since = Date.now()
  const all = await api.start(address, token, password, lists())
  sync.repo = await api.repo()
  apply(all, since)
  sync.last = Date.now()
  sync.error = ''
}

export async function stopSync() {
  await api.stop()
  clearTimeout(timer)
  due = Infinity
  Object.assign(sync, { repo: null, error: '', last: 0 })
}

/** Once, when the app starts. */
export function watchSync() {
  onListChange((progress) => {
    dirty = true
    plan(progress ? PLAYING : SOON)
  })
  const seen = () => {
    if (document.visibilityState === 'hidden') {
      if (dirty) syncNow()
    } else if (Date.now() - sync.last > RETURN) syncNow()
  }
  document.addEventListener('visibilitychange', seen)
  window.addEventListener('focus', seen)
  api.repo().then((repo) => {
    sync.repo = repo
    syncNow()
  }).catch(() => {})
  return () => {
    document.removeEventListener('visibilitychange', seen)
    window.removeEventListener('focus', seen)
  }
}
