# CONTEXT — AnymePlayr

## One-line pitch
Type in a website, browse it with ads blocked, and watch its videos in a fast native-feeling player that you control instead of the site's player.

## The problem
- Streaming sites, especially anime sites, are full of pop-ups, redirects and overlay ads, and their embedded players are slow, inconsistent and can't be customized.
- Each site has its own player: different shortcuts, no saved settings, bad subtitle styling, no skip-intro button, no proper speed control.
- Browsers can do this with extensions, but you have to repeat the setup on every device, and on iOS you can't install extensions at all.

## The solution
AnymePlayr is a dedicated "video browser":
1. **Browse view**: an embedded webview where you open a site and navigate normally. The built-in ad blocker is always on.
2. **Stream sniffer**: watches the page's network requests and media elements and finds the actual video stream (HLS `.m3u8`, DASH `.mpd`, `.mp4`, `.webm`).
3. **Player view**: plays that stream in AnymePlayr's own player. The site's player is hidden or muted. You get the same controls, shortcuts, subtitle style, themes and saved positions on every site.

## Target platforms
| Platform | Priority | Webview engine | Notes |
|---|---|---|---|
| macOS | P0 | WKWebView | Main development platform |
| Windows | P0 | WebView2 (Chromium) | Best platform for extensions and network interception |
| iOS / iPadOS | P1 | WKWebView | Most restricted. See "iOS reality" below |
| Linux, Android | Later | WebKitGTK / Android WebView | Free with Tauri, but not a goal right now |

## Is this possible? Yes, with these caveats

### ✅ Rust, fast and small
Use **Tauri v2**, which has a Rust core and uses the OS's own webview. It supports macOS, Windows, iOS, Android and Linux from one codebase. A typical app bundle is **about 5–15 MB**, compared with 100 MB or more for Electron. Everything that matters for performance (stream detection, ad blocking, the proxy, storage) runs in Rust.

### ✅ Custom player with play/pause, fully customizable
The player is AnymePlayr's own UI. Two backends are planned:
- **Web player (all platforms, MVP)**: `<video>` plus `hls.js`/`dash.js`, with all controls written by us. Easy to theme, works on iOS.
- **mpv backend (desktop, later)**: `libmpv` for very good decoding, shaders (Anime4K upscaling), and wide format support. Adds about 30 MB on desktop.

### ✅ Built-in ad blocker (recommended)
Use **Brave's `adblock-rust` crate**, the same engine Brave browser uses. It reads **uBlock Origin's own filter lists** (uBO filters, EasyList, EasyPrivacy, Peter Lowe's, and others). You get most of what uBO blocks, built in, on every platform.

### ⚠️ Installing the actual uBlock Origin extension: Windows only
- **Windows (WebView2)**: the WebView2 API can load browser extensions (`AreBrowserExtensionsEnabled` and `AddBrowserExtensionAsync`). uBO (an MV2 build, or uBO Lite as MV3) *can* be side-loaded. Treat this as an optional extra.
- **macOS / iOS (WKWebView)**: there's no extension support in an embedded webview. Use the built-in engine instead, which on Apple platforms compiles the same filter lists into native `WKContentRuleList` rules.
- **Decision**: the built-in `adblock-rust` engine is the main ad blocker everywhere. Loading uBO on Windows is a later feature that can be turned on.

### ⚠️ Things that will NOT work (by design or by law)
- **DRM streams** (Widevine/FairPlay) can't be extracted and played in a custom player. For those sites AnymePlayr just shows the site normally, with ads blocked.
- **`blob:` URLs** from MediaSource can't be extracted directly. The sniffer has to catch the `.m3u8`/segment requests *before* they turn into a blob. That's why network interception matters.
- Some sites tie streams to a **Referer, Origin, cookies or tokens**. AnymePlayr's local Rust proxy has to replay those headers (see ARCHITECTURE.md).

### ⚠️ iOS reality
- App Store review often rejects apps that pull video out of third-party sites or block ads inside other sites' content. Plan to distribute through **TestFlight, AltStore, sideloading, or EU alternative marketplaces**, or keep the App Store build general-purpose ("a browser with a better video player").
- WKWebView on iOS doesn't expose every network request to the app. Detection depends on injected JavaScript plus content rules, so it's less complete than on Windows.
- Background playback needs `UIBackgroundModes: audio`; WebKit still pauses a video when the app leaves the screen, so the player plays it again right away.

### Legal note
AnymePlayr is a general-purpose tool, like a browser. It doesn't host, index or recommend content. Users are responsible for the sites they visit. Don't ship built-in links to piracy sites. The same goes for downloads: the user starts them and is responsible for respecting the site's terms and copyright.

## Non-goals (for now)
- Built-in content catalog, scrapers or site-specific "providers"
- Syncing accounts across devices (local-first; sync could come later)
- Getting around DRM

## Guiding principles
1. **Fast**: under 1 s cold start on desktop, under 50 ms player UI response, under 100 MB RAM while idle.
2. **Small**: desktop installer under 20 MB without mpv.
3. **Private**: no telemetry, no account, everything stored locally.
4. **Customizable**: every control, shortcut, color and subtitle style can be configured and saved as a theme file.
5. **Works on any site**: generic stream detection first. Per-site fixes are optional "site rules" that users can edit, never hard-coded.
