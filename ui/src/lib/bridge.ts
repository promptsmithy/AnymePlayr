// Typed wrappers around the Rust commands and events (src-tauri/src/commands.rs).
import type { Watched } from './browse/history.svelte'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export type SiteEvent =
  | { kind: 'navigating'; url: string }
  | { kind: 'loaded'; url: string }
  | { kind: 'title'; title: string; url: string }
  | { kind: 'popupBlocked'; url: string }

import type { StreamKind, StreamSource } from './player/backend'
import type { NetworkConfig } from './player/config.svelte'

export type StreamInfo = {
  id: number
  url: string
  kind: StreamKind
  frameUrl: string
  pageUrl: string
  pageTitle: string
}

/** A subtitle file found on the page; `src` serves it as WebVTT. */
/** `offered`: the site lists it but doesn't use it itself (yet). */
export type SubtitleInfo = { id: number; label: string; src: string; offered?: boolean }

export const subtitles = {
  list: () => invoke<SubtitleInfo[]>('list_subtitles'),
  onChange: (cb: (list: SubtitleInfo[]) => void): Promise<UnlistenFn> =>
    listen<SubtitleInfo[]>('subtitles', (e) => cb(e.payload)),
}

/** Where an episode's intro or outro is, in seconds, as the site says. */
export type Skip = { kind: 'intro' | 'outro'; start: number; end: number }

export const skips = {
  list: (id: number) => invoke<Skip[]>('list_skips', { id }),
  onChange: (cb: () => void): Promise<UnlistenFn> => listen('skips', cb),
}

export const streams = {
  list: () => invoke<StreamInfo[]>('list_streams'),
  play: (id: number) => invoke<StreamSource>('play_stream', { id }),
  onChange: (cb: (list: StreamInfo[]) => void): Promise<UnlistenFn> =>
    listen<StreamInfo[]>('streams', (e) => cb(e.payload)),
  /** The user clicked a "▶ AnymePlayr" icon on a video in the page. */
  onPlayRequest: (cb: (id: number) => void): Promise<UnlistenFn> =>
    listen<{ id: number }>('play-request', (e) => cb(e.payload.id)),
}

/**
 * The stream the user most likely wants: the NEWEST video found, preferring
 * HLS over single files (often ads) over anything else. Newest wins so that
 * opening another episode on the same page plays that episode.
 */
export function bestStream(list: StreamInfo[]): StreamInfo | undefined {
  const rank = (s: StreamInfo) => (s.kind === 'hls' ? 2 : s.kind === 'progressive' ? 1 : 0)
  return [...list].sort((a, b) => rank(b) - rank(a) || b.id - a.id)[0]
}

/** A short human label for a stream: its page title, else its file name. */
export function streamLabel(s: StreamInfo): string {
  if (s.pageTitle.trim()) return s.pageTitle.trim()
  try {
    return new URL(s.url).pathname.split('/').pop() || s.url
  } catch {
    return s.url
  }
}

/** An episode or song being downloaded or already on this device. */
export type DownloadItem = {
  id: number
  /** The same for the same episode from any site. */
  key: string
  /** The same for all episodes of a show. */
  folder: string
  show: string
  number: number | null
  name: string | null
  pageUrl: string
  nextUrl: string | null
  height: number | null
  status: 'queued' | 'downloading' | 'paused' | 'failed' | 'done'
  error: string | null
  /** 0–1. */
  progress: number
  bytes: number
  added: number
  /** Finished, but its file was moved or deleted. */
  missing: boolean
  /** Set for songs, null for episodes. `cover` is the saved picture. */
  song: { title: string; artist: string; album: string; cover: string | null } | null
}

/** An audio file found on the page; `key` is its download's. */
export type SongInfo = { id: number; key: string; title: string; artist: string; album: string }

export const songs = {
  list: () => invoke<SongInfo[]>('song_list'),
  download: (id: number) => invoke<{ kind: 'started' | 'exists'; item: DownloadItem }>('song_download', { id }),
  onChange: (cb: (list: SongInfo[]) => void): Promise<UnlistenFn> => listen<SongInfo[]>('songs', (e) => cb(e.payload)),
}

export type DownloadRequest = {
  /** Id of the stream to save. */
  stream: number
  show: string
  number: number | null
  name: string | null
  pageUrl: string
  nextUrl: string | null
  /** Quality; the best one if null. */
  height: number | null
  /** Download again even if it's already there. */
  replace: boolean
}

export type DownloadFolder = { path: string; changeable: boolean }

export const downloads = {
  start: (request: DownloadRequest) =>
    invoke<{ kind: 'started' | 'exists'; item: DownloadItem }>('download_start', { request }),
  list: () => invoke<DownloadItem[]>('download_list'),
  /** The `key` this episode has, or would have, in the list. */
  key: (show: string, number: number | null, name: string | null) =>
    invoke<string>('download_key', { show, number, name }),
  pause: (id: number) => invoke<void>('download_pause', { id }),
  resume: (id: number) => invoke<void>('download_resume', { id }),
  /** Delete it and its files. */
  remove: (id: number) => invoke<void>('download_remove', { id }),
  play: (id: number) => invoke<{ source: StreamSource; subtitles: SubtitleInfo[]; skips: Skip[] }>('download_play', { id }),
  /** Where new downloads go; null is the standard folder. */
  setFolder: (path: string | null) => invoke<DownloadFolder>('download_set_folder', { path }),
  chooseFolder: () => invoke<string | null>('download_choose_folder'),
  onChange: (cb: (list: DownloadItem[]) => void): Promise<UnlistenFn> =>
    listen<DownloadItem[]>('downloads', (e) => cb(e.payload)),
}

