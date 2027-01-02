// PlayerBackend on top of <video> + hls.js. Works on macOS, Windows and iOS 17.1+.
import type ASS from 'assjs'
import Hls, { type ErrorData } from 'hls.js'
import {
  initialState,
  type ExternalSubtitle,
  type Level,
  type PlayerBackend,
  type PlayerState,
  type StreamSource,
  type SubtitleTrack,
  type Upscale,
  type UpscaleColours,
} from './backend'
import { screen } from '../bridge'
import { isIOS, isWindows } from './config.svelte'
import type { Upscaler } from './upscale'
import type { Thumbnails } from './thumbnails'

export class WebBackend implements PlayerBackend {
  private hls: Hls | null = null
  private state: PlayerState = { ...initialState }
  private listeners = new Set<(s: PlayerState) => void>()
  private off: Array<() => void> = []
  private mediaRecoveries = 0
  /** Subtitle files offered, by id, and the <track> made for each once loaded. */
  private external = new Map<string, ExternalSubtitle>()
  private trackEls = new Map<string, HTMLTrackElement>()
  /** Those that couldn't be loaded, not offered again until the next load. */
  private failedSubs = new Set<string>()
  /** The <track> that should be visible now. */
  private shownTrack: HTMLTrackElement | null = null
  /** When tracks were switched back on lately. */
  private restored: number[] = []
  private hlsSubs: SubtitleTrack[] = []
  /** The ASS file being drawn over the video. */
  private ass: { draw: ASS; layer: HTMLElement } | null = null
  private styled = true
  /** Counts subtitle choices, so a slow download can't replace a newer one. */
  private subtitleTurn = 0
  /** Keep playing when the app isn't on screen. */
  private background = true
  /** When AnymePlayr itself paused, so that isn't undone. */
  private askedAt = -Infinity
  /** Paused while the app wasn't on screen, and not played since. */
  private resting = false

  private source: StreamSource | null = null
  private thumbnails: Thumbnails | null = null
  private upscaler: Upscaler | null = null
  private upscale: Upscale = 'off'
  private upscaleColours: UpscaleColours = 'vivid'
  /** Counts the switches, so a slow start can't undo a newer one. */
  private upscaleTurn = 0

  constructor(private video: HTMLVideoElement) {
    // Upscaling reads the picture, which needs this (AnymePlayr's proxy allows it).
    if (isWindows) video.crossOrigin = 'anonymous'
    const on = (ev: string, fn: () => void) => {
      video.addEventListener(ev, fn)
      this.off.push(() => video.removeEventListener(ev, fn))
    }
    const added = (e: TrackEvent) => e.track && this.watchTrack(e.track as TextTrack)
    video.textTracks.addEventListener('addtrack', added)
    this.off.push(() => video.textTracks.removeEventListener('addtrack', added))
    // WebKit can switch a track off by itself, e.g. when another one is added.
    const changed = () => {
      const track = this.shownTrack?.track
      if (track && track.mode !== 'showing' && this.mayRestore()) track.mode = 'showing'
    }
    video.textTracks.addEventListener('change', changed)
    this.off.push(() => video.textTracks.removeEventListener('change', changed))
    if (isIOS) {
      // iOS ignores `video.volume`: use the system volume instead, and follow
      // the phone's volume buttons (checked every 2 s while the player is open).
      const read = () =>
        screen
          .volume()
          .then((v) => {
            if (v === null) return
            this.systemVolume = v
            this.set({ volume: v })
          })
          .catch(() => {})
      read()
      const timer = setInterval(read, 2000)
      this.off.push(() => clearInterval(timer))
    }
    // iOS pauses a video when the app leaves the screen. If that's what paused
    // it, go on: the sound keeps playing (UIBackgroundModes: audio).
    let pausedAt = -Infinity
    let hiddenAt = -Infinity
    const goOn = () => {
      if (!this.background || !document.hidden || !video.paused || video.ended) return
      if (pausedAt - this.askedAt < 1000 || Math.abs(pausedAt - hiddenAt) > 1500) return
      this.play()
    }
    // Back on screen, iOS restarts what played when the app was left, even if
    // it was paused since (lock screen, sleep timer). That stays paused.
    let shownAt = -Infinity
    let restartedAt = -Infinity
    const stayPaused = () => {
      if (this.resting && Math.abs(restartedAt - shownAt) < 1500) this.pause()
    }
    on('pause', () => {
      pausedAt = performance.now()
      if (document.hidden && pausedAt - hiddenAt > 1500) this.resting = true
      goOn()
    })
    on('play', () => {
      restartedAt = performance.now()
      stayPaused()
    })
    const hidden = () => {
      if (!document.hidden) {
        shownAt = performance.now()
        stayPaused()
        return
      }
      this.resting = false
      hiddenAt = performance.now()
      goOn()
    }
    document.addEventListener('visibilitychange', hidden)
    this.off.push(() => document.removeEventListener('visibilitychange', hidden))
    const sync = () => this.syncFromVideo()
    for (const ev of ['play', 'pause', 'timeupdate', 'durationchange', 'progress', 'volumechange', 'ratechange', 'seeked']) {
      on(ev, sync)
    }
    on('waiting', () => this.set({ waiting: true }))
    on('playing', () => this.set({ waiting: false, playing: true }))
    on('canplay', () => this.set({ waiting: false }))
    on('ended', () => this.set({ ended: true, playing: false }))
    on('seeking', () => this.state.ended && this.set({ ended: false }))
    on('error', () => {
      if (!this.hls) this.set({ error: describeMediaError(video.error) })
    })
  }

