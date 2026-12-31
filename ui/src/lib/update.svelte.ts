// "A new version is out": asks only when the user presses Check now, and
// remembers the answer.
import { getVersion } from '@tauri-apps/api/app'
import { updates, type Update } from './bridge'

const KEY = 'anymeplayr.update'

type Saved = {
  /** When the list was last read. */
  checked: number
  /** The AnymePlayr that asked: after an update the old answer is worthless. */
  by: string
  found: Update | null
  /** The version whose note the user closed. */
  closed: string
}

function load(): Saved {
  const none: Saved = { checked: 0, by: '', found: null, closed: '' }
  try {
    return { ...none, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') }
  } catch {
    return none
  }
}

const saved = $state(load())
const save = () => localStorage.setItem(KEY, JSON.stringify(saved))

export const update = $state({ current: '', checking: false, error: '' })
getVersion()
  .then((v) => (update.current = v))
  .catch(() => {})

/** The newer version, closed or not. */
export const available = () => (saved.by && saved.by === update.current ? saved.found : null)
/** The newer version, unless the user closed its note. */
export const notice = () => (available()?.version === saved.closed ? null : available())
export const checkedAt = () => (saved.by === update.current ? saved.checked : 0)

export function closeNotice() {
  saved.closed = available()?.version ?? saved.closed
  save()
}

/** Windows: show where to download the newer version. */
export async function openUpdate() {
  const found = available()
  update.error = ''
  if (found) await updates.open(found.version).catch((e) => (update.error = String(e)))
}

export async function checkForUpdate() {
  const current = update.current || (await getVersion())
  if (update.checking) return
  update.checking = true
  update.error = ''
  try {
    saved.found = await updates.check()
    saved.checked = Date.now()
    saved.by = current
    save()
  } catch (e) {
    update.error = String(e)
  } finally {
    update.checking = false
  }
}
