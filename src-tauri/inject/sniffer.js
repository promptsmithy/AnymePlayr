// AnymePlayr stream sniffer. Injected into EVERY frame of the site webview.
//
// Finds video streams the page loads and reports them to AnymePlayr. Sub-frames
// (embedded players are usually cross-origin iframes) send what they find to
// the top frame with postMessage; only the top frame talks to AnymePlayr.
// Everything sent from here is treated as hostile input by the Rust side.
;(() => {
  if (window.__anymeplayrSniffer) return
  window.__anymeplayrSniffer = true

  const isTop = window === window.top
  const EXT = /\.(m3u8|mpd|mp4|m4v|webm|mkv|mov|vtt|srt|ass|ssa)(?:$|[?#])/i
  const CT = /mpegurl|dash\+xml|^video\/|^text\/vtt/i
  /** <video>, <source> or <track> → the address it was last reported with. */
  const read = new WeakMap()
  /** Streams this frame loaded, in order: { url, manifest, t }. */
  const found = []

  /** Send one of the two messages AnymePlayr accepts. Desktop: Tauri's invoke.
   *  iOS: the site view is a plain WKWebView with wry's message channel. */
  function send(cmd, args) {
    const invoke = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke
    if (invoke) return void invoke(cmd, args).catch(() => {})
    if (window.__ANYMEPLAYR_IPC__ === 'wry' && window.ipc && window.ipc.postMessage) {
      try {
        window.ipc.postMessage(JSON.stringify({ cmd, args }))
      } catch {}
    }
  }

  function deliver(r) {
    send('report_stream', {
      report: { url: r.url, frameUrl: r.frameUrl, contentType: r.contentType || null, offered: r.offered ?? null, skips: r.skips ?? null, song: r.song ?? null },
    })
  }

  function report(raw, contentType) {
    let url
    try {
      url = new URL(raw, location.href).href
    } catch {
      return
    }
    // The same one again is fine: AnymePlayr knows whether it's new to it (going
    // back to an episode loads its video a second time).
    if (!/^https?:/.test(url)) return
    // A page's own address can look like a file (a wiki page "Film.webm"), and
    // an empty `src` reads back as it. Only a video opened by itself counts.
    if (url.split('#')[0] === location.href.split('#')[0] && !/^video\//.test(document.contentType)) return
    if (AUDIO.test(url)) return reportSong(url)
    if (!EXT.test(url) && !(contentType && CT.test(contentType))) return
    const known = found.find((f) => f.url === url)
    if (known) known.t = performance.now()
    else if (/\.(m3u8|mpd)(?:$|[?#])/i.test(url) || (contentType && /mpegurl|dash\+xml/i.test(contentType))) {
      found.push({ url, manifest: true, t: performance.now() })
    } else if (!/\.(vtt|srt|ass|ssa)(?:$|[?#])/i.test(url) && !/^text\//i.test(contentType || '')) {
      found.push({ url, manifest: false, t: performance.now() })
    }
    const r = { url, frameUrl: location.href, contentType }
    if (isTop) deliver(r)
    else window.top.postMessage({ __anymeplayr: 'stream', ...r }, '*')
  }

  // ── Audio files ───────────────────────────────────────────────────────
  // Plain files the page plays or links to, offered for download. What the
  // page tells the lock screen about them gives the title, artist and cover.
  const AUDIO = /^[^?#]+\.(?:mp3|m4a|ogg|opus|wav|flac)(?:$|[?#])/i
  const text = (s) => String(s || '').replace(/\s+/g, ' ').trim().slice(0, 200)

  function reportSong(url, song = {}) {
    const r = { url, frameUrl: location.href, song: { title: text(song.title), artist: text(song.artist), album: text(song.album), cover: song.cover || null } }
    if (isTop) deliver(r)
    else window.top.postMessage({ __anymeplayr: 'stream', ...r }, '*')
  }

  /** Details of the audio file `m` is playing, if the page gives any. */
  function describe(m) {
    const url = m.currentSrc || m.src
    const d = navigator.mediaSession && navigator.mediaSession.metadata
    if (m.paused || !d || !d.title || !/^https?:/.test(url) || !AUDIO.test(url)) return
    let cover = null
    const width = (a) => parseInt(a.sizes, 10) || 0
    for (const a of [...(d.artwork || [])].sort((a, b) => width(b) - width(a))) {
      if (!/^https?:/.test(a.src) || a.src.length > 4000) continue
      cover = a.src
      break
    }
    reportSong(url, { title: d.title, artist: d.artist, album: d.album, cover })
  }
  const described = new WeakSet()
  /** Pages often set the details a moment after the sound starts. */
  function watchSong(m) {
    if (described.has(m)) return
    described.add(m)
    m.addEventListener('playing', () => {
      setTimeout(describe, 1000, m)
      setTimeout(describe, 4000, m)
    })
  }

  // "Download", "MP3" and the like name the link, not the song.
  const GENERIC = /\b(?:download|mp3|m4a|ogg|opus|wav|flac|play|listen|audio|here|link|file|[kmg]b)\b|[\d.,]+/gi
  const isName = (s) => /[\p{L}\p{N}]/u.test(s.replace(GENERIC, ''))
  let linksSent = 0
  function scanSongs() {
    for (const a of document.querySelectorAll('a[href]')) {
      if (linksSent >= 100) break
      if (read.get(a) === a.href || !/^https?:/.test(a.href) || !AUDIO.test(a.href)) continue
      read.set(a, a.href)
      linksSent++
      const name = text(a.textContent)
      reportSong(a.href, { title: isName(name) ? name : '' })
    }
  }

  // ── Subtitles the site only lists ─────────────────────────────────────
  // Players get a list of languages (an API's answer, a script in the page,
  // their own address) and load just one. Report the others by name.
  const SUB = /\.(?:vtt|srt|ass|ssa)(?:$|[?#])/i
  const SUB_TEXT = /\.(?:vtt|srt|ass|ssa)\b/i
  const NAME_KEYS = ['label', 'lang', 'language', 'srclang', 'languageName', 'languageCode', 'name', 'title', 'display']
  const NOT_TEXT = /thumb|sprite|storyboard|chapter|metadata/i

  /** `list`: [address, name]. Names that repeat a lot mean a list for many
   *  episodes: nothing tells which is this one's, so leave those out. */
  function offer(list) {
    const times = {}
    for (const [, name] of list) times[name] = (times[name] || 0) + 1
    for (const [raw, name] of list.slice(0, 200)) {
      if (name && times[name] > 2) continue
      let url
      try {
        url = new URL(raw, location.href).href
      } catch {
        continue
      }
      if (!/^https?:/.test(url) || !SUB.test(url)) continue
      const r = { url, frameUrl: location.href, offered: String(name || '').slice(0, 80) }
      if (isTop) deliver(r)
      else window.top.postMessage({ __anymeplayr: 'stream', ...r }, '*')
    }
  }

  /** Subtitle addresses in parsed JSON, with the names beside them. */
  function subtitlesIn(root) {
    const out = []
    const todo = [[root, 0]]
    for (let n = 0; todo.length && n < 20000; n++) {
      const [o, depth] = todo.pop()
      if (!o || typeof o !== 'object') continue
      if (NOT_TEXT.test(o.kind || o.type || '')) continue
      const nameKey = NAME_KEYS.find((k) => typeof o[k] === 'string' && o[k] && !SUB.test(o[k]))
      for (const [k, v] of Object.entries(o)) {
        if (typeof v === 'string') {
          // { "English": "https://….vtt" } has the name as its key.
          const byKey = !nameKey && !/^(\d+|url|uri|src|file|link|path|href|subtitles?|subs?|captions?|track|vtt|srt|ass)$/i.test(k) ? k : ''
          if (v.length < 4000 && SUB.test(v) && /[/.]/.test(v) && !/\s/.test(v)) out.push([v, nameKey ? o[nameKey] : byKey])
        } else if (v && typeof v === 'object' && depth < 10) todo.push([v, depth + 1])
      }
    }
    return out.reverse()
  }

  // ── Intro and outro times ─────────────────────────────────────────────
  // Sites tell their player where these are: { intro: { start: 31, end: 121 } },
  // { skipType: 'op', interval: { startTime, endTime } }, { intro_start: 31, … }.
  const SKIP_TEXT = /intro|outro|opening|ending|credits|skip|\b(?:op|ed)["']?\s*[:=]|["'](?:op|ed)["']/i
  const plain = (k) => String(k).replace(/[^a-z]/gi, '').toLowerCase()
  const START = '(?:starts?|begin|from)(?:time|at|sec|seconds)?'
  const END = '(?:ends?|stop|to|finish)(?:time|at|sec|seconds)?'

  function skipKind(k) {
    const m = /^(?:skip|mixed)?(?:(op|opening|openingtheme|intro)|(ed|ending|endingtheme|endcredits|credits|outro))(?:skip|times?)?$/.exec(plain(k))
    return m && (m[1] ? 'intro' : 'outro')
  }
  /** 31, "31.5" or "1:30" in seconds, else NaN. */
  function seconds(v) {
    if (typeof v === 'number') return v
    if (typeof v !== 'string' || !/^\s*\d+(?::\d{1,2}){0,2}(?:\.\d+)?\s*$/.test(v)) return NaN
    return v.split(':').reduce((t, part) => t * 60 + Number(part), 0)
  }
  /** [start, end] from [31, 121] or { start: 31, end: 121 }, else null. */
  function range(v) {
    if (!v || typeof v !== 'object') return null
    let a = NaN
    let b = NaN
    if (Array.isArray(v)) {
      if (v.length === 1) return range(v[0])
      if (v.length === 2) [a, b] = v.map(seconds)
    } else {
      for (const [k, x] of Object.entries(v).slice(0, 40)) {
        if (new RegExp(`^${START}$`).test(plain(k))) a = seconds(x)
        else if (new RegExp(`^${END}$`).test(plain(k))) b = seconds(x)
      }
    }
    return b > a ? [a, b] : null
  }

  function skipsIn(root) {
    const out = []
    const add = (kind, r) => kind && r && out.push({ kind, start: r[0], end: r[1] })
    const todo = [[root, 0]]
    for (let n = 0; todo.length && n < 20000; n++) {
      const [o, depth] = todo.pop()
      if (!o || typeof o !== 'object') continue
      if (!Array.isArray(o)) {
        const name = ['skipType', 'skip_type', 'type', 'name', 'title', 'label', 'category'].map((k) => typeof o[k] === 'string' && skipKind(o[k])).find(Boolean)
        if (name) add(name, range(o.interval) || range(o.time) || range(o))
        const flat = {}
        for (const [k, v] of Object.entries(o)) {
          add(skipKind(k), range(v))
          const m = new RegExp(`^(intro|opening|op|outro|ending|ed|credits)(?:(${START})|(${END}))$`).exec(plain(k))
          if (m) (flat[skipKind(m[1])] ||= {})[m[2] ? 'start' : 'end'] = v
        }
        for (const kind in flat) add(kind, range(flat[kind]))
      }
      for (const v of Object.values(o)) if (v && typeof v === 'object' && depth < 10) todo.push([v, depth + 1])
    }
    return out
  }

  function reportSkips(list) {
    // Several different intros are a list for many episodes: nothing tells
    // which is this one's. Two can be versions of the same.
    const skips = []
    for (const kind of ['intro', 'outro']) {
      const own = list.filter((s) => s.kind === kind)
      if (new Set(own.map((s) => `${s.start}-${s.end}`)).size <= 2) skips.push(...own.slice(0, 2))
    }
    if (!skips.length) return
    const r = { url: '', frameUrl: location.href, skips }
    if (isTop) deliver(r)
    else window.top.postMessage({ __anymeplayr: 'stream', ...r }, '*')
  }

  /** An answer from the site's API. */
  function readData(data) {
    offer(subtitlesIn(data))
    reportSkips(skipsIn(data))
  }
  function readAnswer(text) {
    if (typeof text !== 'string' || text.length > 2e6 || !/^\s*[[{]/.test(text)) return
    if (!SUB_TEXT.test(text) && !SKIP_TEXT.test(text)) return
    try {
      readData(JSON.parse(text))
    } catch {}
  }

  /** The same, written in a script: intro: { start: 31, end: 121 }, introStart = 31 */
  function readSkips(text) {
    if (text.length > 1e6 || !SKIP_TEXT.test(text)) return
    const list = []
    const found = /["']?\b([a-z_]{2,16})["']?\s*[:=]\s*(?:\{([^{}]{3,200})\}|\[\s*([\d.]+)\s*,\s*([\d.]+)\s*\])/gi
    const values = (s) => Object.fromEntries([...s.matchAll(/["']?\b([a-z_]{2,24})["']?\s*[:=]\s*["']?([\d.:]+)/gi)].map((m) => [m[1], m[2]]))
    for (const [, key, inside, a, b] of text.matchAll(found)) {
      const kind = skipKind(key)
      const r = kind && (inside ? range(values(inside)) : range([a, b]))
      if (r) list.push({ kind, start: r[0], end: r[1] })
    }
    if (!list.length) list.push(...skipsIn(values(text)))
    reportSkips(list)
  }

  /** Player settings written in a script: look between each pair of braces. */
  function readScript(text) {
    if (text.length > 1e6 || !SUB_TEXT.test(text)) return
    const list = []
    for (const part of text.split(/[{}]/)) {
      if (!SUB_TEXT.test(part) || part.length > 20000) continue
      if (/["']?kind["']?\s*:\s*["'](?:thumbnails|chapters|metadata)/i.test(part)) continue
      const name = /["']?\b(?:label|lang|language|srclang|name|title)["']?\s*:\s*["']([^"']{1,80})["']/i.exec(part)
      for (const m of part.matchAll(/["'`]([^"'`\s]{5,3000})["'`]/g)) {
        const url = m[1].replace(/\\u0026/gi, '&').replace(/\\\//g, '/')
        if (SUB.test(url) && /^(https?:)?\/|^\.\.?\//.test(url)) list.push([url, name ? name[1] : ''])
      }
    }
    offer(list)
  }

  /** Embeds often get them in their address: ?c1_file=….vtt&c1_label=English */
  function readAddress() {
    const q = new URLSearchParams(location.search)
    const list = []
    for (const [k, v] of q) {
      if (/^https?:/.test(v) && SUB.test(v) && !NOT_TEXT.test(v)) list.push([v, q.get(k.replace(/file|url|src/i, 'label')) || ''])
    }
    offer(list)
    reportSkips(skipsIn(Object.fromEntries(q)))
  }

  const scriptsRead = new WeakSet()
  function scanSubtitles() {
    for (const t of document.querySelectorAll('track[src]')) {
      if (NOT_TEXT.test(t.kind) || read.get(t) === t.src) continue
      read.set(t, t.src)
      offer([[t.src, t.label || t.srclang]])
    }
    for (const s of document.scripts) {
      if (s.src || scriptsRead.has(s)) continue
      scriptsRead.add(s)
      if (/json/i.test(s.type)) readAnswer(s.textContent)
      else {
        readScript(s.textContent)
        readSkips(s.textContent)
      }
    }
  }
  readAddress()

  function requestPlay(url) {
    send('request_play', { url })
  }

  if (isTop) {
    window.addEventListener('message', (e) => {
      const d = e.data
      if (d && d.__anymeplayr === 'stream' && typeof d.url === 'string' && typeof d.frameUrl === 'string') {
        deliver(d)
      } else if (d && d.__anymeplayr === 'play' && typeof d.url === 'string') {
        requestPlay(d.url)
      }
    })
  }

  // 1. Every resource this frame loads, whoever requested it.
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) report(e.name)
    }).observe({ type: 'resource', buffered: true })
  } catch {}

  // 2. fetch / XHR responses, to catch streams without a file extension.
  const origFetch = window.fetch
  if (origFetch) {
    window.fetch = function (...args) {
      const p = origFetch.apply(this, args)
      p.then((res) => {
        const ct = res.headers.get('content-type')
        if (ct && CT.test(ct)) report(res.url, ct)
        else if (/json|text\/(plain|html)/i.test(ct || '') && !(res.headers.get('content-length') > 2e6)) {
          res.clone().text().then(readAnswer).catch(() => {})
        }
      }).catch(() => {})
      return p
    }
  }
  const origOpen = XMLHttpRequest.prototype.open
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    this.addEventListener('load', () => {
      try {
        const ct = this.getResponseHeader('content-type')
        if (ct && CT.test(ct)) report(this.responseURL || url, ct)
        else if (this.responseType === '' || this.responseType === 'text') readAnswer(this.responseText)
        else if (this.responseType === 'json' && this.response) readData(this.response)
      } catch {}
    })
    return origOpen.call(this, method, url, ...rest)
  }

  // 3. <video> / <source> elements with a direct (non-blob) source.
  function scan() {
    for (const v of document.querySelectorAll('video, video source, audio, audio source')) {
      const src = v.currentSrc || v.src
      if (!src || src.startsWith('blob:') || read.get(v) === src) continue
      read.set(v, src)
      report(src)
    }
    scanSubtitles()
    scanSongs()
  }
  let pending = 0
  new MutationObserver(() => {
    if (!pending) pending = setTimeout(() => ((pending = 0), scan()), 300)
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['src'] })
  document.addEventListener('loadedmetadata', scan, true)

  // Hold: while AnymePlayr's player is open, keep the site's own media paused.
  let hold = false
  function applyHold(on) {
    hold = on
    if (on) {
      setFs(null)
      // Only paused, never muted: the sound would stay off for good.
      for (const m of document.querySelectorAll('video, audio')) m.pause()
    }
    for (const f of document.querySelectorAll('iframe')) {
      try {
        f.contentWindow.postMessage({ __anymeplayr: 'hold', on }, '*')
      } catch {}
    }
  }
  // ── Playing on when the app isn't on screen (a setting, off by default) ──
  // iOS pauses videos when the app leaves the screen, and many pages pause
  // themselves when they become hidden. The same for every site: pages are
  // told they're still visible, and a video that iOS paused goes on.
  let playsOn = false
  // Only covered for a moment (AnymePlayr's settings, address suggestions): the
  // site may play on behind them, whatever the setting says.
  let covered = false
  const realState = Object.getOwnPropertyDescriptor(Document.prototype, 'visibilityState').get
  const isHidden = () => realState.call(document) === 'hidden'
  for (const [name, shown] of [
    ['visibilityState', 'visible'],
    ['hidden', false],
    ['webkitVisibilityState', 'visible'],
    ['webkitHidden', false],
  ]) {
    const d = Object.getOwnPropertyDescriptor(Document.prototype, name)
    if (!d || !d.get) continue
    Object.defineProperty(Document.prototype, name, {
      ...d,
      get() {
        const real = d.get.call(this)
        return playsOn ? shown : real
      },
    })
  }
  /** Media the page itself paused, and when. */
  const askedToPause = new WeakMap()
  const nativePause = HTMLMediaElement.prototype.pause
  HTMLMediaElement.prototype.pause = function () {
    askedToPause.set(this, performance.now())
    return nativePause.apply(this, arguments)
  }
  let stopped = null
  let hiddenAt = -Infinity
  const goOn = () => {
    if (!playsOn || hold || !stopped || !isHidden() || Math.abs(stopped.t - hiddenAt) > 1500) return
    const { m } = stopped
    stopped = null
    if (m.paused && !m.ended) nativePlay.call(m).catch(() => {})
  }
  // Back on screen, iOS restarts what played when the app was left, even if it
  // was paused since (lock screen, sleep timer). Those stay paused.
  const resting = new Set()
  let shownAt = -Infinity
  let restarted = null
  const stayPaused = () => {
    if (!restarted || Math.abs(restarted.t - shownAt) > 1500) return
    const { m } = restarted
    restarted = null
    if (resting.delete(m)) nativePause.call(m)
  }
  document.addEventListener(
    'pause',
    (e) => {
      const t = performance.now()
      const asked = t - (askedToPause.get(e.target) ?? -Infinity) < 1000
      if (playsOn && isHidden() && (asked || t - hiddenAt > 1500)) resting.add(e.target)
      if (asked) return
      stopped = { m: e.target, t }
      goOn()
    },
    true,
  )
  document.addEventListener(
    'play',
    (e) => {
      if (!resting.has(e.target)) return
      restarted = { m: e.target, t: performance.now() }
      stayPaused()
    },
    true,
  )
  for (const ev of ['visibilitychange', 'webkitvisibilitychange']) {
    window.addEventListener(
      ev,
      (e) => {
        if (!playsOn) return
        e.stopImmediatePropagation()
        if (!isHidden()) {
          shownAt = performance.now()
          stayPaused()
          return
        }
        resting.clear()
        hiddenAt = performance.now()
        goOn()
      },
      true,
    )
  }
  function setPlaysOn(on) {
    playsOn = on
    for (const f of document.querySelectorAll('iframe')) {
      try {
        f.contentWindow.postMessage({ __anymeplayr: 'background', on }, '*')
      } catch {}
    }
  }
  window.__anymeplayrBackground = setPlaysOn
  function setCovered(on) {
    covered = on
    for (const f of document.querySelectorAll('iframe')) {
      try {
        f.contentWindow.postMessage({ __anymeplayr: 'covered', on }, '*')
      } catch {}
    }
  }
  if (isTop) window.__anymeplayrCovered = setCovered

  // While the site is hidden (AnymePlayr's player, home or settings is in front),
  // nothing on it may play: a server or episode switch loads a new player
  // that would otherwise start by itself behind AnymePlayr's.
  // No autoplay: until the user taps or presses a key in this frame, its
  // media may not start by itself (a new frame, e.g. a server switch, counts
  // as fresh). Detection still works: players load the stream before playing.
  let acted = false
  const stopIfHeld = (m) => {
    if (!m || !m.pause) return
    if (!acted && !m.paused) {
      m.pause()
      return
    }
    if (hold || (!playsOn && !covered && isHidden())) m.pause()
  }
  // Refuse play() up front, with the error browsers use for blocked autoplay.
  // Pausing afterwards is too late on iOS: only one video with sound may play,
  // so even a brief start here would pause AnymePlayr's own player.
  const nativePlay = HTMLMediaElement.prototype.play
  HTMLMediaElement.prototype.play = function () {
    if (!acted || hold || (!playsOn && !covered && isHidden())) {
      return Promise.reject(new DOMException('Playback needs a user gesture', 'NotAllowedError'))
    }
    resting.delete(this)
    watchSong(this)
    return nativePlay.apply(this, arguments)
  }
  document.addEventListener('play', (e) => (watchSong(e.target), stopIfHeld(e.target)), true)
  document.addEventListener('playing', (e) => stopIfHeld(e.target), true)
  document.addEventListener('visibilitychange', () => {
    if (isHidden()) for (const m of document.querySelectorAll('video, audio')) stopIfHeld(m)
  })
  // The hold only stops the site playing BY ITSELF. Once the user clicks or
  // presses a key in this frame (e.g. the site's own play button), let go.
  for (const ev of ['pointerdown', 'keydown']) {
    document.addEventListener(
      ev,
      (e) => {
        if (!e.isTrusted) return
        acted = true
        hold = false
      },
      true,
    )
  }
  window.addEventListener('message', (e) => {
    const d = e.data
    if (!d) return
    if (d.__anymeplayr === 'hold') applyHold(!!d.on)
    else if (d.__anymeplayr === 'background') setPlaysOn(!!d.on)
    else if (d.__anymeplayr === 'covered') setCovered(!!d.on)
    // A frame that just loaded (new server) asks whether to stay paused.
    else if (d.__anymeplayr === 'hold?' && hold && e.source) {
      try {
        e.source.postMessage({ __anymeplayr: 'hold', on: true }, '*')
      } catch {}
    }
  })
  if (!isTop) window.parent.postMessage({ __anymeplayr: 'hold?' }, '*')
  if (isTop) window.__anymeplayrHold = applyHold

  // ── Full screen inside the page ────────────────────────────────────────
  // Real (native) full screen of a page inside AnymePlayr can get stuck with no way
  // out. Instead, the element fills the site view: AnymePlayr's top bar stays
  // visible and Esc always exits. Embedded players (iframes) ask their parent
  // frame to expand the iframe, up to the top frame.
  const FS_CSS =
    'position:fixed!important;inset:0!important;width:100%!important;height:100%!important;' +
    'max-width:none!important;max-height:none!important;margin:0!important;padding:0!important;' +
    'border:0!important;transform:none!important;z-index:2147483646!important;background:#000!important;'
  // Parents can hold the element in their own layer (z-index, transform…),
  // which would keep the rest of the page on top: lift them too.
  const LIFT_CSS =
    'z-index:2147483646!important;transform:none!important;filter:none!important;' +
    'contain:none!important;will-change:auto!important;overflow:visible!important;'
  let fsEl = null
  /** Elements whose style was changed, with their style before. */
  let fsSaved = []
  function setFs(el) {
    if (fsEl === el) return
    const prev = fsEl
    for (const [node, css] of fsSaved) node.style.cssText = css
    fsSaved = []
    fsEl = el
    if (el) {
      fsSaved.push([el, el.style.cssText])
      el.style.cssText += ';' + FS_CSS
      for (let p = el.parentElement; p && p !== document.documentElement; p = p.parentElement) {
        fsSaved.push([p, p.style.cssText])
        p.style.cssText += ';' + LIFT_CSS
      }
      // Hide everything else, including invisible full-page ad layers that
      // would otherwise sit on top and catch clicks.
      for (let c = el; c && c.parentElement && c !== document.body; c = c.parentElement) {
        for (const sib of c.parentElement.children) {
          if (sib === c || sib.tagName === 'ANYMEPLAYR-OVERLAY' || sib.tagName === 'SCRIPT' || sib.tagName === 'STYLE') continue
          fsSaved.push([sib, sib.style.cssText])
          sib.style.cssText += ';visibility:hidden!important;'
        }
      }
      const root = document.documentElement
      fsSaved.push([root, root.style.cssText])
      root.style.cssText += ';overflow:hidden!important;'
    }
    // A child frame that was expanded leaves full screen too.
    if (prev instanceof HTMLIFrameElement && prev !== el) {
      try {
        prev.contentWindow.postMessage({ __anymeplayr: 'fs-exit' }, '*')
      } catch {}
    }
    const target = el || prev
    for (const type of ['fullscreenchange', 'webkitfullscreenchange']) {
      try {
        ;(target && target.isConnected ? target : document).dispatchEvent(new Event(type, { bubbles: true }))
      } catch {}
    }
    if (!isTop) window.parent.postMessage({ __anymeplayr: 'fs', on: !!el }, '*')
  }
  const enter = function () {
    setFs(this)
    return Promise.resolve()
  }
  const leave = () => {
    setFs(null)
    return Promise.resolve()
  }
  try {
    for (const k of ['requestFullscreen', 'webkitRequestFullscreen', 'webkitRequestFullScreen']) Element.prototype[k] = enter
    for (const k of ['webkitEnterFullscreen', 'webkitEnterFullScreen']) HTMLVideoElement.prototype[k] = enter
    for (const k of ['exitFullscreen', 'webkitExitFullscreen', 'webkitCancelFullScreen']) Document.prototype[k] = leave
    for (const k of ['fullscreenElement', 'webkitFullscreenElement', 'webkitCurrentFullScreenElement']) {
      Object.defineProperty(Document.prototype, k, { get: () => fsEl, configurable: true })
    }
    Object.defineProperty(Document.prototype, 'webkitIsFullScreen', { get: () => !!fsEl, configurable: true })
    for (const k of ['fullscreenEnabled', 'webkitFullscreenEnabled']) {
      Object.defineProperty(Document.prototype, k, { get: () => true, configurable: true })
    }
  } catch {}
  document.addEventListener('keydown', (e) => e.key === 'Escape' && fsEl && setFs(null), true)
  window.addEventListener('message', (e) => {
    const d = e.data
    if (!d) return
    if (d.__anymeplayr === 'fs-exit') setFs(null)
    else if (d.__anymeplayr === 'fs') {
      const frame = Array.from(document.querySelectorAll('iframe')).find((f) => f.contentWindow === e.source)
      if (frame) setFs(d.on ? frame : fsEl === frame ? null : fsEl)
    }
  })

  // ── "▶ AnymePlayr" icon on each video ────────────────────────────────────────
  // Drawn in a closed shadow root over the page so the site's CSS can't
  // touch it. Clicking it asks AnymePlayr to play the stream behind that video.
  const MIN_W = 200
  const MIN_H = 110
  /** video → time of its last 'loadstart', to match it with its manifest. */
  const loadStarts = new WeakMap()
  document.addEventListener('loadstart', (e) => e.target instanceof HTMLVideoElement && loadStarts.set(e.target, performance.now()), true)

  /** The stream URL behind a video element, or null if unknown. */
  function streamFor(video) {
    const src = video.currentSrc || video.src
    if (src && !src.startsWith('blob:') && /^https?:/.test(src)) return src
    const since = loadStarts.get(video)
    if (since !== undefined) {
      const first = found.find((f) => f.manifest && f.t >= since - 50)
      if (first) return first.url
    }
    const manifests = found.filter((f) => f.manifest)
    if (manifests.length) return manifests[manifests.length - 1].url
    return found.length ? found[found.length - 1].url : null
  }

  let host = null
  let root = null
  const buttons = new Map() // video → button

  function ensureHost() {
    if (host && host.isConnected) return true
    if (!document.documentElement) return false
    host = document.createElement('anymeplayr-overlay')
    host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;display:block;'
    root = host.attachShadow({ mode: 'closed' })
    // Liquid glass, like macOS / iOS controls. `all: initial` keeps the
    // page's inherited styles (fonts, line height…) out.
    root.innerHTML = `<style>
      :host{all:initial}
      button{all:unset;box-sizing:border-box;position:fixed;pointer-events:auto;
        display:inline-flex;align-items:center;gap:6px;height:32px;padding:0 14px 0 11px;
        border-radius:999px;cursor:pointer;white-space:nowrap;
        font:600 13px/1 -apple-system,BlinkMacSystemFont,'SF Pro Text','Segoe UI',system-ui,sans-serif;
        letter-spacing:.01em;color:#fff;text-shadow:0 1px 3px rgba(0,0,0,.6);
        background:linear-gradient(180deg,rgba(255,255,255,.16),rgba(255,255,255,.03)),rgba(18,18,22,.16);
        -webkit-backdrop-filter:blur(14px) saturate(170%);backdrop-filter:blur(14px) saturate(170%);
        border:1px solid rgba(255,255,255,.28);
        box-shadow:inset 0 1px 0 rgba(255,255,255,.6),inset 0 -1px 0 rgba(255,255,255,.1),0 6px 20px rgba(0,0,0,.3);
        transition:transform .18s ease,background .18s ease}
      button:hover{background:linear-gradient(180deg,rgba(255,255,255,.26),rgba(255,255,255,.08)),rgba(18,18,22,.2);transform:scale(1.04)}
      button:active{transform:scale(.96)}
      svg{width:11px;height:11px;fill:currentColor;filter:drop-shadow(0 1px 1px rgba(0,0,0,.35))}
    </style>`
    document.documentElement.appendChild(host)
    buttons.clear()
    return true
  }

  function onIconClick(e, video) {
    e.preventDefault()
    e.stopPropagation()
    const url = streamFor(video)
    if (!url) return
    try {
      video.pause()
    } catch {}
    if (isTop) requestPlay(url)
    else window.top.postMessage({ __anymeplayr: 'play', url }, '*')
  }

  function updateIcons() {
    if (!ensureHost()) return
    const visible = new Set()
    if (!document.fullscreenElement && !document.webkitFullscreenElement) {
      for (const video of document.querySelectorAll('video')) {
        const r = video.getBoundingClientRect()
        const onScreen = r.width >= MIN_W && r.height >= MIN_H && r.bottom > 0 && r.right > 0 &&
          r.top < innerHeight && r.left < innerWidth
        if (!onScreen || !streamFor(video)) continue
        let btn = buttons.get(video)
        if (!btn) {
          btn = document.createElement('button')
          btn.innerHTML =
            '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 1.9v8.2c0 .6.6.9 1.1.6l6.4-4.1c.5-.3.5-.9 0-1.2L4.1 1.3C3.6 1 3 1.3 3 1.9z"/></svg><span>AnymePlayr</span>'
          btn.title = "Play this video in AnymePlayr's player"
          btn.addEventListener('click', (e) => onIconClick(e, video), true)
          btn.addEventListener('pointerdown', (e) => e.stopPropagation(), true)
          // Touch: many players cancel touch events, and then iOS sends no
          // 'click' for a tap. The pointer events still arrive.
          btn.addEventListener(
            'pointerup',
            (e) => e.isTrusted && e.pointerType === 'touch' && onIconClick(e, video),
            true,
          )
          root.appendChild(btn)
          buttons.set(video, btn)
        }
        btn.style.top = Math.max(6, r.top + 12) + 'px'
        btn.style.left = Math.max(6, r.left + 12) + 'px'
        visible.add(video)
      }
    }
    for (const [video, btn] of buttons) {
      if (!visible.has(video)) {
        btn.remove()
        buttons.delete(video)
      }
    }
  }

  let queued = false
  function queueUpdate() {
    if (queued) return
    queued = true
    requestAnimationFrame(() => {
      queued = false
      updateIcons()
    })
  }
  addEventListener('scroll', queueUpdate, { capture: true, passive: true })
  addEventListener('resize', queueUpdate, { passive: true })
  document.addEventListener('fullscreenchange', queueUpdate)
  setInterval(updateIcons, 500)
})()
