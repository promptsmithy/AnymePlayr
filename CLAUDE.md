# CLAUDE.md — instructions for AI assistants working on AnymePlayr

Read [CONTEXT.md](CONTEXT.md), [FEATURES.md](FEATURES.md) and [ARCHITECTURE.md](ARCHITECTURE.md) before making changes.

## Project in one paragraph
AnymePlayr is a Tauri v2 app (Rust core, Svelte + TS UI) for macOS, Windows and iOS. It loads arbitrary websites in an untrusted `site` webview with a built-in ad blocker (`adblock` crate), detects video streams (HLS/MP4/DASH) through an injected sniffer and, on Windows, through network hooks. It plays them in its own customizable player (`<video>` + hls.js, mpv later) through a local Rust proxy that adds the right Referer/cookies and rewrites playlists.

## Commands
- Dev: `cargo tauri dev`
- iOS: `cargo tauri ios dev`
- IPA for SideStore: `scripts/ipa.sh` (raises the version each time, so it installs as an update)
- Mac app (Apple silicon and Intel): `scripts/mac.sh`
- Release (only when the user asks; build the IPA and the Mac app first): `scripts/release.sh prepare notes.md`, commit, push to `windows`, then `scripts/release.sh publish notes.md RUN`
- Windows installer and a test on a real Windows: push to the `windows` branch (`.github/workflows/windows.yml`); it publishes nothing
- Tests: `cargo test --workspace` and `npm --prefix ui run check`
- Lint: `cargo fmt --all && cargo clippy --workspace -- -D warnings && npm --prefix ui run check`

## Rules
- **Security first:** the `site` webview is hostile. It may call only `report_stream` and `request_play` (approved by the user, Dec 2026). Never add commands to `capabilities/site.json` without explicit approval. Validate all input from it. The proxy serves only registered stream IDs.
- Keep logic that doesn't depend on a platform in `crates/*` as pure, unit-tested Rust. Platform code goes in `src-tauri/src/platform/`.
- Player features go through the `PlayerBackend` interface. Never call hls.js directly from controls.
- Everything users can customize lives in `PlayerConfig` (TOML). Don't hard-code colors, shortcuts or layouts in components.
- No per-site hard-coded hacks in Rust. Use user-editable site rules.
- Don't add DRM workarounds or built-in links to content sites.
- Downloads are allowed (approved by the user, Dec 2026): only streams AnymePlayr detected and plays without DRM, started by the user, saved to a folder they choose. Never download DRM-protected media.
- Check crate APIs (Tauri 2 multi-webview, init scripts, `adblock`) against current docs.rs before you use them. They change often.
- Keep bundle size in mind: ask before adding heavy dependencies.
