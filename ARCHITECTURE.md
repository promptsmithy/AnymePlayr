# ARCHITECTURE — AnymePlayr

## Stack at a glance
| Layer | Choice | Why |
|---|---|---|
| App framework | **Tauri v2** (Rust) | One codebase for macOS / Windows / iOS, uses the system webview, small bundles |
| Core logic | **Rust** workspace crates | Speed, safety, shared across platforms |
| App UI (shell + player) | **Svelte 5 + TypeScript + Vite** | Tiny runtime, quick to build UI. *Alternative if you want all Rust:* **Leptos** (WASM) |
| Video playback (MVP) | `<video>` + **hls.js** (+ dash.js later) | Works on every platform including iOS 17.1+ (ManagedMediaSource) |
| Video playback (desktop, later) | **libmpv** through the `libmpv2` crate | Best-in-class decoding, ASS subtitles, Anime4K shaders |
| Subtitles (web backend) | **ASS.js** for ASS/SSA (cleaned first by `anymeplayr_core::subtitle::clean_ass`); native `<track>` for VTT | Anime subtitle styling in 34 KB instead of JASSUB's 2.4 MB |
| Ad blocking | **`adblock`** crate (Brave's adblock-rust) | Reads uBO/EasyList syntax, fast, built for Rust |
| Stream proxy | **hyper/axum** on `127.0.0.1` *or* a Tauri custom URI scheme, plus **reqwest** | Adds Referer/Origin/cookies, rewrites playlists |
| Storage | **SQLite** through `rusqlite` (bundled) | Bookmarks, history, resume points |
| Settings | TOML file through `serde` + `toml` | Easy to read, import and export |
| iOS native parts | Small **Swift Tauri plugin** | AVAudioSession, PiP, Now Playing |

## High-level diagram

```
┌──────────────────────────── AnymePlayr window ────────────────────────────┐
│  ┌─────────────── "shell" webview (trusted, local UI) ────────────┐ │
│  │  Address bar · Bookmarks · Streams-found badge · Settings      │ │
│  │  ┌──────────────── Player view ────────────────┐               │ │
│  │  │ <video> + hls.js + custom controls + ASS.js │◄── stream://  │ │
│  │  └─────────────────────────────────────────────┘               │ │
│  └────────────────────────────────────────────────────────────────┘ │
│  ┌─────────────── "site" webview (UNTRUSTED, remote) ─────────────┐ │
│  │  https://some-anime-site.example                               │ │
│  │   ├─ injected: sniffer.js (all frames)                         │ │
│  │   ├─ injected: cosmetic.css / scriptlets                       │ │
│  │   └─ network: blocked by adblock rules                         │ │
│  └────────────────────────────────────────────────────────────────┘ │
└─────────────────────────────────────────────────────────────────────┘
                 │ report_stream (only allowed IPC)  ▲ rules / CSS
                 ▼                                   │
┌──────────────────────────── Rust core ──────────────────────────────┐
│ anymeplayr-sniffer  : classify URLs, rank variants, site rules            │
│ anymeplayr-adblock  : adblock-rust engine, list updater, Apple rule build │
│ anymeplayr-proxy    : header injection, m3u8 rewrite, range requests      │
│ anymeplayr-store    : SQLite + settings                                   │
└─────────────────────────────────────────────────────────────────────┘
```

**Two webviews, two trust levels.** The `shell` webview runs our own UI and can call every Tauri command. The `site` webview loads arbitrary websites and, through a Tauri v2 *capability* limited to that label and remote URLs, can call **only** `report_stream`, which validates its input strictly. Never give remote content access to filesystem, shell or settings commands.

> Multi-webview in one window is behind Tauri's `unstable` feature on desktop. If it's flaky on a platform (especially iOS), fall back to switching between two full-window webviews (browse mode ↔ player mode). Hide this behind a `ViewHost` trait so the UI doesn't care which is used.

## Flow: from website to player
1. User types `example.com` → shell normalizes it → `site` webview navigates.
2. The ad blocker is already active (rules installed before the first navigation).
3. `sniffer.js` runs in **every frame** (use Tauri's all-frames initialization script; check the current API name in the Tauri v2 docs). It reports candidate URLs from:
   - `PerformanceObserver({ type: "resource" })`: catches every resource the frame loads, even ones we didn't hook
   - hooks on `fetch` and `XMLHttpRequest.open`
   - `HTMLMediaElement.src` / `<source>` mutations (MutationObserver)
   - `MediaSource` / `SourceBuffer` creation (tells us "an MSE player is running here, look for the manifest")
4. **Windows extra:** the Rust side also hooks WebView2 `WebResourceRequested` (through `webview.with_webview(...)` → `ICoreWebView2`), so it sees **all** requests at the network level, including request headers.
5. Rust `anymeplayr-sniffer` classifies each URL (by extension and by content-type when it probes it): `hls | dash | progressive | subtitle | ignore`. It records `{url, frame_origin, page_url, referer, detected_at}` and ranks the results (master playlist > media playlist, longest duration, not an ad domain).
6. Shell shows a **"Streams found (n)"** badge. If auto-open is on, it picks the best one.
7. Shell tells `sniffer.js` to pause and mute the site's `<video>` elements.
8. Player loads `stream://play/<id>/master.m3u8` → **anymeplayr-proxy**:
   - fetches upstream with the **Referer = embedding frame's URL**, the right Origin, the User-Agent and cookies from the site webview
   - **rewrites every URI in the playlist** (variants, segments, keys, subtitles) to go back through `stream://`
   - supports `Range` requests for MP4
   - streams bytes; doesn't buffer whole files
9. Player state (position, chosen quality, subtitle track) is saved to `anymeplayr-store` keyed by page URL + stream URL.

### Proxy transport per platform
| Platform | Recommended | Notes |
|---|---|---|
| macOS / iOS | Tauri custom URI scheme (`register_asynchronous_uri_scheme_protocol`) | Backed by `WKURLSchemeHandler`, nothing listening on a port |
| Windows | Same API (served as `http://stream.localhost/...`) | Or a `127.0.0.1:<random>` axum server if streaming large files through the scheme handler is slow |
| mpv backend | `127.0.0.1:<random>` HTTP server with a random token in the path | mpv can't read custom schemes. Alternatively pass `--http-header-fields` directly to mpv |

## Ad blocking design (`anymeplayr-adblock`)
1. **Lists**: download on first run and refresh every 24 h (ETag/If-Modified-Since), cached in the app data folder. Ship a bundled snapshot so the first launch blocks ads offline.
   - Defaults: uBlock filters, uBlock Badware, uBlock Privacy, EasyList, EasyPrivacy, Peter Lowe's list.
2. **Engine**: `adblock::Engine` built from the lists, serialized to disk (`engine.serialize()`) so startup takes milliseconds.
3. **Applying it per platform:**

| Platform | Network blocking | Cosmetic filtering |
|---|---|---|
| Windows | `WebResourceRequested` → `engine.check_network_request()` → reply with an empty 403 response | Inject CSS from `engine.url_cosmetic_resources(url)` on navigation + scriptlets |
| macOS / iOS | Convert filters to **WKContentRuleList** JSON (adblock-rust has a `content-blocking` feature for this), compile once, cache, add to the webview's `userContentController` | Same: inject CSS/scriptlets with a user script |

   WebKit has a rule-count limit per content rule list. Split into several lists and check the current limit when you build it.
4. **Pop-up / redirect protection**: deny `window.open` and new-window requests from the site webview by default. Block top-level navigations to known ad domains (check them against the engine).
5. **Real uBlock Origin (Windows, optional)**: set `AreBrowserExtensionsEnabled = true` on the WebView2 environment options, then `Profile.AddBrowserExtensionAsync(path_to_unpacked_ubo)`. Hide this behind a setting and treat it as experimental.

## Player design
- Player UI is Svelte components driven by a **`PlayerBackend` interface**:
  ```ts
  interface PlayerBackend {
    load(src: StreamSource): Promise<void>;
    play(): void; pause(): void; seek(t: number): void;
    setRate(r: number): void; setVolume(v: number): void;
    levels(): Level[]; setLevel(i: number | "auto"): void;
    audioTracks(): Track[]; subtitleTracks(): Track[];
    on(event: PlayerEvent, cb: (...a: any[]) => void): Unsubscribe;
  }
  ```
  - `WebBackend` = `<video>` + hls.js (MVP)
  - `MpvBackend` = Tauri commands → `libmpv2` rendering into a native child window or through the render API (desktop, later)
- **Customization is data**: a `PlayerConfig` (TOML) holds the theme tokens (CSS variables), the control layout (an ordered list of button IDs per zone), keybindings, gestures, seek steps, subtitle style and auto-hide delay. The UI renders from config, so "fully customizable" doesn't require code changes.

## Workspace layout
```
anymeplayr/
├─ Cargo.toml                # [workspace]
├─ crates/
│  ├─ anymeplayr-sniffer/          # URL classification, ranking, site rules (pure Rust, unit-tested)
│  ├─ anymeplayr-adblock/          # adblock-rust wrapper, list updater, Apple rule compiler
│  ├─ anymeplayr-proxy/            # header injection, m3u8 rewriting, range passthrough
│  └─ anymeplayr-store/            # SQLite schema + migrations, settings (serde/toml)
├─ src-tauri/
│  ├─ src/
│  │  ├─ main.rs / lib.rs    # Tauri builder, plugin wiring, mobile entry point
│  │  ├─ commands.rs         # shell-only commands
│  │  ├─ site_bridge.rs      # report_stream (only command for the site webview)
│  │  ├─ views.rs            # ViewHost: create shell + site webviews
│  │  └─ platform/
│  │     ├─ windows.rs       # WebView2 WebResourceRequested, extensions
│  │     └─ apple.rs         # WKContentRuleList install, user scripts
│  ├─ inject/
│  │  ├─ sniffer.js          # injected into all frames of the site webview
│  │  ├─ page.js             # reads episodes and servers; run from Rust, frames in an isolated script world (frames.rs)
│  │  └─ cosmetic.js
│  ├─ capabilities/
│  │  ├─ shell.json          # full app permissions, local only
│  │  └─ site.json           # remote: https://*  → allow only report_stream
│  ├─ gen/apple/             # Xcode project (generated by `tauri ios init`)
│  └─ tauri.conf.json
├─ plugins/
│  └─ tauri-plugin-anymeplayr-media/ # Swift (iOS/macOS): AVAudioSession, PiP, Now Playing
└─ ui/                         # Svelte app
   ├─ src/lib/player/          # PlayerBackend, WebBackend, controls, gestures
   ├─ src/lib/browse/          # address bar, bookmarks, streams badge
   ├─ src/lib/settings/
   └─ src/lib/theme/           # CSS variable tokens, default themes
```

## Key crates and packages
| Purpose | Crate / package |
|---|---|
| App | `tauri` 2.x (features: `unstable` for multi-webview), `tauri-build` |
| Ad blocking | `adblock` (feature `content-blocking` for Apple) |
| HTTP | `reqwest` (rustls, stream), `hyper`/`axum` (if using a localhost server) |
| Playlist parsing | `m3u8-rs` |
| Async | `tokio` |
| Storage | `rusqlite` (feature `bundled`), `refinery` or hand-written migrations |
| Config | `serde`, `toml`, `directories` |
| Logging | `tracing`, `tracing-subscriber` |
| Windows | `webview2-com`, `windows` (for ICoreWebView2 access) |
| Apple | `objc2`, `objc2-web-kit` (WKContentRuleListStore) |
| mpv (later) | `libmpv2` |
| UI | `svelte`, `vite`, `@tauri-apps/api`, `hls.js`, `assjs`, `dashjs` (later) |

> Crate APIs change. Check each one against docs.rs before you write against it, especially Tauri multi-webview, all-frames init scripts, cookie access, and the `adblock` content-blocking feature.

## Security rules
- The site webview is **hostile**. Validate every `report_stream` payload: URL scheme must be http/https, size limits, rate limits.
- The proxy accepts only stream IDs that the sniffer has registered. It's **never an open proxy**, and the localhost server needs a random token.
- Don't pass site cookies to any host other than the one they belong to.
- Use a strict CSP for the shell webview.

## Performance budget
| Metric | Target |
|---|---|
| Desktop cold start to address bar | < 1 s |
| Ad engine load (deserialized) | < 50 ms |
| `check_network_request` | < 0.1 ms/request |
| Stream detected → first frame | < 2 s on a normal connection |
| Idle RAM (no site loaded) | < 100 MB |
| Installer size (no mpv) | < 20 MB |
