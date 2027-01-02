// PlayerConfig: everything about the player a user can change.
// Stored in localStorage for now; moves to a TOML file with anymeplayr-store
// (planned). Components read from here, never hard-code.

import type { Upscale, UpscaleColours } from './backend'

export const UPSCALERS: { id: Upscale; name: string; hint?: string }[] = [
  { id: 'off', name: 'Off' },
  { id: 'artcnn', name: 'ArtCNN', hint: 'closest to the original' },
  { id: 'ultra', name: 'Anime4K-Ultra', hint: 'thin lines' },
  { id: 'anime4k', name: 'Anime4K', hint: 'strong lines, fastest' },
]

export type Action =
  | 'playPause'
  | 'seekBack'
  | 'seekForward'
  | 'seekBackLarge'
  | 'seekForwardLarge'
  | 'skip'
  | 'volumeUp'
  | 'volumeDown'
  | 'mute'
  | 'fullscreen'
  | 'speedDown'
  | 'speedUp'
  | 'close'
  | 'nextEpisode'
  | 'prevEpisode'
  | 'subtitles'
  | 'subtitlesEarlier'
  | 'subtitlesLater'

export type AniSkip = 'on' | 'missing' | 'off'

export type PlayerConfig = {
  /** Seconds for each seek action. `skip` is one anime opening. */
  seek: { small: number; large: number; skip: number }
  /** Small pictures of the video while pointing at the seek bar. */
  thumbnails: boolean
  /** Windows: the website sleeps while AnymePlayr's player plays. */
  siteSleep: boolean
  /** Computers: a phone in the same network can be the remote. */
  remote: boolean
  speeds: number[]
  volumeStep: number
  autoHideMs: number
  /** Open the player by itself when the page loads a stream. Off by
   *  default: the top bar offers a "Watch in AnymePlayr" button instead. */
  autoOpen: 'off' | 'hls' | 'any'
  /** Keys per action, as `KeyboardEvent.key` values. */
  keys: Record<Action, string[]>
  episodes: {
    /** When a video ends, open the next episode after a short countdown. */
    autoNext: boolean
    autoNextSeconds: number
    /** Seconds before the end when the Skip button turns into Next episode. */
    nextButtonAt: number
    /** Skip the intro without asking, where the site says when it is. */
    skipIntro: boolean
    /** Intro and outro times from AniSkip: instead of the site's, only where
     *  the site has none, or never. */
    aniSkip: AniSkip
    /** Say when an episode is filler. */
    fillerLabels: boolean
    /** Next goes past filler, where the way to a later episode is known. */
    skipFiller: boolean
  }
  subtitles: {
    /** Turn subtitles on by themselves when a video has some. */
    auto: boolean
    /** Picked first, matched against the track's label. No setting for it: always the default. */
    language: string
    /** Text size, percent of normal. */
    size: number
    /** Opacity of the box behind the text, 0–1. */
    background: number
    /** A box behind the text, or an outline around the letters. */
    style: 'box' | 'outline'
    color: 'white' | 'yellow'
    /** Percent of the video's height to lift the text from the bottom. */
    raise: number
    /** Draw every subtitle the same way, ignoring a file's own placement and size. */
    override: boolean
    /** Draw styled (ASS) subtitles with their own look, whatever is set above. */
    keepAss: boolean
    /** Seconds the subtitles move with each press of earlier or later. */
    delayStep: number
  }
  /** Download settings, applied by the Rust proxy (fetcher::NetSettings). */
  network: NetworkConfig
  /** The liquid-glass look of AnymePlayr's controls, menus and cards. The four
   *  values are the user's own, used when `look` is custom. */
  glass: { on: boolean; look: GlassLook } & GlassConfig
  /** iPhone / iPad: keep playing when the phone is locked or another app is
   *  in front, in AnymePlayr's player and on websites. */
  background: { player: boolean; sites: boolean }
  /** Choices for the sleep timer. */
  sleepMinutes: number[]
  /** The last custom time for the sleep timer, in minutes. */
  sleepCustom: number
  /** iPhone / iPad: turn the screen to landscape while the player is open. */
  landscape: boolean
  /** Light or dark look, or follow the system. */
  theme: 'system' | 'light' | 'dark'
  /** Remember the sites the user opens, to suggest them in the address bar. */
  siteHistory: boolean
  /** On a computer: the update check also finds test versions. */
  testVersions: boolean
  /** Ad blocker for the websites (AnymePlayr's own screens have no ads). */
  adblock: {
    enabled: boolean
    /** Sites (host names) where nothing is blocked. */
    allowed: string[]
    /** Built-in filter lists that are turned off (ids). */
    off: string[]
    /** Addresses of filter lists the user added. */
    lists: string[]
    /** The user's own filters, one per line. */
    rules: string
  }
  /** Folder for downloads; null is the standard one. Not used on iOS. */
  downloadFolder: string | null
  /** Windows: make the picture sharper where the window is larger than the video. */
  upscale: Upscale
  upscaleColours: UpscaleColours
  /** Touch / drag gestures on the video. */
  gestures: {
    /** Drag up/down on the left half for volume, on the right half for brightness. */
    enabled: boolean
    /** Percent: 100 = dragging across 60% of the video's height goes 0 → full. */
    sensitivity: number
    /** Hold the video to play faster until it's let go. */
    hold: boolean
    /** The speed while holding. */
    holdSpeed: number
  }
}

