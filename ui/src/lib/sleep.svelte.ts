// Sleep timer: pauses AnymePlayr's player and the website when time is up. The clock
// runs in Rust (background.rs); this holds what the menus show.
import { background, devLog } from './bridge'

export const sleep = $state({
  /** When it ends (ms), or null. */
  until: null as number | null,
  /** The choice made, to mark it in the menus. */
  minutes: null as number | null,
  /** Stop when this episode ends. */
  episode: false,
  /** Goes up each time it runs out. */
  fired: 0,
  now: Date.now(),
})

let tick: ReturnType<typeof setInterval> | undefined

export function setSleep(choice: number | 'episode' | null) {
  const minutes = typeof choice === 'number' ? choice : null
  sleep.episode = choice === 'episode'
  sleep.minutes = minutes
  sleep.now = Date.now()
  sleep.until = minutes ? sleep.now + minutes * 60_000 : null
  clearInterval(tick)
  if (minutes) tick = setInterval(() => (sleep.now = Date.now()), 5000)
  background.sleep(minutes ? Math.round(minutes * 60) : null).catch((e) => devLog(`sleep timer: ${e}`))
}

/** Call once. `done` runs after the timer paused everything. */
export function watchSleep(done: () => void) {
  return background.onSleep(() => {
    clearInterval(tick)
    sleep.until = null
    sleep.minutes = null
    sleep.fired++
    done()
  })
}

export function sleepLabel(): string {
  if (sleep.episode) return 'End of episode'
  if (!sleep.until) return 'Off'
  return `${Math.max(1, Math.ceil((sleep.until - sleep.now) / 60_000))} min left`
}
