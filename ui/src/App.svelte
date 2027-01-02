<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { watchSleep } from './lib/sleep.svelte'
  import { syncSoon, watchSync } from './lib/sync.svelte'
  import {
    background,
    bestStream,
    devLog,
    devStartUrl,
    downloads as downloadsApi,
    page,
    remote,
    remoteHost,
    screen,
    settings,
    site,
    streamLabel,
    streams as streamsApi,
    joinSkips,
    skips as skipsApi,
    songs as songsApi,
    subtitles as subtitlesApi,
    type SongInfo,
    type Filler,
    type Skip,
    type DownloadItem,
    type SubtitleInfo,
    type EpisodeInfo,
    type FoundComputer,
    type Place,
    type OptionGroup,
    type Target,
    type StreamInfo,
  } from './lib/bridge'
  import TopBar from './lib/browse/TopBar.svelte'
  import Home from './lib/browse/Home.svelte'
  import Downloads from './lib/browse/Downloads.svelte'
  import Found from './lib/browse/Found.svelte'
  import SongBar from './lib/browse/SongBar.svelte'
  import Songs from './lib/browse/Songs.svelte'
  import { music, pauseSong } from './lib/browse/music.svelte'
  import { downloads, episodeName, findByPage, findDownload, isReady, neighbour, watchDownloads } from './lib/browse/downloaded.svelte'
  import Player from './lib/player/Player.svelte'
  import { fullscreen, setFullscreen } from './lib/player/fullscreen.svelte'
  import Settings from './lib/Settings.svelte'
  import Remote from './lib/remote/Remote.svelte'
  import { pairing, setRemote, watchPairing } from './lib/remote/host.svelte'
  import { isFinished, keyFor, record, savedPosition, type Watched } from './lib/browse/history.svelte'
  import { actionFor, config, glassVars, isIOS, saveConfig, isWindows } from './lib/player/config.svelte'
  import { recordTitle, recordVisit } from './lib/browse/sites.svelte'
  import type { StreamSource } from './lib/player/backend'

  type View = 'home' | 'site' | 'player' | 'settings' | 'downloads' | 'songs' | 'found' | 'remote'

  let view = $state<View>('home')
  /** Where to return when Settings closes. */
  let beforeSettings: View = 'home'
  /** Dev runs (ANYMEPLAYR_DEV_AUTOPLAY) open the player by themselves, without
   *  changing the saved setting. */
  let devAutoplay = false
  let url = $state('')
  let title = $state('')
  let loading = $state(false)
  let error = $state('')
  let popup = $state('')
  /** Last page the user was on, kept across restarts. */
  const LAST_PAGE = 'anymeplayr.lastPage'
  let lastPage = $state<{ url: string; title: string } | null>(
    (() => {
      try {
        return JSON.parse(localStorage.getItem(LAST_PAGE) ?? 'null')
      } catch {
        return null
      }
    })(),
  )
  /** Whether the site view has a page loaded in this run. */
  let siteLoaded = $state(false)

  function setUrl(u: string | null | undefined) {
    if (!u || !/^https?:/.test(u) || u === url) return
    url = u
    siteLoaded = true
    lastPage = { url: u, title: lastPage?.url === u ? lastPage.title : title }
    localStorage.setItem(LAST_PAGE, JSON.stringify(lastPage))
  }
  let topbar = $state<TopBar>()

  let streams = $state<StreamInfo[]>([])
  /** Audio files on the page. */
  let pageSongs = $state<SongInfo[]>([])
  let subtitleFiles = $state<SubtitleInfo[]>([])
  /** Intro and outro of the video that's playing. */
  let skips = $state<Skip[]>([])
  let playing = $state<{ id: number; source: StreamSource; startAt: number } | null>(null)
  /** Where the user stopped each stream (by URL), to resume from there. */
  let positions = $state<Record<string, number>>({})
  /** Auto-open only once per page, and not again after the user closes it. */
  let autoOpened = false

  /** Previous / next episode and title of the page being watched. */
  let episode = $state<EpisodeInfo | null>(null)
  /** Servers, Sub/Dub and similar choices found on the page. */
  let options = $state<OptionGroup[]>([])
  /** Waiting for the video of the episode the user switched to. Streams with
   *  an id up to `afterId` belong to the page before. `from`: the address, when
   *  the new episode was clicked on it and may stay on it. */
  let switching = $state<{ label: string; afterId: number; slow: boolean; from?: string } | null>(null)
  let switchTimer: ReturnType<typeof setTimeout> | undefined
  /** Where to start the next video (switching server mid-episode). */
  let carryOver = 0
  /** Latest playback position, reported by the player. */
  let currentTime = 0
  let currentDuration = 0
  let lastSaved = 0
  /** Continue watching: play the page's video as soon as it's found. Streams
   *  with an id up to `afterId` belong to the page before. */
  let resuming = $state<{ afterId: number; until: number } | null>(null)

  /** The downloaded episode being played, instead of one from the site. */
  let local = $state<{ item: DownloadItem; subtitles: SubtitleInfo[]; skips: Skip[]; from: View } | null>(null)
  /** "Already downloaded" question. */
  let duplicate = $state<{ item: DownloadItem; again: () => void } | null>(null)
  let notice = $state('')
  let noticeTimer: ReturnType<typeof setTimeout> | undefined
  function tell(text: string) {
    notice = text
    clearTimeout(noticeTimer)
    noticeTimer = setTimeout(() => (notice = ''), 5000)
  }

  /** What to call the video being played, for its download. */
  const showName = $derived(episode?.show || episode?.title || title)
  let currentKey = $state('')
  $effect(() => {
    const show = showName
    const { number, name } = episode ?? { number: null, name: null }
    currentKey = ''
    if (!playing || local || !episode) return
    let stale = false
    downloadsApi.key(show, number, name).then((k) => {
      if (!stale) currentKey = k
    })
    return () => (stale = true)
  })
  const currentDownload = $derived(currentKey ? (findDownload(currentKey) ?? null) : null)

  /** Save the video being played. Asks first if that episode is there. */
  async function startDownload(height: number | null, replace = false) {
    if (!playing || local) return
    const stream = playing.id
    try {
      const pageUrl = url
      const info = episode ?? (await page.info()).episode
      const next = info.next
      const { kind, item } = await downloadsApi.start({
        stream,
        show: info.show || info.title || title,
        number: info.number,
        name: info.name,
        pageUrl,
        nextUrl: next?.kind === 'url' ? next.url : null,
        height,
        replace,
      })
      if (kind === 'exists') duplicate = { item, again: () => startDownload(height, true) }
      else tell(`Downloading ${item.number != null ? `Episode ${item.number}` : episodeName(item)}`)
    } catch (e) {
      tell(String(e))
    }
  }

  /** Play a downloaded episode from this device. */
  async function playLocal(item: DownloadItem) {
    duplicate = null
    try {
      const { source, subtitles, skips } = await downloadsApi.play(item.id)
      pauseSong()
      if (playing) saveProgress()
      const from = local?.from ?? (view === 'player' ? 'downloads' : view)
      currentTime = 0
      currentDuration = 0
      lastSaved = Date.now()
      local = { item, subtitles, skips, from }
      playing = { id: -item.id, source, startAt: savedPosition(item.pageUrl) }
      devLog(`play download ${item.id} ${source.kind} ${source.src}`)
      endSwitch()
      resuming = null
      view = 'player'
      await site.show(false)
      if (siteLoaded) await site.holdMedia(true)
    } catch (e) {
      tell(String(e))
    }
  }

  async function downloadSong(s: SongInfo) {
    try {
      const { kind } = await songsApi.download(s.id)
      tell(kind === 'exists' ? 'Already downloaded' : `Downloading ${s.title}`)
    } catch (e) {
      tell(String(e))
    }
  }

  /** The audio files of the page. The site may play on behind the list. */
  async function openFound() {
    view = 'found'
    await site.show(false, true)
  }

  async function openDownloads() {
    downloads.open = null
    view = 'downloads'
    if (siteLoaded) await site.holdMedia(true)
    await site.show(false)
  }

  /** Save where the user is in this episode, for Continue watching. */
  function saveProgress() {
    if (!playing) return
    lastSaved = Date.now()
    if (place) record({ ...place, position: currentTime, duration: currentDuration })
  }
  /** The episode that's playing, as Continue watching keeps it. */
  const place = $derived.by(() => {
    if (!playing) return null
    if (local) {
      const { show, number, name, pageUrl, nextUrl } = local.item
      return { show, number, name, pageUrl, nextUrl }
    }
    if (!url) return null
    const next = episode?.next
    return {
      show: episode?.show || episode?.title || title,
      number: episode?.number ?? null,
      name: episode?.name ?? null,
      pageUrl: url,
      nextUrl: next?.kind === 'url' ? next.url : null,
    }
  })

  // iPhone: what plays here goes on there, and the other way round.
  let computers = $state<FoundComputer[]>([])
  $effect(() => {
    void view // one may have been paired since
    if (isIOS) remote.paired().then((l) => (computers = l)).catch(() => {})
  })
  let sending = $state<Place | null>(null)
  function sendToComputer() {
    if (!place) return
    sending = { ...place, position: currentTime, duration: currentDuration }
    saveProgress()
    syncSoon()
    playing = null
    local = null
    view = 'remote'
  }
  async function continueHere(p: Place) {
    record(p)
    await resume({ ...p, key: keyFor(p.pageUrl, p.show), updated: Date.now() })
  }
  async function closeRemote() {
    sending = null
    view = 'home'
  }

  function onTime(t: number, duration: number) {
    currentTime = t
    currentDuration = duration
    // HLS corrects the length by a little while it loads.
    if (Number.isFinite(duration) && Math.abs(duration - videoLength) > 1) videoLength = duration
    // Often enough that a closed or killed app loses little.
    if (Date.now() - lastSaved > 5000) saveProgress()
  }

  /** Open a show from Continue watching and carry on where it stopped. */
  async function resume(w: Watched) {
    const done = isFinished(w)
    const target = done && w.nextUrl ? w.nextUrl : w.pageUrl
    // On this device already? Then no need for the site.
    const saved = findByPage(target)
    if (saved) return playLocal(saved)
    resuming = { afterId: Math.max(0, ...streams.map((s) => s.id)), until: Date.now() + 60_000 }
    await open(target)
    if (done && !w.nextUrl) resuming = null
  }

  async function open(input: string) {
    error = ''
    try {
      if (view === 'player') await closePlayer()
      setUrl(await site.navigate(input))
      loading = true
      view = 'site'
    } catch (e) {
      error = String(e)
    }
  }

  async function goHome() {
    playing = null
    view = 'home'
    if (siteLoaded) await site.holdMedia(true)
    await site.show(false)
  }

  function readSkips() {
    const id = playing?.id
    if (id === undefined || id < 0) return
    skipsApi.list(id).then((l) => playing?.id === id && (skips = l)).catch(() => {})
  }
  $effect(() => {
    void playing?.id
    skips = []
    videoLength = 0
    readSkips()
  })

  // AniSkip's times, if the user wants them.
  let videoLength = $state(0)
  let outsideSkips = $state<Skip[]>([])
  const siteSkips = $derived(local ? local.skips : skips)
  const allSkips = $derived(
    config.episodes.aniSkip === 'on'
      ? joinSkips(outsideSkips, siteSkips)
      : config.episodes.aniSkip === 'missing'
        ? joinSkips(siteSkips, outsideSkips)
        : siteSkips,
  )
  const askShow = $derived(local ? local.item.show : (episode?.show ?? ''))
  const askNumber = $derived(local ? local.item.number : (episode?.number ?? null))
  const askOutside = $derived(
    !!playing &&
      videoLength > 0 &&
      (config.episodes.aniSkip === 'on' || (config.episodes.aniSkip === 'missing' && siteSkips.length < 2)),
  )
  $effect(() => {
    const [show, number, length] = [askShow, askNumber, videoLength]
    outsideSkips = []
    if (!askOutside || !show || number == null) return
    let current = true
    // The site's own times and the page's title often come a little later.
    const timer = setTimeout(() => {
      skipsApi
        .outside(show, number, length)
        .then((l) => current && (outsideSkips = l))
        .catch((e) => devLog(`AniSkip: ${e}`))
    }, config.episodes.aniSkip === 'on' ? 500 : 4000)
    return () => {
      current = false
      clearTimeout(timer)
    }
  })

  // Downloaded episodes have no page that says whether they're filler.
  let localFiller = $state<Filler | null>(null)
  $effect(() => {
    const item = local?.item
    localFiller = null
    if (!item || item.number == null) return
    let current = true
    page.filler(item.show, item.number).then((f) => current && (localFiller = f)).catch(() => {})
    return () => (current = false)
  })

  async function showSite() {
    view = 'site'
    await site.show(true)
  }

  async function play(id: number) {
    try {
      const siteUrl = url
      const source = await streamsApi.play(id)
      pauseSong()
      local = null
      const streamUrl = streams.find((s) => s.id === id)?.url ?? ''
      // The address is still the last episode's: so is its saved position.
      const saved = switching?.from === siteUrl ? 0 : savedPosition(siteUrl)
      playing = { id, source, startAt: carryOver || positions[streamUrl] || saved }
      carryOver = 0
      devLog(`play ${id} -> ${source.kind} ${source.src.slice(0, 60)}…`)
      endSwitch()
      await site.holdMedia(true)
      if (view !== 'player') {
        view = 'player'
        await site.show(false)
      }
      loadEpisodeInfo()
    } catch (e) {
      error = String(e)
    }
  }

  /** Where to carry on later: a finished video starts over. */
  function leftAt(time: number): number {
    return isFinished({ position: time, duration: currentDuration }) ? 0 : time
  }

  // The site's own media stays paused (held) until the page changes, so it
  // doesn't start playing when the user goes back to the site to look around.
  async function closePlayer(time = 0) {
    if (local) {
      if (time > 0) currentTime = time
      saveProgress()
      syncSoon()
      const from = local.from
      playing = null
      local = null
      if (from === 'site') await showSite()
      else view = from
      return
    }
    if (playing) {
      if (time > 0) currentTime = time
      saveProgress()
      syncSoon()
      const url = streams.find((s) => s.id === playing!.id)?.url
      if (url && time > 0) positions[url] = leftAt(time)
    }
    playing = null
    await showSite()
  }

  /** Read the page's episode links now, and again once late links render. */
  function loadEpisodeInfo() {
    const get = () =>
      page
        .info()
        .then((i) => {
          episode = i.episode
          options = i.options
          devLog(`page "${i.episode.title}" prev=${JSON.stringify(i.episode.prev)} next=${JSON.stringify(i.episode.next)} options=${i.options.length}`)
        })
        .catch((e) => devLog(`page info failed: ${e}`))
    get()
    setTimeout(() => playing && get(), 3000)
  }

  /** Open the previous / next episode and play its video when it's found. */
  async function goEpisode(to: 'prev' | 'next' | 'story') {
    const dir = to === 'prev' ? 'prev' : 'next'
    // Nothing plays until it's there: ask iOS for the time to load it.
    if (document.hidden) background.stayAwake().catch(() => {})
    if (local) {
      const step = localStep(local.item, dir)
      if (step === 'online') await episodeOnline(local.item, dir)
      else if (step) await playLocal(step)
      return
    }
    const past = to === 'story' ? episode?.story : null
    const target = past?.target ?? episode?.[dir]
    if (!target) return
    const n = episode?.number
    const number = past?.number ?? (n != null ? n + (dir === 'next' ? 1 : -1) : null)
    // Already on this device? Play that: it starts at once and uses no data.
    if (number != null) {
      const key = await downloadsApi.key(showName, number, null).catch(() => '')
      const saved = key ? findDownload(key) : undefined
      if (saved && isReady(saved)) return playLocal(saved)
    }
    const label = number != null ? `Episode ${number}` : dir === 'next' ? 'the next episode' : 'the previous episode'
    await switchTo(label, target, true)
  }

  /** Online, so a downloaded episode can lead on to the site's next one. */
  let online = $state(navigator.onLine)
  onMount(() => {
    const update = () => (online = navigator.onLine)
    window.addEventListener('online', update)
    window.addEventListener('offline', update)
    return () => {
      window.removeEventListener('online', update)
      window.removeEventListener('offline', update)
    }
  })

  /** Where Previous / Next lead from a downloaded episode: the episode right
   *  before or after it if that's downloaded too, else the site (online), else
   *  the closest downloaded one. */
  function localStep(item: DownloadItem, dir: 'prev' | 'next'): DownloadItem | 'online' | undefined {
    const d = neighbour(item, dir)
    const n = item.number
    if (d && n != null && d.number === n + (dir === 'next' ? 1 : -1)) return d
    const exists = dir === 'next' || n == null || n > 1
    if (online && item.pageUrl && exists) return 'online'
    return d
  }

  /** Open a downloaded episode's page on the site (hidden) and follow the
   *  site's own previous / next link from there. */
  async function episodeOnline(item: DownloadItem, dir: 'prev' | 'next') {
    const n = item.number
    const label = n != null ? `Episode ${dir === 'next' ? n + 1 : n - 1}` : dir === 'next' ? 'the next episode' : 'the previous episode'
    if (playing) saveProgress()
    local = null
    playing = null
    view = 'player'
    if (dir === 'next' && item.nextUrl) return switchTo(label, { kind: 'url', url: item.nextUrl, guessed: false }, true)
    episode = null
    options = []
    // No id is above Infinity: the downloaded episode's own video, which this
    // page loads first, must not start playing.
    switching = { label, afterId: Number.POSITIVE_INFINITY, slow: false }
    try {
      setUrl(await site.navigate(item.pageUrl, false))
      // Wait for the page's next-episode link (sites often render it late).
      for (let i = 0; i < 15 && switching; i++) {
        await new Promise((done) => setTimeout(done, 1000))
        const info = await page.info().catch(() => null)
        const target = info?.episode[dir]
        if (target && switching) return switchTo(label, target, true)
      }
      if (switching) {
        endSwitch()
        tell(`AnymePlayr found no ${dir === 'next' ? 'next' : 'previous'} episode on the site`)
        await showSite()
      }
    } catch (e) {
      tell(String(e))
      await cancelSwitch()
    }
  }

  /** Pick another server / Sub or Dub: click it on the page, play what loads. */
  async function pickOption(index: number, label: string) {
    await switchTo(label, { kind: 'click', index }, false)
  }

  /** Leave the current video and play the one `target` leads to. */
  async function switchTo(label: string, target: Target, newEpisode: boolean) {
    const cur = playing && streams.find((s) => s.id === playing!.id)
    saveProgress()
    if (cur && currentTime > 0) {
      // Remember where this video was left; on another server of the same
      // episode, carry on from the same moment.
      positions[cur.url] = leftAt(currentTime)
      if (!newEpisode) carryOver = currentTime
    }
    const afterId = Math.max(0, ...streams.map((s) => s.id))
    playing = null
    if (newEpisode) {
      episode = null
      options = []
      carryOver = 0
    }
    switching = { label, afterId, slow: false, from: newEpisode && target.kind === 'click' ? url : undefined }
    clearTimeout(switchTimer)
    // Many sites only load the video after a click on their player: after a
    // while, offer to show the site so the user can press play there.
    switchTimer = setTimeout(() => switching && (switching.slow = true), 8000)
    try {
      // Load it behind the player: the site stays hidden (and muted).
      if (target.kind === 'url') setUrl(await site.navigate(target.url, false))
      else await page.click(target.index, newEpisode)
    } catch (e) {
      error = String(e)
      await cancelSwitch()
    }
  }

  function endSwitch() {
    switching = null
    clearTimeout(switchTimer)
  }

  async function cancelSwitch() {
    endSwitch()
    await showSite()
  }

  async function openSettings() {
    beforeSettings = view === 'settings' ? beforeSettings : view
    view = 'settings'
    await site.show(false, true)
  }

  async function closeSettings() {
    if (beforeSettings === 'site') await showSite()
    else if (beforeSettings === 'found') await openFound()
    else view = beforeSettings === 'player' ? 'home' : beforeSettings
  }

  // Save settings whenever they change; send download settings to Rust.
  $effect(() => {
    JSON.stringify(config)
    saveConfig()
  })
  // Glass look: CSS variables on the root, read by app.css.
  $effect(() => {
    document.documentElement.classList.toggle('no-glass', !config.glass.on)
    for (const [k, v] of Object.entries(glassVars(config.glass))) document.documentElement.style.setProperty(k, v)
  })
  // Room for the bar of the song that's playing.
  $effect(() => {
    document.documentElement.classList.toggle('song-bar', music.at >= 0)
  })
  // Status bar: hidden while an iPhone is held sideways, as iOS does by itself
  // (it has no good place there). An iPad keeps it, except in the player.
  const landscapeQuery = matchMedia('(orientation: landscape)')
  let landscape = $state(landscapeQuery.matches)
  $effect(() => {
    const on = () => (landscape = landscapeQuery.matches)
    landscapeQuery.addEventListener('change', on)
    return () => landscapeQuery.removeEventListener('change', on)
  })
  // The screen belongs to the player view, not to one video: from one episode to
  // the next it neither turns nor leaves fullscreen.
  const inPlayer = $derived(view === 'player')
  $effect(() => {
    if (!inPlayer) return
    const turn = isIOS && untrack(() => config.landscape)
    if (turn) screen.landscape(true).catch((e) => devLog(`landscape: ${e}`))
    return () => {
      setFullscreen(false).catch((e) => devLog(`fullscreen: ${e}`))
      if (turn) screen.landscape(false).catch(() => {})
    }
  })
  const isPhone = isIOS && Math.min(window.screen.width, window.screen.height) < 600
  document.documentElement.classList.toggle('phone', isPhone)
  const immersive = $derived(landscape && (isPhone || view === 'player'))
  // The upright player is black behind the status bar, so its text must be light.
  const theme = $derived(isIOS && view === 'player' && !landscape ? 'dark' : config.theme)
  $effect(() => {
    screen.immersive(immersive).catch((e) => devLog(`status bar: ${e}`))
  })
  $effect(() => {
    screen.theme(theme).catch((e) => devLog(`theme: ${e}`))
  })
  $effect(() => {
    settings.setNetwork({ ...config.network }).catch((e) => devLog(`network settings: ${e}`))
  })

  $effect(() => {
    downloadsApi.setFolder(config.downloadFolder).catch((e) => devLog(`download folder: ${e}`))
  })
  $effect(() => {
    settings.setAdblock($state.snapshot(config.adblock)).catch((e) => devLog(`ad blocker: ${e}`))
  })

  // Computers: a phone as the remote. The player itself says what it plays.
  $effect(() => {
    if (!isIOS) setRemote(config.remote)
  })
  $effect(() => {
    if (isIOS || !config.remote || (view === 'player' && playing)) return
    const opening = view === 'player' && switching ? switching : watchingFor
    remoteHost.state(opening ? { loading: true, title: opening.label } : null)
  })
  // The website's own view would cover the code.
  onMount(() => {
    if (isIOS) return
    const unlisten = remoteHost.onCommand((c) => {
      // Rust let through only normal website addresses.
      if (c.do === 'watch') watchFromPhone({ ...c, key: keyFor(c.pageUrl, c.show), updated: Date.now() })
    })
    return () => void unlisten.then((f) => f())
  })
  async function watchFromPhone(w: Watched) {
    const before = watchingFor
    watchingFor = { label: w.show, until: Date.now() + 60_000 }
    clearTimeout(watchingTimer)
    watchingTimer = setTimeout(() => (watchingFor = null), 60_000)
    if (before?.label === w.show) return // tapped twice
    if (switching) endSwitch()
    if (view === 'player') await closePlayer() // saves its own place first
    record(w) // it starts at the phone's place
    await resume(w)
  }
  /** What a phone started, until it plays. */
  let watchingFor = $state<{ label: string; until: number } | null>(null)
  let watchingTimer: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    if (view === 'player' && playing) watchingFor = null
  })
  const pairingNow = $derived(!!pairing.now)
  $effect(() => {
    if (!pairingNow || untrack(() => view) !== 'site') return
    site.show(false, true)
    return () => view === 'site' && site.show(true, true)
  })

  // Windows: nobody needs the website while a video plays.
  const siteMaySleep = $derived(isWindows && config.siteSleep && view === 'player' && !switching && !!(playing || local))
  $effect(() => {
    if (isWindows) page.sleep(siteMaySleep).catch((e) => devLog(`site sleep: ${e}`))
  })
  $effect(() => {
    if (isIOS) background.sites(config.background.sites).catch((e) => devLog(`background play: ${e}`))
  })

  function onStreams(list: StreamInfo[]) {
    streams = list
    if (switching) {
      const fresh = bestStream(list.filter((s) => s.id > switching!.afterId))
      if (fresh) play(fresh.id)
      return
    }
    if (resuming && view === 'site') {
      const fresh = bestStream(list.filter((s) => s.id > resuming!.afterId))
      if (fresh && Date.now() < resuming.until) {
        resuming = null
        autoOpened = true
        play(fresh.id)
        return
      }
      if (Date.now() >= resuming.until) resuming = null
    }
    devLog(`streams: ${list.map((s) => `#${s.id} ${s.kind} "${s.pageTitle}" ${s.url}`).join(' | ')}`)
    if (!list.length) {
      autoOpened = false
      return
    }
    // Off by default: the top bar shows "Watch in AnymePlayr" and the user decides.
    const autoOpen = devAutoplay ? 'any' : config.autoOpen
    if (view !== 'site' || autoOpened || autoOpen === 'off') return
    const best = bestStream(list)
    if (best && (autoOpen === 'any' || best.kind === 'hls')) {
      autoOpened = true
      play(best.id)
    }
  }


  onMount(() => {
    const unlistenSite = site.onEvent((e) => {
      switch (e.kind) {
        case 'navigating':
          setUrl(e.url)
          loading = true
          break
        case 'loaded':
          setUrl(e.url)
          loading = false
          if (config.siteHistory) recordVisit(e.url)
          // A new page during an episode switch: keep its player paused.
          if (switching) site.holdMedia(true)
          break
        case 'title':
          title = e.title
          setUrl(e.url)
          if (config.siteHistory) {
            recordVisit(e.url) // the title can come before 'loaded'
            recordTitle(e.url, e.title)
          }
          if (lastPage && lastPage.url === url) {
            lastPage.title = e.title
            localStorage.setItem(LAST_PAGE, JSON.stringify(lastPage))
          }
          break
        case 'popupBlocked':
          popup = e.url
          setTimeout(() => popup === e.url && (popup = ''), 6000)
          break
      }
    })
    const stopDownloads = watchDownloads()
    const stopSync = watchSync()
    const stopPairing = isIOS ? () => {} : watchPairing()
    const unlistenSleep = watchSleep(() => {
      pauseSong()
      if (playing) saveProgress()
      else if (switching) cancelSwitch()
    })
    const unlistenStreams = streamsApi.onChange(onStreams)
    const unlistenSubs = subtitlesApi.onChange((l) => (subtitleFiles = l))
    subtitlesApi.list().then((l) => (subtitleFiles = l))
    const unlistenSongs = songsApi.onChange((l) => (pageSongs = l))
    songsApi.list().then((l) => (pageSongs = l))
    const unlistenSkips = skipsApi.onChange(readSkips)
    // Single-page sites change the address without telling anyone.
    const poll = setInterval(() => {
      if (view !== 'home' && siteLoaded) site.url().then(setUrl).catch(() => {})
    }, 1500)
    // Icons in the page can only open the player while the site is on screen.
    const unlistenPlay = streamsApi.onPlayRequest((id) => {
      if (view === 'site') play(id)
    })
    streamsApi.list().then(onStreams)
    devStartUrl().then((dev) => {
      if (!dev) return
      devAutoplay = dev.autoplay
      open(dev.url)
    })

    const keys = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey
      if (mod && e.key === 'l') {
        e.preventDefault()
        topbar?.focusAddress()
      }
      // While the next episode loads there's no player to listen to these.
      if (mod || e.altKey || view !== 'player' || playing || !switching) return
      const action = actionFor(e.key)
      if (action === 'fullscreen') setFullscreen(!fullscreen.on)
      else if (action === 'close' && fullscreen.on) setFullscreen(false)
      else if (action === 'close') cancelSwitch()
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', keys)

    return () => {
      stopDownloads()
      stopSync()
      stopPairing()
      unlistenSleep.then((f) => f())
      unlistenSite.then((f) => f())
      unlistenStreams.then((f) => f())
      unlistenSubs.then((f) => f())
      unlistenSongs.then((f) => f())
      unlistenSkips.then((f) => f())
      clearInterval(poll)
      unlistenPlay.then((f) => f())
      window.removeEventListener('keydown', keys)
    }
  })

  const best = $derived(bestStream(streams))
  const playerTitle = $derived.by(() => {
    if (local) return episodeName(local.item)
    if (episode?.number != null) return `Episode ${episode.number}${episode.name ? ` · ${episode.name}` : ''}`
    if (episode?.title) return episode.title
    const cur = playing && streams.find((s) => s.id === playing!.id)
    return cur ? streamLabel(cur) : title
  })
</script>

{#if view !== 'player' && view !== 'settings'}
  <TopBar
    onSettings={openSettings}
    bind:this={topbar}
    url={view === 'site' ? url : ''}
    {title}
    {loading}
    streamCount={view === 'site' ? streams.length : 0}
    songCount={view === 'site' ? pageSongs.length : 0}
    onSongs={openFound}
    canResume={!!best && (positions[best.url] ?? 0) > 0}
    newestId={best?.id ?? 0}
    onPlay={() => best && play(best.id)}
    onSubmit={open}
    onBack={() => site.back()}
    onForward={() => site.forward()}
    onReload={() => site.reload()}
    onHome={goHome}
    onSuggesting={(open) => view === 'site' && site.show(!open, true)}
  />
{/if}

{#if view === 'home'}
  <Home onOpen={open} onResume={resume} onDownloads={openDownloads} onRemote={() => ((sending = null), (view = 'remote'))} last={siteLoaded ? null : lastPage} />
  {#if siteLoaded && url}
    <button class={['resume', { raised: music.at >= 0 }]} onclick={showSite}>Back to {new URL(url).hostname} →</button>
  {/if}
{/if}

{#if view === 'settings'}
  <Settings onClose={closeSettings} page={url} />
{/if}

{#if view === 'downloads'}
  <Downloads onPlay={playLocal} onOpenPage={open} onSongs={() => (view = 'songs')} onClose={() => (view = 'home')} />
{/if}

{#if view === 'songs'}
  <Songs onOpenPage={open} onClose={openDownloads} />
{/if}

{#if view === 'remote'}
  <Remote {sending} {computers} onContinue={continueHere} onClose={closeRemote} />
{/if}

{#if view === 'found'}
  <Found songs={pageSongs} onDownload={downloadSong} onClose={showSite} />
{/if}

{#if view !== 'player' && view !== 'site'}<SongBar />{/if}

{#if view === 'player' && playing}
  <Player
    title={playerTitle}
    subtitle={local ? (local.item.number != null ? local.item.show : '') : episode?.number != null ? episode.show : ''}
    hasPrev={local ? !!localStep(local.item, 'prev') : !!episode?.prev}
    hasNext={local ? !!localStep(local.item, 'next') : !!episode?.next}
    backLabel={local ? 'Back' : 'Back to site'}
    download={currentDownload}
    onDownload={local ? undefined : startDownload}
    nextGuessed={!local && episode?.next?.kind === 'url' && episode.next.guessed}
    onEpisode={goEpisode}
    filler={local ? localFiller : episode?.filler}
    story={local ? null : episode?.story?.number}
    options={local ? [] : options}
    onOption={pickOption}
    subtitleFiles={local ? local.subtitles : subtitleFiles}
    skips={allSkips}
    {onTime}
    source={playing.source}
    startAt={playing.startAt}
    streams={local ? [] : streams}
    currentId={playing.id}
    onPickStream={play}
    onClose={closePlayer}
    {place}
    onSend={isIOS && place && computers.length ? sendToComputer : undefined}
  />
{/if}

{#if view === 'player' && !playing && switching}
  <div class="switching">
    <div class="spinner"></div>
    <p>Opening {switching.label}…</p>
    {#if switching.slow}
      <p class="dim">The site may be waiting for a click on its player.</p>
      <div class="actions">
        <button class="primary glass" onclick={showSite}>Show the site</button>
        <button class="glass dark" onclick={cancelSwitch}>Cancel</button>
      </div>
    {:else}
      <div class="actions"><button class="glass dark" onclick={cancelSwitch}>Cancel</button></div>
    {/if}
  </div>
{/if}
{#if view === 'site' && resuming && !switching}
  <div class="toast glass">
    Continuing where you left off… If the video doesn't open, press play on the site.
    <button onclick={() => (resuming = null)}>✕</button>
  </div>
{/if}
{#if view === 'site' && switching}
  <div class="toast glass">Press play on the site's player. AnymePlayr takes over when the video starts. <button onclick={endSwitch}>✕</button></div>
{/if}

{#if pairing.now}
  <div class="ask" role="alertdialog" aria-label="Code for the remote">
    <div class="box glass dark">
      <b>{pairing.now.name || 'A phone'} wants to be the remote</b>
      <p>Type this code on it. If that isn't you, do nothing.</p>
      <span class="code">{pairing.now.code}</span>
    </div>
  </div>
{/if}
{#if duplicate}
  {const d = $derived(duplicate.item)}
  <div class="ask" role="dialog" aria-label="Already downloaded">
    <div class="box glass dark">
      {#if d.status === 'done'}
        <b>{d.number != null ? `Episode ${d.number}` : episodeName(d)} is already downloaded</b>
        <p>{d.show}{d.height ? ` · ${d.height}p` : ''} · {new Date(d.added * 1000).toLocaleDateString([], { dateStyle: 'medium' })}</p>
        <button class="primary" onclick={() => playLocal(d)}>Play the download</button>
        <button onclick={() => { const again = duplicate?.again; duplicate = null; again?.() }}>Download again</button>
      {:else}
        <b>{d.number != null ? `Episode ${d.number}` : episodeName(d)} is already on its way</b>
        <p>{d.show} · {Math.floor(d.progress * 100)}%</p>
      {/if}
      <button onclick={() => (duplicate = null)}>{d.status === 'done' ? 'Cancel' : 'OK'}</button>
    </div>
  </div>
{/if}
{#if notice}<div class={['toast', 'glass', { over: view === 'player' }]}>{notice}</div>{/if}
{#if error}<div class="toast glass">{error}</div>{/if}
{#if popup}<div class="toast glass">Blocked a pop-up to {new URL(popup).hostname}</div>{/if}

<style>
  .resume {
    position: fixed;
    bottom: 20px;
    right: 20px;
    padding: 10px 16px;
    border-radius: 20px;
    background: var(--surface-2);
  }
  .resume.raised { bottom: calc(82px + var(--safe-bottom)); }
  .switching {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    background: #000;
    color: #fff;
  }
  .switching p { margin: 4px; }
  .switching .dim { opacity: 0.6; font-size: 13px; }
  .switching .actions { display: flex; gap: 8px; margin-top: 10px; }
  .switching button { padding: 8px 16px; border-radius: 999px; color: #fff; }
  .switching .primary { background: rgba(255, 255, 255, 0.28); font-weight: 600; }
  .spinner {
    width: 42px;
    height: 42px;
    margin-bottom: 8px;
    border-radius: 50%;
    border: 3px solid rgba(255, 255, 255, 0.2);
    border-top-color: #fff;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  /* Over a video: always dark, whatever the picture. */
  .toast.over { top: calc(var(--safe-top) + 16px); background: rgba(28, 28, 32, 0.88); color: #fff; }
  .ask {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.45);
  }
  .box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: min(320px, calc(100vw - 48px));
    padding: 20px;
    border-radius: 24px;
    /* Readable over any video. */
    background: rgba(28, 28, 32, 0.92);
    color: #fff;
    text-align: center;
  }
  .box .code { padding-left: 14px; font-size: 44px; font-weight: 600; letter-spacing: 14px; font-variant-numeric: tabular-nums; }
  .box p { margin: 0 0 8px; font-size: 13px; opacity: 0.7; }
  .box button { padding: 10px; border-radius: 999px; background: rgba(255, 255, 255, 0.12); color: #fff; }
  .box .primary { background: rgba(255, 255, 255, 0.9); color: #111; font-weight: 600; }
  .toast button { margin-left: 6px; color: inherit; }
  .toast {
    position: fixed;
    top: calc(var(--topbar-total) + 8px);
    left: 50%;
    transform: translateX(-50%);
    z-index: 20;
    padding: 9px 16px;
    border-radius: 999px;
    color: var(--text);
    font-size: 13px;
  }
</style>