/** All values are percents (blur is in pixels). */
export type GlassConfig = {
  /** How white/frosted the glass is. 0 = clear. */
  fill: number
  /** Dark tint behind the glass over video, for readability. */
  tint: number
  /** Blur of what is behind the glass, px. */
  blur: number
  /** Strength of the light edge. */
  border: number
}

export type GlassLook = 'clear' | 'regular' | 'frosted' | 'custom'

export const glassPresets: Record<Exclude<GlassLook, 'custom'>, GlassConfig> = {
  clear: { fill: 4, tint: 6, blur: 10, border: 12 },
  regular: { fill: 10, tint: 14, blur: 16, border: 16 },
  frosted: { fill: 18, tint: 34, blur: 28, border: 22 },
}

export type NetworkConfig = {
  /** Parallel background downloads. */
  connections: number
  /** HLS segments downloaded ahead. */
  segmentsAhead: number
  /** MB of single files (MP4…) downloaded ahead. */
  mp4AheadMb: number
  /** Memory for downloaded video, in MB. */
  cacheMb: number
  /** Windows: temporary files for watched video. */
  diskMb: number
}

/** WebView2 needs a lot of memory of its own there. */
export const isWindows = /Windows/.test(navigator.userAgent)

export const defaultConfig: PlayerConfig = {
  seek: { small: 5, large: 10, skip: 85 },
  thumbnails: true,
  siteSleep: true,
  remote: false,
  speeds: [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 3, 4],
  volumeStep: 0.05,
  autoHideMs: 2500,
  autoOpen: 'off',
  keys: {
    playPause: [' ', 'k'],
    seekBack: ['ArrowLeft'],
    seekForward: ['ArrowRight'],
    seekBackLarge: ['j'],
    seekForwardLarge: ['l'],
    skip: ['s'],
    volumeUp: ['ArrowUp'],
    volumeDown: ['ArrowDown'],
    mute: ['m'],
    fullscreen: ['f'],
    speedDown: ['<', ','],
    speedUp: ['>', '.'],
    close: ['Escape'],
    nextEpisode: ['N'],
    prevEpisode: ['P'],
    subtitles: ['c'],
    subtitlesEarlier: ['z'],
    subtitlesLater: ['x'],
  },
  subtitles: {
    auto: true,
    language: 'English',
    size: 100,
    background: 0.5,
    style: 'box',
    color: 'white',
    raise: 3,
    override: true,
    keepAss: true,
    delayStep: 0.1,
  },
  episodes: { autoNext: true, autoNextSeconds: 8, nextButtonAt: 120, skipIntro: false, aniSkip: 'off', fillerLabels: true, skipFiller: false },
  // Measured with anymeplayr-bench: more connections didn't help on test CDNs.
  network: { connections: 4, segmentsAhead: 6, mp4AheadMb: 4, cacheMb: isWindows ? 64 : 256, diskMb: 1024 },
  glass: { on: true, look: 'regular', ...glassPresets.regular },
  gestures: { enabled: true, sensitivity: 100, hold: true, holdSpeed: 2 },
  upscale: 'off',
  upscaleColours: 'vivid',
  background: { player: true, sites: false },
  sleepMinutes: [15, 30, 45, 60],
  sleepCustom: 20,
  landscape: true,
  theme: 'system',
  siteHistory: true,
  testVersions: false,
  adblock: { enabled: true, allowed: [], off: [], lists: [], rules: '' },
  downloadFolder: null,
}

/** Running on iPhone or iPad (iPadOS reports itself as a Mac with touch). */
export const isIOS =
  /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1)

