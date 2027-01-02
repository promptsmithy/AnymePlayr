/** Subtitles that come too early or too late, moved by hand.
 *  Kept for the show it was set for, until AnymePlayr closes. */
const MOST = 60

const set = $state({ show: '', seconds: 0 })

export const subtitleDelay = (show: string) => (set.show === show ? set.seconds : 0)

export function setSubtitleDelay(show: string, seconds: number) {
  set.show = show
  set.seconds = Math.min(MOST, Math.max(-MOST, Math.round(seconds * 100) / 100))
}

export const delayLabel = (seconds: number) =>
  seconds ? `${Math.abs(seconds).toFixed(2).replace(/0$/, '')} s ${seconds > 0 ? 'later' : 'earlier'}` : 'None'
