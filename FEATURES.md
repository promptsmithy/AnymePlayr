# FEATURES — AnymePlayr

Priority key: **MVP** = first usable build · **v1** = first public release · **Later** = nice to have

## 1. Browse view
| Feature | Priority |
|---|---|
| Address bar: type a URL or domain (`example.com` → `https://example.com`) | MVP |
| Back / forward / reload / home | MVP |
| Bookmarks ("My sites") on the home screen as tiles | MVP |
| History (local, easy to clear) | v1 |
| Tabs | Later |
| Block pop-ups and new-window redirects by default | MVP |
| Per-site settings (ad blocker on/off, autoplay capture on/off) | v1 |
| Desktop / mobile user-agent switch | v1 |
| Private mode (nothing saved) | Later |

## 2. Stream detection ("sniffer")
| Feature | Priority |
|---|---|
| Detect HLS (`.m3u8`), MP4, WebM from network requests and `<video>` elements | MVP |
| Detection inside **cross-origin iframes** (most anime sites embed players this way) | MVP |
| Detect DASH (`.mpd`) | v1 |
| "Streams found" badge with a list (quality, type, source frame) | MVP |
| Auto-open the player when a stream is found (setting) | MVP |
| Pick the best variant automatically (highest resolution, skip ads/preroll) | v1 |
| Capture subtitle tracks (`.vtt`, `.srt`, `.ass`) found on the page | v1 |
| Pause and mute the site's own player when AnymePlayr takes over | MVP |
| User-editable **site rules** (URL pattern → extra headers / custom selectors / ignore patterns) | v1 |
| Detect "next episode" links so the player can go to the next episode | Later |

## 3. Player
### Core
| Feature | Priority |
|---|---|
| Play / pause (click, Space, K) | MVP |
| Seek bar with buffered range, hover time preview | MVP |
| Skip ±5 s / ±10 s / ±85 s (one OP length), all configurable | MVP |
| Volume, mute, volume boost above 100% | MVP / v1 |
| Fullscreen, Picture-in-Picture | MVP / v1 |
| Playback speed 0.25×–4× | MVP |
| Quality selector (HLS levels) + auto | MVP |
| Resume from where you stopped (per video URL / page) | v1 |
| Background audio playback (iOS/macOS) | v1 |
| Background play for websites (one setting for all sites, off by default) | v1 |
| Sleep timer: minutes, or the end of the episode | v1 |
| Media keys / Now Playing integration (macOS, Windows SMTC, iOS lock screen) | v1 |

### Anime-focused
| Feature | Priority |
|---|---|
| **Skip intro / outro** button (the site's own times, plus a fixed "+85 s" fallback) | v1 |
| Auto-skip OP/ED (with shared timestamps if available) | Later |
| Subtitle support: VTT, SRT; **ASS/SSA with styling** (libass-wasm / JASSUB, or mpv) | v1 |
| Subtitle style editor: font, size, color, outline, shadow, position, delay | v1 |
| Audio track switch (sub/dub when the stream has both) | v1 |
| Next episode button and auto-play next | Later |
| Anime4K upscaling shaders (mpv backend) | Later |

### Customization ("fully customizable")
| Feature | Priority |
|---|---|
| Themes: colors, accent, control bar style, corner radius, icon set | v1 |
| Control layout editor: choose which buttons appear and in what order | v1 |
| Keyboard shortcut remapping | v1 |
| Gesture mapping (iOS): double-tap seek, swipe for volume/brightness, long-press 2× | v1 |
| Auto-hide timing, always-on progress bar option | v1 |
| Import/export settings and themes as a `.toml` / `.json` file | v1 |
| Custom CSS for the player (power users) | Later |
| Player backend switch: Web (hls.js) ↔ mpv (desktop) | Later |

## 4. Ad blocking
| Feature | Priority |
|---|---|
| Built-in engine (`adblock-rust`), network blocking | MVP |
| Default lists: uBlock filters, EasyList, EasyPrivacy, uBO Badware, Peter Lowe | MVP |
| Cosmetic filtering (hide ad elements with CSS + scriptlets where supported) | v1 |
| Filter list manager: enable/disable, add a custom list URL, auto-update | v1 |
| "My filters" text box (uBO syntax) | v1 |
| Per-site allowlist | v1 |
| Blocked-request counter per page | v1 |
| Element picker ("block this element") | Later |
| **Windows only:** load real uBlock Origin / uBO Lite as a WebView2 extension | Later |

## 5. Downloads
| Feature | Priority |
|---|---|
| Download the video playing in AnymePlayr (HLS → one `.ts`/`.mp4` file, MP4 as is) | v1 |
| Continue from what's already buffered: only missing pieces are fetched | v1 |
| Download list: progress, pause/resume, cancel, open file/folder | v1 |
| Choose quality (HLS variants) and download folder | v1 |
| Play downloaded files offline in AnymePlayr's player | v1 |
| Download plain audio files from a page as songs, with title, artist and cover | v1 |
| Songs: playlists, shuffle, repeat, background play, lock-screen previous / next | v1 |
| iOS downloads (app storage, Files app) | Later |

## 6. App and system
| Feature | Priority |
|---|---|
| Settings screen | MVP |
| Local storage (SQLite) for bookmarks, history, resume points, settings | MVP / v1 |
| Auto-update (desktop, Tauri updater) | v1 |
| Dark/light theme following the system | MVP |
| Crash-safe: a broken site never crashes the player | MVP |
| Localization | Later |
| Optional sync (iCloud / file-based) | Later |

## Explicitly out of scope
- DRM playback or getting around DRM
- Built-in lists of piracy sites
- Downloading DRM-protected video
