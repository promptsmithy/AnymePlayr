// The interface every player backend implements (ARCHITECTURE.md → Player design).
// Controls talk only to this, never to hls.js or <video> directly.

export type StreamKind = 'hls' | 'dash' | 'progressive' | 'subtitle'

export type StreamSource = { src: string; kind: StreamKind }

/** A subtitle track: a file found on the page, or one inside the stream. */
export type SubtitleTrack = { id: string; label: string }

/** A subtitle file to offer; `src` must return WebVTT, and `src?styled` the
 *  original if it's an ASS file with a look of its own. */
export type ExternalSubtitle = SubtitleTrack & { src: string }

export type Level = { index: number; height: number; bitrate: number; label: string }

/** The filters that make the picture sharper. */
export type Upscale = 'off' | 'anime4k' | 'ultra' | 'artcnn'

/** On wide-colour screens: as strong as without upscaling, or as the video means them. */
export type UpscaleColours = 'vivid' | 'accurate'

/** `idle`: on, but the window isn't larger than the video. `slow`: this device
 *  can't keep up. `failed`: not possible here or with this video. */
export type Upscaling = 'off' | 'idle' | 'on' | 'slow' | 'failed'

export type PlayerState = {
  upscaling: Upscaling
  playing: boolean
  waiting: boolean
  time: number
  duration: number
  bufferedEnd: number
  volume: number
  muted: boolean
  rate: number
  levels: Level[]
  /** Index of the chosen level, or -1 for automatic. */
  level: number
  /** Level actually playing (useful when automatic). */
  activeLevel: number
  /** Reached the end of the video. */
  ended: boolean
  subtitles: SubtitleTrack[]
  /** Id of the subtitle shown, or null for none. */
  subtitle: string | null
  /** Id of the last subtitle that couldn't be loaded. It leaves the list. */
  subtitleFailed: string | null
  error: string | null
}

export const initialState: PlayerState = {
  playing: false,
  waiting: true,
  time: 0,
  duration: 0,
  bufferedEnd: 0,
  volume: 1,
  muted: false,
  rate: 1,
  levels: [],
  level: -1,
  activeLevel: -1,
  ended: false,
  subtitles: [],
  subtitle: null,
  subtitleFailed: null,
  error: null,
  upscaling: 'off',
}

export interface PlayerBackend {
  load(source: StreamSource, startAt?: number): Promise<void>
  play(): void
  pause(): void
  seek(time: number): void
  setRate(rate: number): void
  setVolume(volume: number): void
  setMuted(muted: boolean): void
  setLevel(index: number): void
  /** Offer a subtitle file (loaded only when chosen). */
  addSubtitle(track: ExternalSubtitle): void
  /** Draw ASS subtitles with their own fonts, colours and places, or as plain text. */
  setStyledSubtitles(on: boolean): void
  /** Show this subtitle track, or none. */
  setSubtitle(id: string | null): void
  /** Show subtitles this many seconds later (below 0: earlier). Stays for the next loads. */
  setSubtitleDelay(seconds: number): void
  /** Centre every cue at the bottom with its normal size, whatever the file asks for. */
  setCueOverride(on: boolean): void
  /** Keep playing when the app isn't on screen (iOS pauses it otherwise). */
  setBackground(on: boolean): void
  /** Make the picture sharper while it's shown larger than it is. */
  setUpscaling(how: Upscale): void
  setUpscaleColours(colours: UpscaleColours): void
  /** A small picture of the video near this time, or null: none, or another was asked for since. */
  thumbnail(time: number): Promise<HTMLCanvasElement | null>
  /** Picture in picture: the video keeps playing in a small window. */
  canPictureInPicture(): boolean
  togglePictureInPicture(): void
  /** Called with a fresh state snapshot whenever something changes. */
  subscribe(cb: (state: PlayerState) => void): () => void
  destroy(): void
}
