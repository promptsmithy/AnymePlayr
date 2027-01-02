<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte'
  import { initialState, type PlayerBackend, type PlayerState, type StreamSource } from './backend'
  import { WebBackend } from './webBackend'
  import Icon from './Icon.svelte'
  import { actionFor, config, isIOS, isWindows, subtitleCss, UPSCALERS, type Action } from './config.svelte'
  import { delayLabel, setSubtitleDelay, subtitleDelay } from './subtitleDelay.svelte'
  import { fullscreen, setFullscreen } from './fullscreen.svelte'

  /** Phones and tablets: tap shows controls, double tap seeks. */
  const isTouch = matchMedia('(hover: none) and (pointer: coarse)').matches
  import { setSleep, sleep, sleepLabel } from '../sleep.svelte'
  import { helpLog, remoteHost, settings, devLog, streamLabel, type Place, type DownloadItem, type Filler, type OptionGroup, type Skip, type StreamInfo, type SubtitleInfo } from '../bridge'

  let {
    title = '',
    subtitle = '',
    hasPrev = false,
    hasNext = false,
    nextGuessed = false,
    onEpisode,
    options = [],
    onOption,
    subtitleFiles = [],
    skips = [],
    filler = null,
    story = null,
    onTime,
    source,
    startAt = 0,
    streams,
    currentId,
    onPickStream,
    onClose,
    backLabel = 'Back to site',
    download = null,
    onDownload,
    place = null,
    onSend,
  }: {
    /** Episode / video title shown at the top. */
    title?: string
    /** Smaller line under the title: the show's name. */
    subtitle?: string
    hasPrev?: boolean
    hasNext?: boolean
    /** The next episode's address is a guess (no link found on the page). */
    nextGuessed?: boolean
    onEpisode: (to: 'prev' | 'next' | 'story') => void
    /** Servers, Sub/Dub… found on the page. */
    options?: OptionGroup[]
    onOption: (index: number, label: string) => void
    /** Subtitle files found on the page. */
    subtitleFiles?: SubtitleInfo[]
    /** Where the intro and outro are, if the site says so. */
    skips?: Skip[]
    filler?: Filler | null
    /** The episode after the filler that's next, if the way to it is known. */
    story?: number | null
    onTime?: (t: number, duration: number) => void
    source: StreamSource
    /** Where to start, in seconds (resuming). */
    startAt?: number
    streams: StreamInfo[]
    currentId: number
    onPickStream: (id: number) => void
    /** Called with the position the user stopped at. */
    onClose: (time: number) => void
    backLabel?: string
    /** This episode's download, if there is one. */
    download?: DownloadItem | null
    /** Save this video (null: best quality). Without it there's no button. */
    onDownload?: (height: number | null) => void
    /** This episode, for a phone that wants to go on with it. */
    place?: Omit<Place, 'position' | 'duration'> | null
    /** iPhone: go on with it on the computer. Without it there's no button. */
    onSend?: () => void
  } = $props()

  let video: HTMLVideoElement
  let backend: PlayerBackend | null = null
  let canPip = $state(false)
  let s = $state<PlayerState>({ ...initialState })
  let controlsVisible = $state(true)
  /** The settings sheet (⚙) and its pages. */
  let menu = $state<'none' | 'settings' | 'speed' | 'quality' | 'sources' | 'options' | 'subtitles' | 'sleep' | 'upscaling' | 'download'>('none')
  let seekPreview = $state<number | null>(null)
  let hideTimer: ReturnType<typeof setTimeout> | undefined
  let unsubscribe: (() => void) | undefined
  let flash = $state('')
  let flashTimer: ReturnType<typeof setTimeout> | undefined

  onMount(() => {
    backend = new WebBackend(video)
    canPip = backend.canPictureInPicture()
    let last = ''
    let lastTick = -1
    unsubscribe = backend.subscribe((st) => {
      s = st
      onTime?.(st.time, st.duration)
      const sig = `playing=${st.playing} waiting=${st.waiting} levels=${st.levels.length} err=${st.error}`
      const tick = Math.floor(st.time / 15)
      if (tick !== lastTick) devLog(`player t=${st.time.toFixed(1)}`)
      lastTick = tick
      if (sig !== last) devLog(`player ${sig} t=${st.time.toFixed(1)}/${st.duration.toFixed(0)}`)
      last = sig
    })
    loadedSrc = source.src // the reload effect below must not load it again
    backend.load(source, startAt)
    bump()
  })

  onDestroy(() => {
    unsubscribe?.()
    backend?.destroy()
    if (isWindows) settings.playerClosed().catch((e) => devLog(`player closed: ${e}`))
    clearTimeout(hideTimer)
    stopHolding()
  })

  // Offer the page's subtitle files (again after each load, which clears them).
  $effect(() => {
    void s.duration // re-run once a new video has loaded
    for (const f of subtitleFiles) backend?.addSubtitle({ id: `file:${f.id}`, label: f.label, src: f.src })
  })
  // Turn subtitles on by themselves: the preferred language, else the first
  // the site uses. One it only lists must be in the preferred language.
  // Again after each (re)load, which clears the tracks, and when one can't be
  // loaded: sites often have the same subtitles on a second server.
  function bestSubtitle() {
    const lang = config.subtitles.language.toLowerCase()
    const offered = new Set(subtitleFiles.filter((f) => f.offered).map((f) => `file:${f.id}`))
    const used = s.subtitles.filter((t) => !offered.has(t.id))
    const preferred = (t: { label: string }) => t.label.toLowerCase().includes(lang)
    return used.find(preferred) ?? s.subtitles.find(preferred) ?? used[0]
  }
  /** What the user picked for this video: a track, null for none; undefined: nothing yet. */
  let wanted: string | null | undefined
  let chosenFor = ''
  $effect(() => {
    if (chosenFor !== source.src) {
      chosenFor = source.src
      wanted = undefined
    }
    if (wanted && wanted === s.subtitleFailed) {
      wanted = undefined
      show("These subtitles didn't load")
    }
    if (s.subtitle || !s.subtitles.length || wanted === null) return
    // After a reload the picked one can take a moment to be back in the list.
    const pick = wanted ? s.subtitles.find((t) => t.id === wanted) : config.subtitles.auto ? bestSubtitle() : undefined
    if (pick) backend?.setSubtitle(pick.id)
  })
  let lastSubtitle: string | null = null
  function pickSubtitle(id: string | null) {
    wanted = id
    backend?.setSubtitle(id)
  }
  function toggleSubtitles() {
    if (s.subtitle) {
      lastSubtitle = s.subtitle
      pickSubtitle(null)
      show('Subtitles off')
    } else if (s.subtitles.length) {
      const t = s.subtitles.find((x) => x.id === lastSubtitle) ?? bestSubtitle() ?? s.subtitles[0]
      pickSubtitle(t.id)
      show(t.label)
    }
  }
  // WebKit also draws its own backdrop behind each cue: clear it, so only our style shows.
  const delayShow = $derived(subtitle || title)
  const delay = $derived(subtitleDelay(delayShow))
  function moveSubtitles(way: 1 | -1) {
    setSubtitleDelay(delayShow, delay + way * config.subtitles.delayStep)
  }
  function delayKey(way: 1 | -1) {
    if (!s.subtitle) return
    moveSubtitles(way)
    show(delay ? `Subtitles ${delayLabel(delay)}` : 'Subtitles on time')
  }
  /** Held down, a button keeps moving them. */
  let holding: ReturnType<typeof setTimeout> | undefined
  function holdDelay(way: 1 | -1) {
    stopHolding()
    moveSubtitles(way)
    const again = () => {
      moveSubtitles(way)
      holding = setTimeout(again, 80)
    }
    holding = setTimeout(again, 450)
  }
  const stopHolding = () => clearTimeout(holding)
  $effect(() => backend?.setSubtitleDelay(delay))
  const cueCss = $derived(
    `video::cue{${subtitleCss(config.subtitles)}}` +
      'video::-webkit-media-text-track-display-backdrop{background:transparent!important}' +
      'video::-webkit-media-text-track-display{background:transparent!important}',
  )
  $effect(() => backend?.setCueOverride(config.subtitles.override))
  $effect(() => backend?.setStyledSubtitles(config.subtitles.keepAss))
  $effect(() => backend?.setBackground(config.background.player))
  $effect(() => {
    if (isWindows) backend?.setUpscaling(config.upscale)
  })
  $effect(() => backend?.setUpscaleColours(config.upscaleColours))
  // For the log. Derived: `s` changes many times a second, these rarely.
  const problem = $derived(s.error ? `player: ${s.error}` : '')
  const upscalingNow = $derived(s.upscaling === 'off' ? '' : `upscaling with ${config.upscale}: ${s.upscaling}`)
  $effect(() => {
    if (problem) helpLog.line(problem)
  })
  $effect(() => {
    if (upscalingNow) helpLog.line(upscalingNow)
  })
  const upscaler = $derived(UPSCALERS.find((u) => u.id === config.upscale)?.name)
  const upscalingLabel = $derived(
    { off: 'Off', idle: 'Not needed now', on: upscaler, slow: 'Too slow on this PC', failed: 'Not possible here' }[s.upscaling],
  )
  $effect(() => {
    if (s.upscaling === 'slow') show('Upscaling is too slow on this PC')
  })

  // Lock screen, Control Center and media keys.
  $effect(() => {
    if (!('mediaSession' in navigator)) return
    navigator.mediaSession.metadata = new MediaMetadata({ title, artist: subtitle || 'AnymePlayr' })
  })
  function onSession(action: MediaSessionAction, handler: MediaSessionActionHandler | null) {
    try {
      navigator.mediaSession?.setActionHandler(action, handler)
    } catch {} // not known here
  }
  onMount(() => {
    onSession('play', () => backend?.play())
    onSession('pause', () => backend?.pause())
    onSession('seekto', (d) => d.seekTime !== undefined && backend?.seek(d.seekTime))
    return () => {
      for (const a of ['play', 'pause', 'seekto', 'seekbackward', 'seekforward', 'previoustrack', 'nexttrack'] as const) onSession(a, null)
      if ('mediaSession' in navigator) navigator.mediaSession.metadata = null
    }
  })
  // There's room for one pair of buttons, and iOS prefers the seconds: they're
  // only offered when there's no other episode.
  $effect(() => {
    const episodes = hasPrev || hasNext
    const step = (d: MediaSessionActionDetails) => d.seekOffset || config.seek.large
    onSession('seekbackward', episodes ? null : (d) => backend?.seek(s.time - step(d)))
    onSession('seekforward', episodes ? null : (d) => backend?.seek(s.time + step(d)))
    onSession('previoustrack', hasPrev ? () => onEpisode('prev') : null)
    onSession('nexttrack', hasNext ? () => goNext() : null)
  })

  // The sleep timer ran out.
  let slept = sleep.fired
  $effect(() => {
    if (sleep.fired === slept) return
    slept = sleep.fired
    stopCountdown()
    backend?.pause()
  })

  // Reload when the chosen stream changes.
  let loadedSrc = ''
  $effect(() => {
    if (backend && source.src !== loadedSrc) {
      loadedSrc = source.src
      backend.load(source, startAt)
    }
  })

  function hideSoon() {
    clearTimeout(hideTimer)
    hideTimer = setTimeout(() => {
      if (s.playing && menu === 'none') controlsVisible = false
    }, config.autoHideMs)
  }
  function bump() {
    controlsVisible = true
    hideSoon()
  }
  // Also when it starts by itself, or a menu closes: the time may be over by then.
  const watching = $derived(s.playing && !s.waiting && menu === 'none')
  $effect(() => {
    if (watching) hideSoon()
  })

  function show(msg: string) {
    hud = null // same place
    flash = msg
    clearTimeout(flashTimer)
    flashTimer = setTimeout(() => (flash = ''), 700)
  }

  const fmt = (t: number) => {
    if (!Number.isFinite(t) || t < 0) t = 0
    const h = Math.floor(t / 3600)
    const m = Math.floor((t % 3600) / 60)
    const sec = Math.floor(t % 60)
      .toString()
      .padStart(2, '0')
    return h ? `${h}:${m.toString().padStart(2, '0')}:${sec}` : `${m}:${sec}`
  }

  function seekBy(d: number) {
    backend?.seek(s.time + d)
    show(`${d > 0 ? '+' : '−'}${Math.abs(d)}s`)
  }

  function changeSpeed(dir: 1 | -1) {
    const i = config.speeds.indexOf(s.rate)
    const next = config.speeds[Math.min(config.speeds.length - 1, Math.max(0, (i < 0 ? config.speeds.indexOf(1) : i) + dir))]
    backend?.setRate(next)
    show(`${next}×`)
  }

  function changeVolume(d: number) {
    const v = Math.round(Math.min(1, Math.max(0, s.volume + d)) * 100) / 100
    backend?.setVolume(v)
    show(`Volume ${Math.round(v * 100)}%`)
  }

  const downloading = $derived(download?.status === 'downloading' || download?.status === 'queued')
  /** Best first, each height once (Rust takes the best stream of that height). */
  const qualities = $derived(
    [...s.levels].reverse().filter((l, i, all) => all.findIndex((o) => o.height === l.height) === i),
  )

  const fullscreenLabel = $derived(fullscreen.on ? 'Exit full screen' : 'Full screen')
  const toggleFullscreen = () => setFullscreen(!fullscreen.on)

  const run: Record<Action, () => void> = {
    playPause: () => (s.playing ? backend?.pause() : backend?.play()),
    seekBack: () => seekBy(-config.seek.small),
    seekForward: () => seekBy(config.seek.small),
    seekBackLarge: () => seekBy(-config.seek.large),
    seekForwardLarge: () => seekBy(config.seek.large),
    skip: () => (part ? skipPart(part) : seekBy(config.seek.skip)),
    volumeUp: () => changeVolume(config.volumeStep),
    volumeDown: () => changeVolume(-config.volumeStep),
    mute: () => backend?.setMuted(!s.muted),
    fullscreen: toggleFullscreen,
    speedDown: () => changeSpeed(-1),
    speedUp: () => changeSpeed(1),
    nextEpisode: () => hasNext && goNext(),
    prevEpisode: () => hasPrev && onEpisode('prev'),
    subtitles: toggleSubtitles,
    subtitlesEarlier: () => delayKey(-1),
    subtitlesLater: () => delayKey(1),
    close: () => {
      if (menu !== 'none') menu = 'none'
      else if (fullscreen.on) toggleFullscreen()
      else onClose(s.time)
    },
  }

  // A phone as the remote.
  onMount(() => {
    if (isIOS) return
    const unlisten = remoteHost.onCommand((c) => {
      switch (c.do) {
        case 'playPause': run.playPause(); break
        case 'pause':
          stopCountdown()
          backend?.pause()
          break
        case 'seek': backend?.seek(c.to); break
        case 'seekBy': seekBy(c.by); break
        case 'volume':
          if (s.muted) backend?.setMuted(false)
          backend?.setVolume(c.to)
          show(`Volume ${Math.round(c.to * 100)}%`)
          break
        case 'mute': run.mute(); break
        case 'skip': run.skip(); break
        case 'next': run.nextEpisode(); break
        case 'prev': run.prevEpisode(); break
        case 'choose': {
          const setting = settingsForRemote().find((x) => x.id === c.setting)
          setting?.choices.find((x) => x.id === c.choice)?.pick()
          break
        }
        case 'fullscreen': run.fullscreen(); break
      }
    })
    return () => void unlisten.then((f) => f())
  })
  function onKey(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.altKey) return
    if ((e.target as HTMLElement)?.tagName === 'INPUT' && (e.target as HTMLInputElement).type === 'text') return
    const action = actionFor(e.key)
    if (!action) return
    e.preventDefault()
    run[action]()
    bump()
  }

  // Seek bar
  let bar: HTMLDivElement
  let dragging = false
  function timeAt(clientX: number) {
    const r = bar.getBoundingClientRect()
    return Math.min(1, Math.max(0, (clientX - r.left) / r.width)) * s.duration
  }
  function barDown(e: PointerEvent) {
    if (!s.duration) return
    dragging = true
    bar.setPointerCapture(e.pointerId)
    backend?.seek(timeAt(e.clientX))
  }
  function barMove(e: PointerEvent) {
    if (!s.duration) return
    seekPreview = timeAt(e.clientX)
    if (dragging) backend?.seek(seekPreview)
  }
  // Small pictures above the bar. Not on touch screens: the finger hides them.
  let shot = $state.raw<HTMLCanvasElement | null>(null)
  let shotBox = $state<HTMLDivElement>()
  const withShots = $derived(config.thumbnails && !isIOS && Number.isFinite(s.duration) && s.duration > 60)
  /** One every 10 seconds of video is enough. */
  const shotAt = $derived(seekPreview === null || !withShots ? null : Math.floor(seekPreview / 10) * 10)
  $effect(() => {
    if (shotAt === null) {
      shot = null
      return
    }
    // The video itself comes first.
    if (untrack(() => s.waiting)) return
    let current = true
    backend?.thumbnail(shotAt).then((c) => current && c && (shot = c)).catch(() => {})
    return () => (current = false)
  })
  $effect(() => shotBox?.replaceChildren(...(shot ? [shot] : [])))
  function barUp() {
    dragging = false
  }

  // Volume slider: a glass track, dragged or scrolled.
  let vbar = $state<HTMLDivElement>()
  let vdrag = false
  /** The slider shows only after a tap on the volume button. */
  let volumeOpen = $state(false)
  $effect(() => {
    if (!controlsVisible) volumeOpen = false
  })
  const volumeShown = $derived(s.muted ? 0 : s.volume)
  const volumeIcon = $derived(volumeShown === 0 ? 'muted' : volumeShown < 0.34 ? 'volume0' : volumeShown < 0.67 ? 'volume1' : 'volume2')
  function volumeAt(clientX: number) {
    if (!vbar) return s.volume
    const r = vbar.getBoundingClientRect()
    return Math.round(Math.min(1, Math.max(0, (clientX - r.left) / r.width)) * 100) / 100
  }
  function vDown(e: PointerEvent) {
    vdrag = true
    vbar?.setPointerCapture(e.pointerId)
    vMove(e)
  }
  function vMove(e: PointerEvent) {
    if (!vdrag) return
    const v = volumeAt(e.clientX)
    backend?.setVolume(v)
    showHud({ kind: 'volume', value: v, side: false })
  }
  function vUp() {
    vdrag = false
    hideHud()
  }
  function vWheel(e: WheelEvent) {
    e.preventDefault()
    changeVolume(e.deltaY < 0 ? config.volumeStep : -config.volumeStep)
  }

  // Gestures: drag up/down on the left half for volume, right half for
  // brightness (a CSS filter on the video: AnymePlayr can't change the screen's).
  const BRIGHTNESS_KEY = 'anymeplayr.brightness'
  let brightness = $state(Math.min(1.5, Math.max(0.2, Number(sessionStorage.getItem(BRIGHTNESS_KEY)) || 1)))
  $effect(() => sessionStorage.setItem(BRIGHTNESS_KEY, String(brightness)))
  /** What is being dragged. `side`: with the slider at the side, for a drag on the video. */
  type Hud = { kind: 'volume' | 'brightness'; value: number; side: boolean }
  let hud = $state<Hud | null>(null)
  let hudTimer: ReturnType<typeof setTimeout> | undefined
  const hudIcon = $derived(hud?.kind === 'brightness' ? 'sun' : !hud?.value ? 'muted' : hud.value < 0.5 ? 'volume1' : 'volume2')
  function showHud(h: Hud) {
    clearTimeout(hudTimer)
    flash = '' // same place
    hud = h
  }
  function hideHud() {
    clearTimeout(hudTimer)
    hudTimer = setTimeout(() => (hud = null), 700)
  }
  onDestroy(() => clearTimeout(hudTimer))
  let gesture: { x: number; y: number; h: number; side: 'left' | 'right'; start: number; active: boolean } | null = null
  let swallowClick = false
  // Hold: faster until it's let go.
  const HOLD_MS = 500
  let holdTimer: ReturnType<typeof setTimeout> | undefined
  /** The speed to go back to, while holding. */
  let heldFrom = $state<number | null>(null)
  function holdStart(id: number) {
    if (!gesture || gesture.active || !s.playing || s.rate >= config.gestures.holdSpeed) return
    video.setPointerCapture(id)
    heldFrom = s.rate
    backend?.setRate(config.gestures.holdSpeed)
  }
  function holdEnd() {
    clearTimeout(holdTimer)
    if (heldFrom === null) return false
    backend?.setRate(heldFrom)
    heldFrom = null
    return true
  }
  onMount(() => {
    const left = () => {
      gesture = null
      holdEnd()
    }
    window.addEventListener('blur', left)
    return () => window.removeEventListener('blur', left)
  })
  onDestroy(() => clearTimeout(holdTimer))
  function gDown(e: PointerEvent) {
    swallowClick = false
    holdEnd()
    lastPointer = e.pointerType
    if (e.button !== 0) return
    const r = video.getBoundingClientRect()
    const side = e.clientX - r.left < r.width / 2 ? 'left' : 'right'
    const volumeNow = volumeShown
    gesture = { x: e.clientX, y: e.clientY, h: r.height, side, start: side === 'left' ? volumeNow : brightness, active: false }
    if (config.gestures.hold) holdTimer = setTimeout(() => holdStart(e.pointerId), HOLD_MS)
  }
  function gMove(e: PointerEvent) {
    const g = gesture
    if (!g) return
    // Let go where the player couldn't see it.
    if (e.buttons === 0) return gUp(e)
    if (heldFrom !== null) return
    const dy = g.y - e.clientY
    if (Math.hypot(dy, e.clientX - g.x) >= 12) clearTimeout(holdTimer)
    if (!g.active) {
      if (!config.gestures.enabled) return
      if (Math.abs(dy) < 12 || Math.abs(dy) < Math.abs(e.clientX - g.x) * 1.5) return
      g.active = true
      video.setPointerCapture(e.pointerId)
    }
    const delta = (dy / (g.h * 0.6)) * (config.gestures.sensitivity / 100)
    if (g.side === 'left') {
      const v = Math.round(Math.min(1, Math.max(0, g.start + delta)) * 100) / 100
      backend?.setVolume(v)
      showHud({ kind: 'volume', value: v, side: true })
    } else {
      let b = Math.min(1.5, Math.max(0.2, g.start + delta * 1.3))
      // A small catch at the normal brightness, so it's easy to go back to it.
      if (Math.abs(b - 1) < 0.04) b = 1
      brightness = Math.round(b * 100) / 100
      showHud({ kind: 'brightness', value: (brightness - 0.2) / 1.3, side: true })
    }
  }
  function gUp(e: PointerEvent) {
    const g = gesture
    gesture = null
    if (holdEnd()) swallowClick = true
    else if (g?.active) {
      swallowClick = true
      hideHud()
    } else if (g && e.pointerType === 'touch' && e.type === 'pointerup') tap(e)
  }

  // Touch: a tap shows or hides the controls; a double tap on the left or
  // right seeks back / forward, and each quick tap after it seeks again.
  let lastPointer = ''
  let lastTap = { t: 0, side: '' }
  let tapTimer: ReturnType<typeof setTimeout> | undefined
  let ripple = $state<{ side: 'left' | 'right'; seconds: number } | null>(null)
  let rippleTimer: ReturnType<typeof setTimeout> | undefined
  function tap(e: PointerEvent) {
    const r = video.getBoundingClientRect()
    const x = (e.clientX - r.left) / r.width
    const side = x < 0.4 ? 'left' : x > 0.6 ? 'right' : 'center'
    const now = performance.now()
    const quick = now - lastTap.t < 320 && lastTap.side === side
    const streak = ripple?.side === side && now - lastTap.t < 700
    lastTap = { t: now, side }
    clearTimeout(tapTimer)
    if (side !== 'center' && (quick || streak)) {
      doubleTapSeek(side)
      return
    }
    tapTimer = setTimeout(toggleControls, 300)
  }
  function doubleTapSeek(side: 'left' | 'right') {
    const step = config.seek.large
    backend?.seek(s.time + (side === 'left' ? -step : step))
    ripple = { side, seconds: (ripple?.side === side ? ripple.seconds : 0) + step }
    clearTimeout(rippleTimer)
    rippleTimer = setTimeout(() => (ripple = null), 700)
  }
  function toggleControls() {
    if (controlsVisible && menu === 'none') {
      clearTimeout(hideTimer)
      controlsVisible = false
    } else bump()
  }

  const fillerLabel = $derived(
    !config.episodes.fillerLabels ? '' : filler?.kind === 'filler' ? 'Filler' : filler?.kind === 'mixed' ? 'Part filler' : '',
  )
  /** Next is filler and there's a way past it. */
  const canPass = $derived(filler?.next === 'filler' && story != null)
  const passes = $derived(canPass && config.episodes.skipFiller)
  function goNext(pass = passes) {
    onEpisode(pass ? 'story' : 'next')
  }

  // Next episode countdown when the video ends.
  let countdown = $state<number | null>(null)
  let countdownTimer: ReturnType<typeof setInterval> | undefined
  let endedForSleep = false
  $effect(() => {
    if (s.ended && sleep.episode) {
      // "End of this episode": stay here.
      setSleep(null)
      endedForSleep = true
    } else if (!s.ended) endedForSleep = false
    if (s.ended && !endedForSleep && hasNext && config.episodes.autoNext && countdown === null) {
      // Nobody can see a countdown in the background, and iOS stops a silent app.
      countdown = document.hidden ? 0 : Math.max(0, config.episodes.autoNextSeconds)
      controlsVisible = true
      countdownTimer = setInterval(() => {
        if (countdown === null) return
        if (countdown <= 1) {
          stopCountdown()
          goNext()
        } else countdown--
      }, 1000)
      if (countdown === 0) {
        stopCountdown()
        goNext()
      }
    } else if (!s.ended && countdown !== null) stopCountdown()
  })
  function stopCountdown() {
    clearInterval(countdownTimer)
    countdown = null
  }
  onDestroy(() => clearInterval(countdownTimer))

  /** The intro or outro on screen now. Times beyond the end are for another
   *  cut of the episode. An outro with nothing after it isn't skipped: there
   *  the next episode follows. */
  const part = $derived.by(() => {
    if (!s.duration || skips.some((p) => p.end > s.duration + 5)) return null
    const now = skips.find((p) => s.time >= p.start && s.time < p.end - 1)
    return now && (now.kind === 'intro' || !hasNext || now.end < s.duration - 10) ? now : null
  })
  /** The seek bar in pieces: the intro and the outro are their own. */
  const videoLength = $derived(s.duration)
  const pieces = $derived.by(() => {
    const out: { from: number; to: number; name?: string }[] = []
    if (!videoLength) return [{ from: 0, to: 1 }]
    let at = 0
    const fits = skips.every((p) => p.end <= videoLength + 5)
    for (const p of fits ? [...skips].sort((a, b) => a.start - b.start) : []) {
      // Nothing shorter than a second: that's only a gap on the bar.
      const from = p.start - at > 1 ? p.start : at
      const to = videoLength - p.end > 1 ? p.end : videoLength
      if (to - from <= 1) continue
      if (from > at) out.push({ from: at, to: from })
      out.push({ from, to, name: p.kind === 'intro' ? 'Intro' : 'Outro' })
      at = to
    }
    if (at < videoLength) out.push({ from: at, to: videoLength })
    return out
  })
  const pieceName = (t: number) => pieces.find((p) => t >= p.from && t < p.to)?.name
  /** How much of a piece is done at this time, in percent. */
  const share = (p: { from: number; to: number }, t: number) => Math.min(1, Math.max(0, (t - p.from) / (p.to - p.from))) * 100
  // Once per intro: whoever goes back into it wants to see it.
  let skipped = ''
  $effect(() => {
    void s.time // again after dragging the seek bar
    if (!config.episodes.skipIntro || part?.kind !== 'intro' || !s.playing || dragging) return
    const key = `${source.src} ${part.start}`
    if (skipped === key) return
    skipped = key
    skipPart(part)
    show('Intro skipped')
  })
  const inOutro = $derived(skips.some((p) => p.kind === 'outro' && s.time >= p.start && p.end <= s.duration + 5))
  // A text, so that it's sent when something changed: once a second while it plays.
  const forRemote = $derived(
    isIOS || !config.remote
      ? ''
      : JSON.stringify({
          title,
          show: subtitle,
          playing: s.playing,
          time: Math.floor(s.time) || 0,
          duration: Math.floor(s.duration) || 0,
          volume: s.volume,
          muted: s.muted,
          skip: part ? `Skip ${part.kind}` : `+${config.seek.skip} s`,
          hasNext,
          hasPrev,
          fullscreen: fullscreen.on,
          settings: settingsForRemote(),
          watch: place && { ...place, position: Math.floor(s.time) || 0, duration: Math.floor(s.duration) || 0 },
        }),
  )
  /** The ⚙ menu for the phone. (JSON leaves out the functions.) */
  function settingsForRemote() {
    type Choice = { id: string; label: string; on: boolean; pick: () => void }
    const list: { id: string; name: string; now: string; choices: Choice[] }[] = []
    const add = (id: string, name: string, choices: Choice[]) =>
      list.push({ id, name, now: choices.find((c) => c.on)?.id ?? '', choices })
    if (s.levels.length > 1)
      add('quality', 'Quality', [
        { id: '-1', label: 'Auto', on: s.level === -1, pick: () => backend?.setLevel(-1) },
        ...[...s.levels].reverse().map((l) => ({ id: String(l.index), label: l.label, on: s.level === l.index, pick: () => backend?.setLevel(l.index) })),
      ])
    if (s.subtitles.length)
      add('subtitles', 'Subtitles', [
        { id: 'off', label: 'Off', on: !s.subtitle, pick: () => pickSubtitle(null) },
        ...s.subtitles.map((t) => ({ id: t.id, label: t.label, on: s.subtitle === t.id, pick: () => pickSubtitle(t.id) })),
      ])
    if (s.subtitle) {
      const delays = Array.from({ length: 21 }, (_, i) => (i - 10) / 2)
      if (!delays.includes(delay)) delays.push(delay)
      add('delay', 'Subtitle delay', delays.sort((a, b) => a - b).map((d) => ({
        id: String(d),
        label: delayLabel(d),
        on: d === delay,
        pick: () => setSubtitleDelay(delayShow, d),
      })))
    }
    options.forEach((g, n) =>
      add(`option${n}`, g.label || (g.items.length > 2 ? 'Server' : 'Version'), g.items.map((it) => ({
        id: String(it.index),
        label: it.label,
        on: it.current,
        pick: () => it.current || onOption(it.index, it.label),
      }))),
    )
    add('speed', 'Playback speed', config.speeds.map((r) => ({ id: String(r), label: r === 1 ? 'Normal' : `${r}×`, on: r === s.rate, pick: () => backend?.setRate(r) })))
    if (isWindows)
      add('upscaling', 'Upscaling', UPSCALERS.map((u) => ({ id: u.id, label: u.name, on: config.upscale === u.id, pick: () => (config.upscale = u.id) })))
    add('sleep', 'Sleep timer', [
      { id: 'off', label: 'Off', on: !sleep.until && !sleep.episode, pick: () => setSleep(null) },
      ...config.sleepMinutes.map((m) => ({ id: String(m), label: `${m} minutes`, on: sleep.minutes === m, pick: () => setSleep(m) })),
      { id: 'episode', label: 'End of this episode', on: sleep.episode, pick: () => setSleep('episode') },
    ])
    if (streams.length > 1)
      add('sources', 'Source', [...streams].sort((a, b) => b.id - a.id).map((st) => ({
        id: String(st.id),
        label: `${st.kind.toUpperCase()} ${streamLabel(st)}`,
        on: st.id === currentId,
        pick: () => onPickStream(st.id),
      })))
    return list
  }
  $effect(() => {
    if (forRemote) remoteHost.state(JSON.parse(forRemote))
  })

  function skipPart(p: Skip) {
    backend?.seek(Math.min(p.end, s.duration))
  }

  /** Near the end of an episode the Skip button becomes Next episode. */
  const ending = $derived(
    hasNext && s.duration > 0 && (inOutro || s.duration - s.time <= config.episodes.nextButtonAt),
  )
  const subtitleLabel = $derived.by(() => {
    const label = s.subtitles.find((t) => t.id === s.subtitle)?.label ?? 'Off'
    return label === 'Subtitles' ? 'On' : label // the site gave it no name
  })
  const optionLabel = $derived(
    options.map((g) => g.items.find((i) => i.current)?.label ?? '').filter(Boolean).join(' · ') || 'Choose',
  )
  const canPickDownload = $derived(
    !!onDownload && qualities.length > 1 && download?.status !== 'done' && !downloading,
  )
  const pageTitle: Record<string, string> = {
    quality: 'Quality',
    speed: 'Playback speed',
    subtitles: 'Subtitles',
    options: 'Server',
    sources: 'Sources on this page',
    sleep: 'Sleep timer',
    upscaling: 'Upscaling',
    download: 'Download',
  }
  const downloadLabel = $derived(
    download?.status === 'done'
      ? 'Downloaded'
      : downloading
        ? `${Math.floor((download?.progress ?? 0) * 100)}%`
        : canPickDownload
          ? 'Choose quality ›'
          : 'Start',
  )
  function settingsDownload() {
    if (download?.status === 'done' || downloading) return
    if (canPickDownload) menu = 'download'
    else choose(() => onDownload?.(qualities[0]?.height || null))
  }
  function choose(f: () => void) {
    f()
    menu = 'none'
  }

  const pct = (t: number) => (s.duration ? (t / s.duration) * 100 : 0)
  const qualityLabel = $derived(
    s.level === -1
      ? `Auto${s.activeLevel >= 0 && s.levels[s.activeLevel] ? ` (${s.levels[s.activeLevel].label})` : ''}`
      : (s.levels[s.level]?.label ?? 'Auto'),
  )
  const hostOf = (u: string) => {
    try {
      return new URL(u).hostname
    } catch {
      return u
    }
  }
  </script>