  async load(source: StreamSource, startAt = 0) {
    this.teardownHls()
    this.clearSubtitles()
    this.thumbnails?.destroy()
    this.thumbnails = null
    this.source = source
    this.set({ ...initialState, volume: this.video.volume, muted: this.video.muted, upscaling: this.state.upscaling })
    // A new video: try again what didn't work with the last one.
    if (this.upscale !== 'off' && !this.upscaler) this.setUpscaling(this.upscale)
    const video = this.video

    if (source.kind === 'dash') {
      this.set({ error: 'DASH streams are not supported yet.', waiting: false })
      return
    }

    if (source.kind === 'hls' && Hls.isSupported()) {
      // Windows: watched video leaves the web view after a while. Going back a
      // little further still finds it in AnymePlayr's own memory.
      // Ahead it holds at least 30 s; AnymePlayr has the next pieces ready anyway.
      const less = isWindows ? { backBufferLength: 30, maxBufferSize: 30_000_000 } : {}
      const hls = new Hls({ enableWorker: true, startPosition: startAt || -1, ...less })
      this.hls = hls
      hls.on(Hls.Events.MANIFEST_PARSED, (_, data) => {
        this.set({ levels: data.levels.map(toLevel), level: -1 })
        // Starting part-way: wait until that part is there. WebKit's clock can
        // stand still when it's told to play before the jump is done.
        if (startAt) video.addEventListener('canplay', () => this.play(), { once: true })
        else this.play()
      })
      hls.on(Hls.Events.LEVEL_SWITCHED, (_, data) => this.set({ activeLevel: data.level }))
      // Subtitles inside the stream (HLS subtitle groups).
      hls.subtitleDisplay = false
      hls.on(Hls.Events.SUBTITLE_TRACKS_UPDATED, (_, data) => {
        this.hlsSubs = data.subtitleTracks.map((t, i) => ({
          id: `hls:${i}`,
          label: t.name || t.lang || `Track ${i + 1}`,
        }))
        this.publishSubtitles()
      })
      // Its lines arrive bit by bit, with the stream's own times.
      hls.on(Hls.Events.SUBTITLE_FRAG_PROCESSED, () => this.arrangeAll())
      // WebKit switches new text tracks off by itself, and hls.js takes that as
      // the user's choice. hls.js also switches some on by itself, which would
      // show over a chosen file. Put back what was really chosen.
      hls.on(Hls.Events.SUBTITLE_TRACK_SWITCH, () => {
        setTimeout(() => {
          const id = this.state.subtitle
          if (this.hls !== hls) return
          const track = id?.startsWith('hls:') ? Number(id.slice(4)) : -1
          if (hls.subtitleTrack === track) return
          if (!this.mayRestore()) return
          hls.subtitleTrack = track
          hls.subtitleDisplay = track >= 0
        })
      })
      hls.on(Hls.Events.ERROR, (_, data) => this.onHlsError(data))
      hls.loadSource(source.src)
      hls.attachMedia(video)
      return
    }

    // Progressive files, or HLS on a webview with native support only.
    video.src = source.src
    if (startAt) video.currentTime = startAt
    video.play().catch(() => {})
  }

  private onHlsError(data: ErrorData) {
    if (!data.fatal || !this.hls) return
    if (data.details === Hls.ErrorDetails.MANIFEST_INCOMPATIBLE_CODECS_ERROR) {
      // Nothing to recover: this device has no decoder for it.
      this.set({ error: "This video format isn't supported.", waiting: false })
    } else if (data.type === Hls.ErrorTypes.MEDIA_ERROR && this.mediaRecoveries < 2) {
      this.mediaRecoveries++
      this.hls.recoverMediaError()
    } else if (data.type === Hls.ErrorTypes.NETWORK_ERROR) {
      const code = data.response?.code
      this.set({ error: `Couldn't load the stream${code ? ` (HTTP ${code})` : ''}.`, waiting: false })
    } else {
      this.set({ error: `Playback failed: ${data.details}`, waiting: false })
    }
  }

