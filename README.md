<div align="center">

<img src="icon.png" width="96" alt="AnymePlayr icon">

# AnymePlayr: one clean video player for any website

**Free, open source video browser for iPhone and Windows.<br>
Open a website, and its videos play in one simple player, with ads and pop-ups blocked.**

[![Latest version](https://img.shields.io/github/v/release/promptsmithy/AnymePlayr?label=version&color=4a7bff)](https://github.com/promptsmithy/AnymePlayr/releases/latest)
[![GPL 3 licence](https://img.shields.io/badge/licence-GPL_3-4a7bff)](LICENSE)
![iOS 16 or later, Windows 10 and 11](https://img.shields.io/badge/runs_on-iOS_16_%2B_Windows_10%2F11-4a7bff)

[**Download**](https://github.com/promptsmithy/AnymePlayr/releases/latest) ·
[Install](#install) ·
[Watch](#watch-a-video) ·
[Sync](#sync-your-devices) ·
[Questions](#questions)

<img src="docs/player.jpg" width="720" alt="A video in AnymePlayr's player on an iPhone, with large glass buttons">

</div>

Every website has its own video player, with its own buttons, its own shortcuts and its own ads.
AnymePlayr finds the video on the page and plays it in a player that looks and works the same everywhere.

- **Ads and pop-ups blocked** while you browse, with filter lists you can choose and add to
- **The same controls everywhere:** gestures on the phone, keyboard shortcuts on the PC, speed, quality and sleep timer
- **Next and previous episode** without leaving the player or full screen
- **Continue watching** where you stopped
- **Your own subtitle style**, with size, colour and position
- **Downloads** for watching offline, and songs in your own playlists
- **Private:** no account and no tracking

### Is it for you?

| Good at | Not able to do |
|---|---|
| Series and films on sites with an awkward player | Videos with copy protection (DRM) |
| Remembering episodes across many sites | Every site: some hide their videos or block apps like this |
| Watching offline what you downloaded | Finding videos for you: it lists and recommends nothing |

## Install

### iPhone (iOS 16 or later)

AnymePlayr is not in the App Store. With [SideStore](https://sidestore.io):

1. Open **Sources** and tap **+**.
2. Add this address:

   ```
   https://raw.githubusercontent.com/promptsmithy/AnymePlayr/main/sidestore.json
   ```

3. Install AnymePlayr from the new source. New versions show up there as updates.

Or download the unsigned `.ipa` and sign it with your own Apple ID in AltStore, Sideloadly or a similar tool.
With a free Apple ID it must be renewed every 7 days.

### Windows 10/11 (64-bit)

Download `AnymePlayr_<version>_x64.exe` from the
[latest release](https://github.com/promptsmithy/AnymePlayr/releases/latest) and open it. There is nothing to install.

**SmartScreen may warn**, because the app is not code signed. Choose *More info*, then *Run anyway*.

To see if there is a new version, press *Check now* in the settings. AnymePlayr never checks by itself.

### Mac

There is no ready-made download, but you can [build it yourself](#build-it-yourself).

## Watch a video

1. Type a website in the address bar and open a video's page as usual.
2. Press the **▶ AnymePlayr** button on the video, or **▶** at the top.
3. Use the arrow at the top left to go back to the site.

If there is no button yet, start the video on the site first. Many sites only load it then.

| On the PC | Does |
|---|---|
| Space or K | Play and pause |
| ← and →, J and L | Jump 5 or 10 seconds |
| ↑ and ↓, M | Volume and mute |
| F, Esc | Full screen, and back |
| Shift+N, Shift+P | Next and previous episode |
| S | Skip the intro (or automatically: *Settings → Episodes*) |
| C | Subtitles |

On the iPhone, swipe up or down on the left for volume and on the right for brightness, and double-tap a side to jump.
Hold the video to play it at 2× until you let go. You can turn this off in the settings.

On Windows, *Settings → Upscale the video* makes lines sharper when the window is larger than the video.
Choose between [ArtCNN](https://github.com/Artoriuz/ArtCNN), [Anime4K-Ultra](https://github.com/Th-Underscore/Anime4K-Ultra)
and [Anime4K](https://github.com/bloc97/Anime4K). It uses your graphics card and more memory, and is off until you choose one.

## Sync your devices

AnymePlayr can keep *Continue watching* and your favourites the same on your iPhone and PC. It has no server of its own.
It saves one encrypted file in a **private GitHub repository that you own**. You choose the password, and only
your devices can read the file. Sync is off until you set it up under *Settings → Sync*.

## Questions

**Does it work on every website?**
No. It looks for normal video streams (HLS and MP4), so it works on many sites without knowing them. Some sites hide their
videos too well.

**Can it play or download videos with DRM?**
No, and it never will.

**Does it come with videos or links to them?**
No. AnymePlayr is a tool, like a browser. It does not host, list or recommend any content. You are responsible for the
sites you visit, for what you download, and for respecting their terms and copyright.

**Is it free?**
Yes, and open source under the GNU GPL, version 3. There are no accounts, ads or tracking.

**I had Mado. Is this the same app?**
Yes, it is the new name. AnymePlayr installs as a new app and starts empty. Lists synced with
Mado are not carried over.

## Problems

Open an [issue](https://github.com/promptsmithy/AnymePlayr/issues) and say what happened, on which device and in which
version. Issues are public, so leave out anything private.

## How it works

The website runs in a view of its own that can only tell the app which videos it loads. AnymePlayr plays them through
a small proxy inside the app, which asks the video server for them the way the site would.
[ARCHITECTURE.md](ARCHITECTURE.md) explains the parts and the security rules.

## Built with AI

AnymePlayr was built using AI: the code, tests and texts were written with
[Claude Code](https://claude.com/claude-code), and the results were tried on a real iPhone and a real Windows PC.

## Build it yourself

The core is written in Rust with [Tauri](https://tauri.app), the interface in Svelte. You need Rust, Node 22 and the
Tauri command line (`cargo install tauri-cli --locked`).

| Folder | Contents |
|---|---|
| `crates` | Streams, playlists, episodes, downloads, sync and ad blocking, without anything platform specific |
| `src-tauri` | The app itself, for iPhone, Windows and Mac |
| `ui` | Interface and player |

```
npm --prefix ui install
cargo tauri dev                 # run it on this computer
cargo tauri build               # build it for this computer
scripts/ipa.sh                  # iPhone app; needs Xcode
cargo test --workspace
npm --prefix ui run check
```

[FEATURES.md](FEATURES.md) and [CONTEXT.md](CONTEXT.md) describe the original plan.

## Licence

Copyright (C) 2026 The AnymePlayr authors

AnymePlayr is free software under the [GNU GPL, version 3](LICENSE). You may use, change and share it.
If you share a changed version, you must share its source code under the same licence and credit
AnymePlayr by Promptsmithy, as [NOTICE](NOTICE) says. It comes with no warranty.

The libraries it is built with have their own licences, see
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). It includes an unmodified copy of
[EasyList](https://easylist.to/), see [its licence](src-tauri/lists/README.md). The picture above shows
[Big Buck Bunny](https://peach.blender.org), (c) Blender Foundation, CC BY 3.0.