<svelte:window onkeydown={onKey} />
<svelte:head>{@html `<style>${cueCss}</style>`}</svelte:head>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class={['player', { idle: !controlsVisible, touch: isTouch }]}
  style:--sub-raise="{config.subtitles.raise}vh"
  style:--video-filter={brightness !== 1 ? `brightness(${brightness})` : null}
  onpointermove={(e) => e.pointerType !== 'touch' && bump()}
  onpointerdown={(e) => (e.pointerType !== 'touch' || e.target !== video) && bump()}
>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={video}
    playsinline
    onpointerdown={gDown}
    onpointermove={gMove}
    onpointerup={gUp}
    onpointercancel={gUp}
    onlostpointercapture={gUp}
    onclick={() => {
      // Touch taps are handled in `tap` (show controls, double-tap seek).
      if (lastPointer === 'touch') return
      if (swallowClick) swallowClick = false
      else if (menu !== 'none') menu = 'none'
      else run.playPause()
    }}
    ondblclick={() => lastPointer !== 'touch' && toggleFullscreen()}
  ></video>

  {#if s.waiting && !s.error}<div class="spinner" aria-label="Loading"></div>{/if}
  {#if flash}<div class="flash glass dark">{flash}</div>{/if}
  {#if heldFrom !== null}<div class="held glass dark">{config.gestures.holdSpeed}×</div>{/if}
  {#if ripple}
    <div class={['ripple', 'glass', 'dark', ripple.side]}>
      <Icon name={ripple.side === 'left' ? 'back' : 'forward'} size={22} />
      <span>{ripple.side === 'left' ? '−' : '+'}{ripple.seconds}s</span>
    </div>
  {/if}
  {#if (isTouch || !s.playing) && (!s.waiting || s.error) && !hud}
    <!-- One big play/pause in the middle; seeking lives in the bottom bar. -->
    <button class="center-play" onclick={run.playPause} title="Play/Pause" aria-label={s.playing ? 'Pause' : 'Play'}
      ><Icon name={s.playing ? 'pause' : 'play'} size={46} /></button
    >
  {/if}
  {#if hud}
    <div class="hud-value">
      <Icon name={hudIcon} size={40} />
      <span>{Math.round((hud.kind === 'brightness' ? brightness : hud.value) * 100)}%</span>
    </div>
    {#if hud.side}
      <div class={['hud', 'glass', 'dark', hud.kind === 'volume' ? 'left' : 'right']}>
        <Icon name={hudIcon} size={18} />
        <div class="hud-track">
          <div class="hud-fill" style:height="{Math.round(hud.value * 100)}%"></div>
          {#if hud.kind === 'brightness'}
            <!-- Normal brightness (100%): the video as it is. -->
            <div class={['hud-mark', { at: brightness === 1 }]} style:bottom="{(0.8 / 1.3) * 100}%" title="Normal"></div>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
  {#if s.error}
    <div class="error">
      <p>{s.error}</p>
      {#if streams.length > 1}<p class="dim">Try another source: ⚙ → Sources.</p>{/if}
    </div>
  {/if}

  <div class="top">
    <button class="icon round-btn glass dark" onclick={() => onClose(s.time)} title="{backLabel} (Esc)" aria-label={backLabel}
      ><Icon name="chevronLeft" size={24} /></button
    >
    {#if title}
      <span class="heading" title={subtitle ? `${title} — ${subtitle}` : title}>
        <span class="title">{title}{#if fillerLabel}<span class="filler">{fillerLabel}</span>{/if}</span>
        {#if subtitle}<span class="show">{subtitle}</span>{/if}
      </span>
    {/if}
    <span class="spacer"></span>
    {#if onSend}
      <button class="icon round-btn glass dark" onclick={onSend} title="Continue on the computer" aria-label="Continue on the computer"><Icon name="computer" size={22} /></button>
    {/if}
  </div>

  {#if countdown !== null && countdown >= 0}
    <div class="next-card glass dark">
      <p>{passes ? `Episode ${story}` : 'Next episode'} in <b>{countdown}</b>…</p>
      {#if passes}<p class="note">Skipping filler</p>{:else if filler?.next === 'filler' && config.episodes.fillerLabels}<p class="note">It's filler</p>{/if}
      <div>
        <button class="primary" onclick={() => (stopCountdown(), goNext())}>Play now</button>
        {#if canPass && (passes || config.episodes.fillerLabels)}
          <button onclick={() => (stopCountdown(), goNext(!passes))}>{passes ? 'Watch the filler' : `Skip to ${story}`}</button>
        {/if}
        <button onclick={() => { clearInterval(countdownTimer); countdown = -1 }}>Cancel</button>
      </div>
    </div>
  {/if}

  <div class="bottom">
    <div class="above">
      {#if countdown !== null && countdown >= 0}
        <!-- The countdown card takes this place. -->
      {:else if part}
        <button class="pill glass dark" onclick={run.skip} title="Skip {part.kind} (S)">Skip {part.kind}</button>
      {:else if ending}
        <button class="pill glass dark" onclick={() => goNext()} title="Next episode (Shift+N)">{passes ? `Episode ${story}` : 'Next episode'} <Icon name="next" size={14} /></button>
      {:else}
        <button class="pill glass dark" onclick={run.skip} title="Skip {config.seek.skip}s (S)">Skip {config.seek.skip}s</button>
      {/if}
    </div>

    <div
      class="bar"
      bind:this={bar}
      onpointerdown={barDown}
      onpointermove={barMove}
      onpointerup={barUp}
      onpointerleave={() => (seekPreview = null)}
      role="slider"
      aria-label="Seek"
      aria-valuemin={0}
      aria-valuemax={s.duration}
      aria-valuenow={s.time}
      tabindex="-1"
    >
      <div class="tracks">
        {#each pieces as p, n (n)}
          <div class="track" style:flex-grow={p.to - p.from}>
            <div class="buffered" style:width="{share(p, s.bufferedEnd)}%"></div>
            <div class="played" style:width="{share(p, s.time)}%"></div>
          </div>
        {/each}
      </div>
      <div class="thumb" style:left="{pct(s.time)}%"></div>
      {#if seekPreview !== null}
        <div class={['preview', { shots: shot }]} style:--at="{pct(seekPreview)}%">{#if shot}<div class="shot" bind:this={shotBox}></div>{/if}{#if pieceName(seekPreview)}{pieceName(seekPreview)} · {/if}{fmt(seekPreview)}</div>
      {/if}
    </div>

    <div class="row">
      <div class="group glass dark">
        {#if hasPrev}<button class="icon" onclick={() => onEpisode('prev')} title="Previous episode (Shift+P)" aria-label="Previous episode"><Icon name="prev" size={20} /></button>{/if}
        <button class="icon" onclick={run.playPause} title="Play/Pause (Space)" aria-label={s.playing ? 'Pause' : 'Play'}><Icon name={s.playing ? 'pause' : 'play'} size={22} /></button>
        {#if hasNext}
          <button
            class="icon"
            onclick={() => goNext()}
            title={nextGuessed ? 'Next episode: guessed address (Shift+N)' : 'Next episode (Shift+N)'}
            aria-label="Next episode"><Icon name="next" size={20} /></button
          >
        {/if}
      </div>
      <div class="group glass dark volume" onwheel={vWheel}>
        <button class="icon" onclick={() => (volumeOpen = !volumeOpen)} title="Volume (M mutes)" aria-label="Volume" aria-expanded={volumeOpen}
          ><Icon name={volumeIcon} size={20} /></button
        >
        {#if volumeOpen}
        <div
          class="vbar"
          bind:this={vbar}
          onpointerdown={vDown}
          onpointermove={vMove}
          onpointerup={vUp}
          onpointercancel={vUp}
          role="slider"
          aria-label="Volume"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(volumeShown * 100)}
          tabindex="-1"
        >
          <div class="vtrack"><div class="vfill" style:width="{volumeShown * 100}%"></div></div>
        </div>
        {/if}
      </div>
      <div class="group glass dark time">{fmt(s.time)} / {fmt(s.duration)}</div>
      <span class="spacer"></span>
      <div class="group glass dark">
        <button class="icon seek" onclick={run.seekBackLarge} title="Back {config.seek.large}s (J)" aria-label="Back {config.seek.large} seconds"
          ><Icon name="back" size={24} /><b>{config.seek.large}</b></button
        >
        <button class="icon seek" onclick={run.seekForwardLarge} title="Forward {config.seek.large}s (L)" aria-label="Forward {config.seek.large} seconds"
          ><Icon name="forward" size={24} /><b>{config.seek.large}</b></button
        >
        {#if s.subtitles.length}
          <button class={['icon', 'cc', { on: !!s.subtitle }]} onclick={toggleSubtitles} title="Subtitles (C)" aria-pressed={!!s.subtitle}><span>CC</span></button>
        {/if}
        <button class="icon" onclick={() => (menu = menu === 'none' ? 'settings' : 'none')} title="Settings" aria-label="Settings"><Icon name="gear" size={22} /></button>
        {#if canPip}
          <button class="icon" onclick={() => backend?.togglePictureInPicture()} title="Picture in picture" aria-label="Picture in picture"><Icon name="pip" size={21} /></button>
        {/if}
        {#if isWindows}
          <!-- On a Mac the window has its own button, and a phone is always full screen. -->
          <button class="icon" onclick={toggleFullscreen} title="{fullscreenLabel} (F)" aria-label={fullscreenLabel}
            ><Icon name={fullscreen.on ? 'exitFullscreen' : 'fullscreen'} size={21} /></button
          >
        {/if}
      </div>
    </div>
  </div>

  {#if menu !== 'none'}
    <!-- A tap anywhere outside the sheet closes it. -->
    <div class="backdrop" role="presentation" onpointerdown={(e) => e.stopPropagation()} onclick={() => (menu = 'none')}></div>
    <div class="sheet glass dark" role="dialog" tabindex="-1" aria-label="Player settings" onpointerdown={(e) => e.stopPropagation()}>
      {#if menu === 'settings'}
        {#if s.levels.length > 1}
          <button class="item" onclick={() => (menu = 'quality')}><span>Quality</span><span class="val">{qualityLabel} ›</span></button>
        {/if}
        <button class="item" onclick={() => (menu = 'speed')}
          ><span>Playback speed</span><span class="val">{s.rate === 1 ? 'Normal' : `${s.rate}×`} ›</span></button
        >
        <button class="item" onclick={() => (menu = 'subtitles')}
          ><span>Subtitles</span><span class="val">{s.subtitles.length ? subtitleLabel : 'None'} ›</span></button
        >
        {#if isWindows}
          <button class="item" onclick={() => (menu = 'upscaling')}><span>Upscaling</span><span class="val">{upscalingLabel} ›</span></button>
        {/if}
        <button class="item" onclick={() => (menu = 'sleep')}><span>Sleep timer</span><span class="val">{sleepLabel()} ›</span></button>
        <button class="item" onclick={() => (menu = 'options')}><span>Server</span><span class="val">{options.length ? optionLabel : 'None'} ›</span></button>
        {#if streams.length > 1}
          <button class="item" onclick={() => (menu = 'sources')}><span>Sources</span><span class="val">{streams.length} ›</span></button>
        {/if}
        {#if onDownload}
          <button class="item" onclick={settingsDownload}><span>Download</span><span class="val">{downloadLabel}</span></button>
        {/if}
      {:else}
        <button class="item head" onclick={() => (menu = 'settings')}><Icon name="chevronLeft" size={18} /> {pageTitle[menu]}</button>
        {#if menu === 'quality'}
          <button class={['item', { on: s.level === -1 }]} onclick={() => choose(() => backend?.setLevel(-1))}>Auto</button>
          {#each [...s.levels].reverse() as l (l.index)}
            <button class={['item', { on: s.level === l.index }]} onclick={() => choose(() => backend?.setLevel(l.index))}>{l.label}</button>
          {/each}
        {:else if menu === 'speed'}
          {#each config.speeds as r (r)}
            <button class={['item', { on: r === s.rate }]} onclick={() => choose(() => backend?.setRate(r))}>{r === 1 ? 'Normal' : `${r}×`}</button>
          {/each}
        {:else if menu === 'upscaling'}
          {#each UPSCALERS as u (u.id)}
            <button class={['item', { on: config.upscale === u.id }]} onclick={() => choose(() => (config.upscale = u.id))}
              ><span>{u.name}</span>{#if u.hint}<span class="val">{u.hint}</span>{/if}</button
            >
          {/each}
        {:else if menu === 'sleep'}
          <button class={['item', { on: !sleep.until && !sleep.episode }]} onclick={() => choose(() => setSleep(null))}>Off</button>
          {#each config.sleepMinutes as m (m)}
            <button class={['item', { on: sleep.minutes === m }]} onclick={() => choose(() => setSleep(m))}>{m} minutes</button>
          {/each}
          <button class={['item', { on: sleep.episode }]} onclick={() => choose(() => setSleep('episode'))}>End of this episode</button>
        {:else if menu === 'subtitles' && !s.subtitles.length}
          <p class="dim small">This video has no subtitles. If the site shows them, choose another server.</p>
        {:else if menu === 'options' && !options.length}
          <p class="dim small">AnymePlayr found no server or Sub/Dub choice on this page.</p>
        {:else if menu === 'subtitles'}
          <button class={['item', { on: !s.subtitle }]} onclick={() => choose(() => pickSubtitle(null))}>Off</button>
          {#each s.subtitles as t (t.id)}
            <button class={['item', { on: s.subtitle === t.id }]} onclick={() => choose(() => pickSubtitle(t.id))}>{t.label}</button>
          {/each}
          {#if s.subtitle}
            <div class="delay">
              <span>Delay</span>
              {#each [-1, 1] as const as way (way)}
                <button
                  aria-label={way < 0 ? 'Subtitles earlier' : 'Subtitles later'}
                  title={way < 0 ? 'Earlier (Z)' : 'Later (X)'}
                  onpointerdown={() => holdDelay(way)}
                  onpointerup={stopHolding}
                  onpointerleave={stopHolding}
                  onpointercancel={stopHolding}
                  onclick={(e) => e.detail === 0 && moveSubtitles(way)}>{way < 0 ? '−' : '+'}</button
                >
              {/each}
              <button class="now" disabled={!delay} title="Back to none" onclick={() => setSubtitleDelay(delayShow, 0)}>{delayLabel(delay)}</button>
            </div>
          {/if}
        {:else if menu === 'options'}
          {#each options as g, n (n)}
            <p class="dim group">{g.label || (g.items.length > 2 ? 'Server' : 'Version')}</p>
            <div class="chips">
              {#each g.items as it (it.index)}
                <button class={{ on: it.current }} disabled={it.current} onclick={() => choose(() => onOption(it.index, it.label))}>{it.label}</button>
              {/each}
            </div>
          {/each}
          <p class="dim small">AnymePlayr clicks it on the site and plays what loads.</p>
        {:else if menu === 'sources'}
          {#each [...streams].sort((a, b) => b.id - a.id) as st (st.id)}
            <button class={['item', { on: st.id === currentId }]} onclick={() => choose(() => onPickStream(st.id))}>
              <span class="src"><b>{st.kind.toUpperCase()}</b> {streamLabel(st)} <span class="dim">· {hostOf(st.url)}</span></span>
            </button>
          {/each}
        {:else if menu === 'download'}
          {#each qualities as l (l.index)}
            <button class="item" onclick={() => choose(() => onDownload?.(l.height || null))}>{l.label}</button>
          {/each}
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .player {
    /* White, like the system players: no coloured highlights over video. */
    --p-accent: #fff;
    --p-fg: #fff;
    --p-bg: rgba(0, 0, 0, 0.72);
    position: fixed;
    inset: 0;
    z-index: 10;
    background: #000;
    color: var(--p-fg);
    overflow: hidden;
  }
  .player.idle { cursor: none; }
  video { width: 100%; height: 100%; object-fit: contain; display: block; filter: var(--video-filter, none); touch-action: none; -webkit-touch-callout: none; -webkit-user-select: none; user-select: none; }

  .top, .bottom {
    position: absolute;
    left: 0;
    right: 0;
    transition: opacity 0.25s;
  }
  .top, .bottom, .center-play, .flash, .held, .ripple, .hud, .hud-value, .error, .next-card, .backdrop, .sheet, .spinner { z-index: 1; }
  .idle .top, .idle .bottom, .idle .center-play { opacity: 0; pointer-events: none; }
  .center-play {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: 96px;
    height: 96px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    filter: drop-shadow(0 2px 6px rgba(0, 0, 0, 0.5));
    transition: opacity 0.25s;
  }
  .center-play:hover { background: none; }
  .held {
    position: absolute;
    left: 50%;
    top: max(18px, var(--safe-top));
    transform: translateX(-50%);
    padding: 7px 14px;
    border-radius: 999px;
    font-size: 14px;
    font-weight: 600;
    pointer-events: none;
  }
  .ripple {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 18px 22px;
    border-radius: 999px;
    font-size: 14px;
    font-weight: 600;
    pointer-events: none;
  }
  .ripple.left { left: 10%; }
  .ripple.right { right: 10%; }
  .top {
    top: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: max(10px, var(--safe-top)) max(10px, var(--safe-right)) 24px
      max(6px, var(--safe-left));
    background: linear-gradient(var(--p-bg), transparent);
  }
  .filler { margin-left: 8px; padding: 2px 8px; border-radius: 999px; background: rgba(255, 255, 255, 0.18); font-size: 11px; font-weight: 500; vertical-align: 1px; }
  .heading { display: flex; flex-direction: column; min-width: 0; line-height: 1.25; }
  .show { font-size: 12px; opacity: 0.7; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 15px;
    font-weight: 600;
    text-shadow: 0 1px 3px rgba(0, 0, 0, 0.6);
  }
  .next-card {
    position: absolute;
    right: 24px;
    bottom: 116px;
    padding: 14px 18px;
    border-radius: 18px;
  }
  .next-card p { margin: 0 0 10px; }
  .next-card .note { margin-top: -6px; font-size: 13px; opacity: 0.7; }
  .next-card div { display: flex; gap: 8px; }
  .next-card .primary { background: rgba(255, 255, 255, 0.28); font-weight: 600; border-radius: 999px; }
  .bottom {
    bottom: 0;
    padding: 40px max(16px, var(--safe-right)) max(10px, var(--safe-bottom))
      max(16px, var(--safe-left));
    background: linear-gradient(transparent, var(--p-bg));
  }
  .above { display: flex; justify-content: flex-end; margin-bottom: 6px; }
  .above .pill { font-size: 14px; font-weight: 500; padding: 8px 16px; }
  /* Rounded glass groups, as in the drawing. */
  .group { display: flex; align-items: center; gap: 2px; padding: 4px 6px; border-radius: 999px; }
  .group .icon { width: 40px; height: 40px; }
  .group.time { margin-left: 0; padding: 0 16px; height: 48px; font-size: 14px; font-variant-numeric: tabular-nums; }
  .round-btn { width: 44px; height: 44px; }
  .cc span {
    display: inline-block;
    padding: 1px 5px;
    border: 2px solid currentColor;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 800;
    line-height: 1.2;
    opacity: 0.85;
  }
  .cc.on span { background: var(--p-fg); color: #000; border-color: var(--p-fg); opacity: 1; }
  button {
    color: var(--p-fg);
    padding: 6px 10px;
    border-radius: 6px;
    font-size: 13px;
    white-space: nowrap;
  }
  button:hover { background: rgba(255, 255, 255, 0.12); }
  .pill { display: inline-flex; align-items: center; gap: 6px; border-radius: 999px; padding: 7px 14px; }
  .icon { display: inline-flex; align-items: center; justify-content: center; padding: 6px; border-radius: 999px; }
  .seek { position: relative; width: 36px; height: 36px; }
  .seek b { position: absolute; font-size: 8.5px; font-weight: 700; top: 50%; left: 50%; transform: translate(-50%, -42%); }

  .bar { position: relative; height: 18px; cursor: pointer; touch-action: none; }
  .tracks {
    position: absolute;
    left: 0;
    right: 0;
    top: 7px;
    height: 4px;
    display: flex;
    gap: 3px;
    transition: height 0.1s, top 0.1s;
  }
  .track {
    position: relative;
    flex: 0 1 0;
    min-width: 0;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.22);
    overflow: hidden;
  }
  .bar:hover .tracks { height: 6px; top: 6px; }
  .buffered, .played { position: absolute; left: 0; top: 0; bottom: 0; }
  .buffered { background: rgba(255, 255, 255, 0.35); }
  .played { background: var(--p-accent); }
  .thumb {
    position: absolute;
    top: 3px;
    width: 12px;
    height: 12px;
    margin-left: -6px;
    border-radius: 50%;
    background: var(--p-accent);
    opacity: 0;
  }
  .bar:hover .thumb { opacity: 1; }
  .preview {
    position: absolute;
    bottom: 22px;
    left: var(--at);
    transform: translateX(-50%);
    padding: 3px 7px;
    border-radius: 4px;
    pointer-events: none;
    text-align: center;
    background: var(--p-bg);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .preview.shots { left: clamp(92px, var(--at), calc(100% - 92px)); padding: 4px 4px 5px; border-radius: 10px; }
  .shot { width: 176px; margin-bottom: 4px; }
  .shot > :global(canvas) { display: block; width: 100%; border-radius: 7px; }

  .row { display: flex; align-items: center; gap: 10px; margin-top: 6px; }
  .spacer { flex: 1; }
  .time { font-size: 13px; font-variant-numeric: tabular-nums; margin-left: 6px; text-shadow: 0 1px 3px rgba(0, 0, 0, 0.6); }
  /* Volume: a glass capsule that grows on hover, like the macOS controls. */
  .volume { display: flex; align-items: center; gap: 2px; }
  .vbar { width: 110px; margin-right: 8px; height: 22px; display: flex; align-items: center; cursor: pointer; touch-action: none; }
  .vtrack {
    position: relative;
    width: 100%;
    height: 6px;
    border-radius: 999px;
    overflow: hidden;
    background: rgba(255, 255, 255, 0.16);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.35), 0 1px 0 rgba(255, 255, 255, 0.12);
    -webkit-backdrop-filter: blur(8px);
    backdrop-filter: blur(8px);
    transition: height 0.15s ease;
  }
  .volume:hover .vtrack { height: 9px; }
  .vfill {
    height: 100%;
    border-radius: inherit;
    background: linear-gradient(180deg, #fff, rgba(255, 255, 255, 0.82));
    box-shadow: 0 0 8px rgba(255, 255, 255, 0.35);
  }

  /* The value while dragging: large, but the video stays visible through it. */
  .hud-value {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 52px;
    font-weight: 600;
    line-height: 1;
    font-variant-numeric: tabular-nums;
    opacity: 0.5;
    filter: drop-shadow(0 1px 4px rgba(0, 0, 0, 0.7));
    pointer-events: none;
  }
  /* Gesture readout: a vertical glass capsule on the side being dragged. */
  .hud {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 14px 10px;
    border-radius: 999px;
    pointer-events: none;
  }
  .hud.left { left: 28px; }
  .hud.right { right: 28px; }
  .hud-track {
    position: relative;
    width: 6px;
    height: 140px;
    border-radius: 999px;
    overflow: hidden;
    background: rgba(255, 255, 255, 0.18);
  }
  .hud-track:has(.hud-mark) { overflow: visible; }
  .hud-mark {
    position: absolute;
    left: -5px;
    right: -5px;
    height: 2px;
    margin-bottom: -1px;
    border-radius: 1px;
    background: rgba(255, 255, 255, 0.9);
    box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.35);
    transition: left 0.15s, right 0.15s;
  }
  .hud-mark.at { left: -8px; right: -8px; }
  .hud-fill { position: absolute; left: 0; right: 0; bottom: 0; background: #fff; border-radius: inherit; }

  .backdrop { position: absolute; inset: 0; }
  /* Settings sheet, bottom right. */
  .sheet {
    position: absolute;
    right: max(16px, var(--safe-right));
    bottom: max(56px, calc(var(--safe-bottom) + 50px));
    width: min(320px, 80vw);
    max-height: min(70vh, 420px);
    overflow: auto;
    padding: 6px;
    border-radius: 16px;
    animation: rise 0.16s ease-out;
  }
  /* Darker than other glass: it lies over a bright video. */
  .sheet.glass.dark { background: rgba(20, 20, 24, 0.82); }
  /* Subtitles move up while the controls show, so the bar never covers them. */
  video::-webkit-media-text-track-container { transition: transform 0.25s; transform: translateY(calc(var(--sub-raise) * -1)); }
  .player:not(.idle) video::-webkit-media-text-track-container { transform: translateY(calc(var(--sub-raise) * -1 - 120px)); }
  @keyframes rise { from { transform: translateY(8px); opacity: 0; } }
  .item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 11px 12px;
    border-radius: 10px;
    font-size: 14px;
    text-align: left;
  }
  .item .val { opacity: 0.65; overflow: hidden; text-overflow: ellipsis; }
  .delay { display: flex; align-items: center; gap: 6px; margin-top: 4px; padding: 8px 10px 4px; border-top: 1px solid rgba(255, 255, 255, 0.12); font-size: 13px; }
  .delay span { flex: 1; }
  .delay button { min-width: 34px; height: 30px; border: 0; border-radius: 15px; background: rgba(255, 255, 255, 0.14); color: inherit; font: inherit; touch-action: manipulation; -webkit-user-select: none; user-select: none; }
  .delay button:nth-of-type(1) { order: 1; }
  .delay button:nth-of-type(2) { order: 3; }
  .delay .now { order: 2; min-width: 84px; background: none; font-variant-numeric: tabular-nums; }
  .delay .now:disabled { opacity: 0.6; }
  .item.head { justify-content: flex-start; gap: 4px; font-weight: 600; border-bottom: 1px solid rgba(255, 255, 255, 0.12); border-radius: 10px 10px 0 0; margin-bottom: 4px; }
  .item.on { font-weight: 600; }
  .item.on::after { content: '✓'; opacity: 0.9; }
  .src { overflow: hidden; text-overflow: ellipsis; }
  .group { margin: 8px 6px 6px; font-size: 12px; }
  .small { margin: 10px 6px 4px; font-size: 11px; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; padding: 0 6px; }
  .chips button { width: auto; background: rgba(255, 255, 255, 0.08); border-radius: 999px; padding: 7px 13px; }
  .chips button.on { background: rgba(255, 255, 255, 0.28); color: #fff; opacity: 1; font-weight: 600; box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.35); }
  .dim { opacity: 0.6; }

  .spinner {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 42px;
    height: 42px;
    margin: -21px;
    border-radius: 50%;
    border: 3px solid rgba(255, 255, 255, 0.2);
    border-top-color: var(--p-accent);
    animation: spin 0.8s linear infinite;
    pointer-events: none;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  .flash {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    padding: 10px 18px;
    border-radius: 999px;
    font-size: 17px;
    pointer-events: none;
  }
  .error {
    position: absolute;
    left: 50%;
    top: 45%;
    transform: translate(-50%, -50%);
    max-width: 70%;
    text-align: center;
    padding: 16px 22px;
    border-radius: 12px;
    background: var(--p-bg);
  }
  .error p { margin: 4px 0; }
</style>