  play() {
    this.resting = false
    this.video.play().catch(() => {})
  }
  pause() {
    this.askedAt = performance.now()
    if (document.hidden) this.resting = true
    this.video.pause()
  }
  seek(time: number) {
    const d = this.video.duration
    this.video.currentTime = Math.max(0, Number.isFinite(d) ? Math.min(time, d - 0.1) : time)
  }
  setRate(rate: number) {
    this.video.playbackRate = rate
  }
  setVolume(volume: number) {
    const v = Math.min(1, Math.max(0, volume))
    if (isIOS) {
      this.systemVolume = v
      this.set({ volume: v })
      screen.setVolume(v).catch(() => {})
    } else this.video.volume = v
    // Zero mutes the video itself too, so it's silent even where the system volume can't be set.
    this.video.muted = v === 0
  }
  setMuted(muted: boolean) {
    this.video.muted = muted
  }
  setLevel(index: number) {
    if (!this.hls) return
    this.hls.currentLevel = index // -1 = automatic
    this.set({ level: index })
  }

  /** At most 5 times in 10 s, so AnymePlayr and WebKit can't fight forever. */
  private mayRestore() {
    const now = performance.now()
    this.restored = this.restored.filter((t) => now - t < 10_000)
    if (this.restored.length >= 5) return false
    this.restored.push(now)
    return true
  }

  addSubtitle(track: ExternalSubtitle) {
    if (this.external.has(track.id)) return
    this.external.set(track.id, track)
    this.publishSubtitles()
  }

  setBackground(on: boolean) {
    this.background = on
  }

  setStyledSubtitles(on: boolean) {
    if (on === this.styled) return
    this.styled = on
    // Show the current file again, the other way.
    const id = this.state.subtitle
    if (id && this.external.has(id)) void this.setSubtitle(id)
  }

  /** Draw an ASS file in a layer over the video. */
  private async drawAss(id: string, file: string, turn: number) {
    const { default: Renderer } = await import('assjs')
    if (turn !== this.subtitleTurn) return
    const layer = document.createElement('div')
    // The file comes from a website: nothing in it may reach outside this box.
    layer.style.cssText = 'position:absolute;inset:0;overflow:hidden;contain:strict;pointer-events:none'
    this.video.after(layer)
    // One line the renderer can't handle stops it for good, from inside a frame
    // callback. Catch that and show plain text instead. It picks up the
    // callback when it's made, so the wrapper is only needed until then.
    const { video } = this
    const nextFrame = video.requestVideoFrameCallback?.bind(video)
    if (nextFrame) {
      video.requestVideoFrameCallback = (draw) =>
        nextFrame((now, info) => {
          try {
            draw(now, info)
          } catch (e) {
            console.warn('styled subtitle failed, showing plain text', e)
            if (turn === this.subtitleTurn) void this.setSubtitle(id, false)
          }
        })
    }
    try {
      this.ass = { draw: new Renderer(file, this.video, { container: layer }), layer }
      this.ass.draw.delay = this.delay
      // It starts drawing on this event, which is long gone if the file took a
      // while to download.
      if (!this.video.paused) this.video.dispatchEvent(new Event('playing'))
    } catch (e) {
      layer.remove()
      throw e
    } finally {
      delete (video as Partial<HTMLVideoElement>).requestVideoFrameCallback
    }
  }

  private clearAss() {
    this.ass?.draw.destroy()
    this.ass?.layer.remove()
    this.ass = null
  }

