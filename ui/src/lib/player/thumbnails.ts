// Small pictures of the video for the seek bar. They come from a second,
// hidden player that jumps to the time asked for, in the lowest quality.
// Loaded only when someone points at the bar, and gone soon after.
import Hls from 'hls.js'
import type { StreamSource } from './backend'

/** Seconds between two pictures. */
const STEP = 10
const WIDTH = 176
const KEEP = 90
/** Wait until the pointer rests. */
const REST_MS = 120
const PATIENCE_MS = 9000
const CLOSE_MS = 15_000

/** Tells AnymePlayr's proxy to fetch only this piece and not to keep it. */
const peek = (url: string) => (url.includes('?') ? url : `${url}?peek`)

export class Thumbnails {
  private shots = new Map<number, HTMLCanvasElement>()
  private video: HTMLVideoElement | null = null
  private hls: Hls | null = null
  private ready: Promise<void> | null = null
  private turn = 0
  private busy: Promise<unknown> = Promise.resolve()
  private closing: ReturnType<typeof setTimeout> | undefined
  /** Two in a row didn't work: this video has none. */
  private misses = 0

  constructor(private source: StreamSource) {}

  /** The picture nearest before this time, or null if a newer one is wanted or it can't be had. */
  async at(time: number): Promise<HTMLCanvasElement | null> {
    const key = Math.floor(time / STEP)
    const turn = ++this.turn
    const known = this.shots.get(key)
    if (known) return known
    if (this.misses >= 2 || this.source.kind === 'dash') return null
    await new Promise((done) => setTimeout(done, REST_MS))
    if (turn !== this.turn) return null
    // One at a time: whoever waited too long is skipped.
    const before = this.busy
    const work = before.then(async () => {
      if (turn !== this.turn) return null
      clearTimeout(this.closing)
      try {
        const shot = await this.take(key * STEP)
        this.misses = 0
        this.shots.set(key, shot)
        if (this.shots.size > KEEP) this.shots.delete(this.shots.keys().next().value!)
        return shot
      } catch {
        // Closed on purpose, or nothing came.
        if (this.video) this.misses++
        this.close()
        return null
      } finally {
        this.closing = setTimeout(() => this.close(), CLOSE_MS)
      }
    })
    this.busy = work
    return work
  }

  destroy() {
    this.turn++
    this.close()
    this.shots.clear()
  }

  private close() {
    clearTimeout(this.closing)
    const video = this.video
    this.video = this.ready = null
    this.hls?.destroy()
    this.hls = null
    if (video) {
      video.removeAttribute('src')
      video.load()
    }
  }

  private async take(time: number) {
    this.ready ??= this.open(time)
    await this.ready
    const video = this.video
    if (!video) throw new Error('closed')
    const at = Math.min(time + 0.1, Math.max(0, video.duration - 1))
    if (Math.abs(video.currentTime - at) > 0.05 || video.readyState < 2) {
      const there = this.event(video, 'seeked')
      video.currentTime = at
      await there
    }
    if (video.readyState < 2) await this.event(video, 'loadeddata')
    const shot = document.createElement('canvas')
    shot.width = WIDTH
    shot.height = Math.round((WIDTH * video.videoHeight) / video.videoWidth) || 99
    shot.getContext('2d')!.drawImage(video, 0, 0, shot.width, shot.height)
    return shot
  }

  private async open(time: number) {
    const video = document.createElement('video')
    video.muted = true
    video.preload = 'metadata'
    this.video = video
    const known = this.event(video, 'loadedmetadata')
    const { src, kind } = this.source
    if (kind === 'hls' && Hls.isSupported()) {
      const hls = new Hls({
        enableWorker: true,
        startPosition: time,
        startLevel: 0,
        maxBufferLength: 1,
        maxMaxBufferLength: 1,
        backBufferLength: 0,
        xhrSetup: (xhr, url) => xhr.open('GET', peek(url), true),
      })
      this.hls = hls
      // The lowest quality, and nothing but the picture.
      hls.on(Hls.Events.MANIFEST_PARSED, () => (hls.currentLevel = 0))
      hls.subtitleDisplay = false
      hls.loadSource(src)
      hls.attachMedia(video)
    } else video.src = peek(src)
    await known
  }

  private event(video: HTMLVideoElement, name: string) {
    return new Promise<void>((done, fail) => {
      const end = (ok: boolean) => {
        clearTimeout(timer)
        video.removeEventListener(name, yes)
        video.removeEventListener('error', no)
        if (ok && this.video === video) done()
        else fail(new Error(name))
      }
      const yes = () => end(true)
      const no = () => end(false)
      const timer = setTimeout(no, PATIENCE_MS)
      video.addEventListener(name, yes)
      video.addEventListener('error', no)
    })
  }
}