export const site = {
  /** Load an address; `show: false` keeps the site hidden behind the player. */
  navigate: (input: string, show = true) => invoke<string>('navigate', { input, show }),
  back: () => invoke<void>('go_back'),
  forward: () => invoke<void>('go_forward'),
  reload: () => invoke<void>('reload'),
  /** The top page's address (also follows single-page sites), or null. */
  url: () => invoke<string | null>('site_url'),
  /** `playsOn`: only covered for a moment, so its media isn't paused. */
  show: (visible: boolean, playsOn = false) => invoke<void>('show_site', { visible, playsOn }),
  holdMedia: (hold: boolean) => invoke<void>('hold_site_media', { hold }),
  onEvent: (cb: (e: SiteEvent) => void): Promise<UnlistenFn> =>
    listen<SiteEvent>('site', (e) => cb(e.payload)),
}

/** How to reach another episode: open an address, or click a page item. */
export type Target = { kind: 'url'; url: string; guessed: boolean } | { kind: 'click'; index: number }

export type EpisodeInfo = {
  /** Short title, e.g. "One Piece · Episode 1000". */
  title: string
  /** The show ("One Piece"), from the page title. */
  show: string
  number: number | null
  /** The episode's own name, when the page shows one. */
  name: string | null
  prev: Target | null
  next: Target | null
}

/** Options on the page such as servers or Sub/Dub; one is selected. */
export type OptionGroup = {
  label: string
  items: { index: number; label: string; current: boolean }[]
}

export type PageInfo = { episode: EpisodeInfo; options: OptionGroup[] }

/** Episodes and options found on the page in the site view. */
export const page = {
  info: () => invoke<PageInfo>('page_info'),
  /** Click an item page.info() found. */
  click: (index: number, newEpisode: boolean) => invoke<void>('page_click', { index, newEpisode }),
}

export interface AdblockStatus {
  /** This system has an ad blocker. */
  supported: boolean
  /** Rules in use now. */
  rules: number
  /** Last download of the lists, Unix seconds. */
  updated: number | null
  /** Downloading lists or preparing rules. */
  working: boolean
  lists: { id: string; name: string; url: string; custom: boolean; on: boolean; error: string | null }[]
  /** Lines of the user's own filters that can't be used. */
  ignored: string[]
}

export type AdblockSettings = { enabled: boolean; allowed: string[]; off: string[]; lists: string[]; rules: string }

export const settings = {
  setAdblock: (s: AdblockSettings) => invoke<void>('set_adblock', { settings: s }),
  adblockStatus: () => invoke<AdblockStatus>('adblock_status'),
  setNetwork: (s: NetworkConfig) => invoke<NetworkConfig>('set_network_settings', { settings: s }),
  /** AnymePlayr's player closed: frees its video a little later. */
  playerClosed: () => invoke<void>('player_closed'),
}

export type Update = { version: string; notes: string }

/** The newer version of AnymePlayr, if there is one. */
export const updates = {
  check: () => invoke<Update | null>('update_check'),
  /** Windows: the page of that version, in the person's browser. */
  open: (version: string) => invoke<void>('update_open', { version }),
}

export type Lists = {
  watching: Watched[]
  favourites: { key: string; title: string; url: string; added: number }[]
  removed: Record<string, number>
}

export const sync = {
  /** The repo, or null if sync is off. */
  repo: () => invoke<string | null>('sync_repo'),
  start: (address: string, token: string, password: string, lists: Lists) =>
    invoke<Lists>('sync_start', { address, token, password, lists }),
  now: (lists: Lists) => invoke<Lists | null>('sync_now', { lists }),
  stop: () => invoke<void>('sync_stop'),
}

/** Where the shell's top bar ends, so the site view starts below it. */
export const layoutBridge = {
  setSiteTop: (top: number) => invoke<void>('set_site_top', { top }),
}

/** iOS: lock the screen to landscape (does nothing on other systems). */
export const screen = {
  landscape: (lock: boolean) => invoke<void>('set_landscape', { lock }),
  /** iOS: hide the status bar (time, Focus, battery) while a video plays. */
  immersive: (on: boolean) => invoke<void>('set_immersive', { on }),
  /** Light, dark or the system's look, for the whole app. */
  theme: (theme: 'system' | 'light' | 'dark') => invoke<void>('set_theme', { theme }),
  /** iOS: the system volume 0–1 (null elsewhere). */
  volume: () => invoke<number | null>('system_volume'),
  /** iOS: set the system volume 0–1. */
  setVolume: (volume: number) => invoke<void>('set_system_volume', { volume }),
}

export const background = {
  /** Pause everything after this many seconds; null: no timer. */
  sleep: (seconds: number | null) => invoke<void>('set_sleep_timer', { seconds }),
  onSleep: (cb: () => void): Promise<UnlistenFn> => listen('sleep', () => cb()),
  /** iOS: let websites play on when the app isn't on screen. */
  sites: (on: boolean) => invoke<void>('set_site_background', { on }),
  /** iOS: some seconds more in the background, to load the next episode. */
  stayAwake: () => invoke<void>('stay_awake'),
}

/** Dev builds only: log to the app's terminal output. */
export function devLog(msg: string) {
  if (import.meta.env.DEV) invoke('dev_log', { msg }).catch(() => {})
}

export const devStartUrl = () => invoke<{ url: string; autoplay: boolean } | null>('dev_start_url')
