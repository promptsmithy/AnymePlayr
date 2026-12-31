// What sync needs to know about the lists: that one changed, and what was
// removed from it (or another device would bring it back).
const KEY = 'anymeplayr.removed'
const MAX = 500

function load(): Record<string, number> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '{}') ?? {}
  } catch {
    return {}
  }
}

/** "w:" (Continue watching) or "f:" (favourites) and the key → when. */
export let removed = load()

export function setRemoved(all: Record<string, number>) {
  const newest = Object.entries(all).sort((a, b) => b[1] - a[1])
  removed = Object.fromEntries(newest.slice(0, MAX))
  localStorage.setItem(KEY, JSON.stringify(removed))
}

let listener: (progress: boolean) => void = () => {}
/** `progress`: only the position in a playing video. */
export const onListChange = (f: typeof listener) => (listener = f)
export const listChanged = (progress = false) => listener(progress)

export function markRemoved(key: string) {
  setRemoved({ ...removed, [key]: Date.now() })
  listChanged()
}