  async setSubtitle(id: string | null, styled = this.styled) {
    const turn = ++this.subtitleTurn
    this.clearAss()
    this.shownTrack = null
    // Hide everything, then show the one asked for.
    for (const t of Array.from(this.video.textTracks)) t.mode = 'disabled'
    if (this.hls) {
      this.hls.subtitleDisplay = false
      this.hls.subtitleTrack = -1
    }
    this.set({ subtitle: id })
    if (!id) return
    if (id.startsWith('hls:') && this.hls) {
      this.hls.subtitleTrack = Number(id.slice(4))
      this.hls.subtitleDisplay = true
      return
    }
    const sub = this.external.get(id)
    if (!sub) return
    if (styled) {
      try {
        const res = await fetch(`${sub.src}?styled`)
        if (turn !== this.subtitleTurn) return
        if (res.ok && res.headers.get('content-type')?.startsWith('text/x-ssa')) {
          return await this.drawAss(id, await res.text(), turn)
        }
      } catch (e) {
        console.warn('styled subtitle failed, showing plain text', e)
      }
      if (turn !== this.subtitleTurn) return
    }
    let el = this.trackEls.get(id)
    if (!el) {
      try {
        // Fetched here (through AnymePlayr's proxy) and handed over as a blob, so
        // the <track> never needs cross-origin access.
        let res = await fetch(sub.src).catch(() => null)
        // A hiccup: once more. A refusal stays one.
        if (!res || res.status >= 500 || res.status === 429) {
          await new Promise((r) => setTimeout(r, 1500))
          if (turn !== this.subtitleTurn) return
          res = await fetch(sub.src)
        }
        if (!res.ok) throw new Error(`HTTP ${res.status}`)
        const vtt = await res.text()
        if (turn !== this.subtitleTurn) return
        el = document.createElement('track')
        el.kind = 'subtitles'
        el.label = sub.label
        const { track } = el
        el.addEventListener('load', () => this.arrangeCues(track))
        el.src = URL.createObjectURL(new Blob([vtt], { type: 'text/vtt' }))
        this.video.appendChild(el)
        this.trackEls.set(id, el)
      } catch (e) {
        console.warn('subtitle failed', e)
        if (turn !== this.subtitleTurn) return
        this.failedSubs.add(id)
        this.set({ subtitle: null, subtitleFailed: id })
        this.publishSubtitles()
        return
      }
    }
    if (this.state.subtitle !== id) return
    this.shownTrack = el
    el.track.mode = 'showing'
    this.arrangeCues(el.track)
  }

  /** iOS: the phone's volume, 0–1 (null until read, and elsewhere). */
  private systemVolume: number | null = null
  private cueOverride = false
  private cueOriginals = new WeakMap<VTTCue, Pick<VTTCue, 'line' | 'position' | 'align' | 'size' | 'snapToLines'>>()
  /** Seconds to show subtitles later, and the times the file gave each cue. */
  private delay = 0
  private cueTimes = new WeakMap<TextTrackCue, { start: number; end: number }>()
  private watchedTracks = new WeakSet<TextTrack>()

  setSubtitleDelay(seconds: number) {
    if (seconds === this.delay) return
    this.delay = seconds
    if (this.ass) this.ass.draw.delay = seconds
    this.arrangeAll()
  }

  private arrangeAll() {
    for (const t of Array.from(this.video.textTracks)) this.arrangeCues(t)
  }

  setCueOverride(on: boolean) {
    this.cueOverride = on
    for (const t of Array.from(this.video.textTracks)) this.watchTrack(t)
  }

  /** Re-place a track's cues now and whenever new ones arrive (hls.js adds them as it goes). */
  private watchTrack(track: TextTrack) {
    if (!this.watchedTracks.has(track)) {
      this.watchedTracks.add(track)
      track.addEventListener('cuechange', () => this.arrangeCues(track))
    }
    this.arrangeCues(track)
  }

  private arrangeCues(track: TextTrack) {
    this.placeCues(track)
    this.timeCues(track)
  }

  private timeCues(track: TextTrack) {
    for (const c of Array.from(track.cues ?? [])) {
      let own = this.cueTimes.get(c)
      if (!own) {
        if (!this.delay) continue
        own = { start: c.startTime, end: c.endTime }
        this.cueTimes.set(c, own)
      }
      const start = Math.max(0, own.start + this.delay)
      const end = Math.max(0, own.end + this.delay)
      if (c.startTime !== start) c.startTime = start
      if (c.endTime !== end) c.endTime = end
    }
  }

  private placeCues(track: TextTrack) {
    for (const c of Array.from(track.cues ?? [])) {
      if (!(c instanceof VTTCue)) continue
      const saved = this.cueOriginals.get(c)
      if (this.cueOverride) {
        if (!saved) this.cueOriginals.set(c, { line: c.line, position: c.position, align: c.align, size: c.size, snapToLines: c.snapToLines })
        if (c.line !== 'auto') c.line = 'auto'
        if (c.position !== 'auto') c.position = 'auto'
        if (c.align !== 'center') c.align = 'center'
        if (c.size !== 100) c.size = 100
        if (!c.snapToLines) c.snapToLines = true
      } else if (saved) {
        Object.assign(c, saved)
        this.cueOriginals.delete(c)
      }
    }
  }