/** CSS for subtitle text, shared by the player (`video::cue`) and the preview in Settings. */
export function subtitleCss(sub: PlayerConfig['subtitles']): string {
  const color = sub.color === 'yellow' ? '#ffe14d' : '#fff'
  const look =
    sub.style === 'outline'
      ? 'background:transparent;text-shadow:0 0 2px #000,0 0 2px #000,0 0 3px #000,1px 1px 2px #000;'
      : `background:rgba(0,0,0,${sub.background});text-shadow:none;`
  return `color:${color};font-size:${(sub.size / 100) * 1.1}em;${look}`
}

/** CSS variables for the glass, set on the document root (see app.css). */
export function glassVars(glass: PlayerConfig['glass']): Record<string, string> {
  const g = glass.look === 'custom' ? glass : glassPresets[glass.look]
  return {
    '--glass-alpha': String(g.fill / 100),
    '--glass-tint-alpha': String(g.tint / 100),
    '--glass-blur-px': `${g.blur}px`,
    '--glass-border-alpha': String(g.border / 100),
  }
}

const KEY = 'anymeplayr.playerConfig'
const MOVED = 'anymeplayr.windowsCache'

/** Older versions saved only the four values. */
function loadGlass(saved: Partial<PlayerConfig['glass']> | undefined): PlayerConfig['glass'] {
  const glass = { ...defaultConfig.glass, ...saved }
  if (typeof glass.on !== 'boolean') glass.on = true
  const presets = Object.entries(glassPresets) as [GlassLook, GlassConfig][]
  if (!saved?.look || !(saved.look === 'custom' || saved.look in glassPresets)) {
    const same = presets.find(([, p]) => (Object.keys(p) as (keyof GlassConfig)[]).every((k) => p[k] === glass[k]))
    glass.look = same?.[0] ?? 'custom'
  }
  return glass
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((s) => typeof s === 'string') : [])

function load(): PlayerConfig {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? '{}')
    // The first Windows test version saved its default of 256 for everyone.
    // Once, so that choosing 256 later stays.
    if (isWindows && !localStorage.getItem(MOVED)) {
      if (saved.network?.cacheMb === 256) saved.network.cacheMb = defaultConfig.network.cacheMb
      localStorage.setItem(MOVED, '1')
    }
    return {
      ...defaultConfig,
      ...saved,
      seek: { ...defaultConfig.seek, ...saved.seek },
      keys: { ...defaultConfig.keys, ...saved.keys },
      episodes: { ...defaultConfig.episodes, ...saved.episodes },
      subtitles: { ...defaultConfig.subtitles, ...saved.subtitles, language: defaultConfig.subtitles.language },
      network: { ...defaultConfig.network, ...saved.network },
      glass: loadGlass(saved.glass),
      background: { ...defaultConfig.background, ...saved.background },
      gestures: { ...defaultConfig.gestures, ...saved.gestures },
      adblock: {
        enabled: saved.adblock?.enabled ?? defaultConfig.adblock.enabled,
        allowed: strings(saved.adblock?.allowed),
        off: strings(saved.adblock?.off),
        lists: strings(saved.adblock?.lists),
        rules: typeof saved.adblock?.rules === 'string' ? saved.adblock.rules : '',
      },
      downloadFolder: typeof saved.downloadFolder === 'string' ? saved.downloadFolder : null,
      upscale: UPSCALERS.some((u) => u.id === saved.upscale) ? saved.upscale : defaultConfig.upscale,
      upscaleColours: saved.upscaleColours === 'accurate' ? 'accurate' : 'vivid',
      thumbnails: saved.thumbnails !== false,
      siteSleep: saved.siteSleep !== false,
      remote: saved.remote === true,
      landscape: saved.landscape ?? defaultConfig.landscape,
      testVersions: saved.testVersions === true,
      siteHistory: typeof saved.siteHistory === 'boolean' ? saved.siteHistory : defaultConfig.siteHistory,
      theme: ['system', 'light', 'dark'].includes(saved.theme) ? saved.theme : defaultConfig.theme,
    }
  } catch {
    return structuredClone(defaultConfig)
  }
}

export function saveConfig() {
  localStorage.setItem(KEY, JSON.stringify(config))
}

export const config: PlayerConfig = $state(load())

export function actionFor(key: string): Action | null {
  for (const [action, keys] of Object.entries(config.keys) as [Action, string[]][]) {
    if (keys.includes(key)) return action
  }
  return null
}
