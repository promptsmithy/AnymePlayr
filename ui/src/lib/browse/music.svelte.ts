// Plays downloaded songs: a queue that goes on while the user looks at other
// pages of the app, or at none (lock screen).
import { background, devLog, downloads as api, type DownloadItem } from '../bridge'
import type { PlayerBackend, PlayerState } from '../player/backend'
import { WebBackend } from '../player/webBackend'
import { setSleep, sleep } from '../sleep.svelte'
import { songByKey } from './downloaded.svelte'

export const music = $state({
  /** Keys of the songs to play, in order. */
  queue: [] as string[],
  /** Where in the queue it is; -1: nothing chosen. */
  at: -1,
  playing: false,
  time: 0,
  duration: 0,
  /** Start again after the last song. */
  repeat: false,
  /** The large view is open. */
  open: false,
  error: '',
})

export const currentSong = (): DownloadItem | undefined => songByKey(music.queue[music.at])

let backend: PlayerBackend | null = null
/** Counts songs started, so a slow one can't replace a newer one. */
let turn = 0
let ended = false

function player(): PlayerBackend {
  if (backend) return backend
  // The backend only needs what <audio> and <video> have in common here.
  backend = new WebBackend(document.createElement('audio') as unknown as HTMLVideoElement)
  backend.subscribe((s: PlayerState) => {
    if (s.playing && !music.playing) session()
    music.playing = s.playing
    music.time = s.time
    music.duration = s.duration
    if (s.error) music.error = "This song couldn't be played."
    if (s.ended && !ended) {
      ended = true
      onEnd()
    } else if (!s.ended) ended = false
  })
  return backend
}

function onEnd() {
  if (sleep.episode) return setSleep(null)
  const next = find(1, music.repeat)
  if (next >= 0) void start(next)
}

/** The next (1) or previous (-1) song that's still there, or -1. */
function find(dir: 1 | -1, around: boolean): number {
  const n = music.queue.length
  for (let step = 1; step <= n; step++) {
    const i = music.at + dir * step
    if (!around && (i < 0 || i >= n)) return -1
    const wrapped = ((i % n) + n) % n
    if (songByKey(music.queue[wrapped])) return wrapped
  }
  return -1
}

export const hasNext = () => find(1, music.repeat) >= 0

async function start(i: number) {
  const song = songByKey(music.queue[i])
  if (!song) return
  const mine = ++turn
  // Nothing sounds until it's there: ask iOS for the time to load it.
  if (document.hidden) background.stayAwake().catch(() => {})
  music.at = i
  music.error = ''
  try {
    const { source } = await api.play(song.id)
    if (mine !== turn) return
    await player().load(source)
    session()
  } catch (e) {
    if (mine === turn) music.error = String(e)
    devLog(`song: ${e}`)
  }
}

export function playSongs(list: DownloadItem[], first = 0, shuffle = false) {
  const keys = list.map((d) => d.key)
  if (shuffle) {
    for (let i = keys.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1))
      ;[keys[i], keys[j]] = [keys[j], keys[i]]
    }
  }
  music.queue = keys
  void start(first)
}

export function nextSong() {
  const i = find(1, music.repeat)
  if (i >= 0) void start(i)
}

/** Back to the start of the song, or to the one before if it only just began. */
export function previousSong() {
  const i = music.time > 3 ? -1 : find(-1, music.repeat)
  if (i >= 0) void start(i)
  else seekSong(0)
}

export function toggleSong() {
  if (music.playing) backend?.pause()
  else backend?.play()
}
export const pauseSong = () => music.playing && backend?.pause()
export const seekSong = (t: number) => backend?.seek(t)

export function stopSong() {
  turn++
  backend?.destroy()
  backend = null
  Object.assign(music, { queue: [], at: -1, playing: false, time: 0, duration: 0, open: false, error: '' })
  for (const a of ACTIONS) handle(a, null)
  if ('mediaSession' in navigator) navigator.mediaSession.metadata = null
}

// ── Lock screen, Control Center and media keys ──────────────────────────────
const ACTIONS = ['play', 'pause', 'seekto', 'seekbackward', 'seekforward', 'previoustrack', 'nexttrack'] as const

function handle(action: MediaSessionAction, handler: MediaSessionActionHandler | null) {
  try {
    navigator.mediaSession?.setActionHandler(action, handler)
  } catch {} // not known here
}

/** AnymePlayr's video player uses these too, so set them each time a song plays. */
function session() {
  const song = currentSong()
  if (!song?.song || !('mediaSession' in navigator)) return
  const { title, artist, album, cover } = song.song
  const details = { title, artist: artist || 'AnymePlayr', album }
  navigator.mediaSession.metadata = new MediaMetadata(details)
  handle('play', () => backend?.play())
  handle('pause', () => backend?.pause())
  handle('seekto', (d) => d.seekTime !== undefined && seekSong(d.seekTime))
  handle('seekbackward', null)
  handle('seekforward', null)
  handle('previoustrack', previousSong)
  handle('nexttrack', hasNext() ? nextSong : null)
  if (!cover) return
  // The system can't open AnymePlayr's own addresses: give it the picture itself.
  const mine = turn
  fetch(cover)
    .then((r) => r.blob())
    .then(
      (b) =>
        new Promise<string>((done, fail) => {
          const r = new FileReader()
          r.onload = () => done(String(r.result))
          r.onerror = fail
          r.readAsDataURL(b)
        }),
    )
    .then((src) => {
      if (mine === turn && music.playing) navigator.mediaSession.metadata = new MediaMetadata({ ...details, artwork: [{ src }] })
    })
    .catch((e) => devLog(`cover: ${e}`))
}