  setUpscaling(how: Upscale) {
    this.upscale = how
    const turn = ++this.upscaleTurn
    this.upscaler?.destroy()
    this.upscaler = null
    this.set({ upscaling: how === 'off' ? 'off' : 'idle' })
    if (how === 'off') return
    import('./upscale')
      .then(async ({ Upscaler }) => {
        const upscaler = await Upscaler.create(this.video, how, this.upscaleColours, (upscaling) => {
          if (turn !== this.upscaleTurn) return
          if (upscaling === 'slow' || upscaling === 'failed') this.upscaler = null
          this.set({ upscaling })
        })
        if (turn !== this.upscaleTurn) upscaler.destroy()
        else if (!upscaler.ended) this.upscaler = upscaler
      })
      .catch((e) => {
        console.warn('upscaling is not possible', e)
        if (turn === this.upscaleTurn) this.set({ upscaling: 'failed' })
      })
  }

  setUpscaleColours(colours: UpscaleColours) {
    this.upscaleColours = colours
    this.upscaler?.setColours(colours)
  }

  async thumbnail(time: number) {
    const source = this.source
    if (!source) return null
    const { Thumbnails } = await import('./thumbnails')
    if (source !== this.source) return null
    this.thumbnails ??= new Thumbnails(source)
    return this.thumbnails.at(time)
  }

  canPictureInPicture() {
    const v = this.video as HTMLVideoElement & { webkitSupportsPresentationMode?: (m: string) => boolean }
    return document.pictureInPictureEnabled || !!v.webkitSupportsPresentationMode?.('picture-in-picture')
  }

  togglePictureInPicture() {
    const v = this.video as HTMLVideoElement & {
      webkitPresentationMode?: string
      webkitSetPresentationMode?: (m: string) => void
    }
    if (v.webkitSetPresentationMode) {
      v.webkitSetPresentationMode(v.webkitPresentationMode === 'picture-in-picture' ? 'inline' : 'picture-in-picture')
    } else if (document.pictureInPictureElement) {
      document.exitPictureInPicture().catch(() => {})
    } else {
      v.requestPictureInPicture?.().catch(() => {})
    }
  }

  private publishSubtitles() {
    const ext = Array.from(this.external.values()).filter((t) => !this.failedSubs.has(t.id)).map(({ id, label }) => ({ id, label }))
    this.set({ subtitles: [...this.hlsSubs, ...ext] })
  }

  private clearSubtitles() {
    this.subtitleTurn++
    this.clearAss()
    for (const el of this.trackEls.values()) {
      URL.revokeObjectURL(el.src)
      el.remove()
    }
    this.trackEls.clear()
    this.shownTrack = null
    this.failedSubs.clear()
    this.external.clear()
    this.hlsSubs = []
  }

  subscribe(cb: (s: PlayerState) => void) {
    this.listeners.add(cb)
    cb(this.state)
    return () => this.listeners.delete(cb)
  }

  destroy() {
    this.source = null
    this.thumbnails?.destroy()
    this.thumbnails = null
    this.upscaleTurn++
    this.upscaler?.destroy()
    this.upscaler = null
    this.teardownHls()
    this.clearSubtitles()
    this.off.forEach((f) => f())
    this.video.removeAttribute('src')
    this.video.load()
    this.listeners.clear()
  }

  private teardownHls() {
    this.hls?.destroy()
    this.hls = null
    this.mediaRecoveries = 0
  }

  private syncFromVideo() {
    const v = this.video
    let bufferedEnd = 0
    for (let i = 0; i < v.buffered.length; i++) {
      if (v.buffered.start(i) <= v.currentTime + 0.5) bufferedEnd = Math.max(bufferedEnd, v.buffered.end(i))
    }
    this.set({
      playing: !v.paused,
      time: v.currentTime,
      duration: Number.isFinite(v.duration) ? v.duration : 0,
      bufferedEnd,
      volume: this.systemVolume ?? v.volume,
      muted: v.muted,
      rate: v.playbackRate,
    })
  }

  private set(patch: Partial<PlayerState>) {
    this.state = { ...this.state, ...patch }
    for (const l of this.listeners) l(this.state)
  }
}

function toLevel(l: { height: number; bitrate: number }, index: number): Level {
  const label = l.height ? `${l.height}p` : `${Math.round(l.bitrate / 1000)} kbps`
  return { index, height: l.height, bitrate: l.bitrate, label }
}

function describeMediaError(err: MediaError | null): string {
  if (!err) return 'Playback failed.'
  return (
    {
      1: 'Playback was aborted.',
      2: 'A network error stopped playback.',
      3: "This video couldn't be decoded.",
      4: "This video format isn't supported.",
    }[err.code] ?? 'Playback failed.'
  )
}
