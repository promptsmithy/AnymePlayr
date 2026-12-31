//! Streams found on the current page: validation of sniffer reports, the
//! registry the proxy checks against, and the shell commands for playing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anymeplayr_core::skip::{Skip, clean};
use anymeplayr_core::song::Song;
use anymeplayr_core::stream::{StreamKind, classify};
use serde::{Deserialize, Serialize};
use tauri::http::{HeaderValue, header::CONTENT_TYPE};
use tauri::{AppHandle, Emitter, Manager, Runtime, Webview};
use url::Url;

use crate::fetcher::{Fetcher, Requester};
use crate::views::{SHELL, SITE};

const MAX_STREAMS: usize = 200;
/// Subtitles a page may list without using them.
const MAX_OFFERED: usize = 60;
/// Audio files a page may list (pages can link to hundreds).
const MAX_SONGS: usize = 100;
const MAX_URL_LEN: usize = 4096;
/// Allowed proxied URLs per stream (segments, keys, variants).
const MAX_ALLOWED_PER_STREAM: usize = 50_000;

/// What the sniffer sends. Hostile input: validate everything.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    url: String,
    frame_url: String,
    content_type: Option<String>,
    /// A subtitle file the site only offers, under this name; it hasn't
    /// loaded it.
    offered: Option<String>,
    /// Not a stream (`url` is empty) but where the intro and outro are.
    skips: Option<Vec<Skip>>,
    /// An audio file: what the page calls it.
    song: Option<Song>,
}

/// An audio file found on the page.
#[derive(Debug, Clone, Serialize)]
pub struct SongInfo {
    pub id: u64,
    /// The same as its download's.
    pub key: String,
    #[serde(flatten)]
    pub song: Song,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub id: u64,
    pub url: String,
    pub kind: StreamKind,
    /// The page or frame that loaded it; sent upstream as Referer.
    pub frame_url: String,
    /// The site page it was found on, and that page's title, so the user
    /// can tell episodes apart.
    pub page_url: String,
    pub page_title: String,
}

/// A subtitle file found on the page, served by the proxy as WebVTT.
#[derive(Debug, Clone, Serialize)]
pub struct SubtitleInfo {
    pub id: u64,
    pub label: String,
    pub src: String,
    /// The site only lists it; the ones without this are in use there.
    pub offered: bool,
}

struct Entry {
    info: StreamInfo,
    from: Requester,
    /// Subtitles: the name the site gives it.
    label: Option<String>,
    /// Subtitles: listed by the site, but used by neither it nor AnymePlayr yet.
    offered: bool,
    /// Audio files: their details, and how much the page told about them.
    song: Option<(u8, Song)>,
    /// `Inner::clicks` when it was found.
    clicks: u64,
    /// `Inner::played` when it was found.
    played: u64,
    /// URLs the proxy may fetch for this stream: the stream itself plus
    /// everything its playlists point to. Nothing else is ever proxied.
    allowed: HashSet<String>,
}

impl Entry {
    fn subtitle_label(&self) -> String {
        let given = self.label.as_deref().unwrap_or_default();
        anymeplayr_core::subtitle::label_from(given, &self.info.url)
    }
}

#[derive(Default)]
pub struct Registry {
    inner: Mutex<Inner>,
    /// When the site last asked to play something (rate limit).
    last_play_request: Mutex<Option<std::time::Instant>>,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    entries: Vec<Entry>,
    /// Title of the page currently in the site view.
    page_title: String,
    /// How many pages have been opened: tells whether one is still there.
    pages: u64,
    /// How often AnymePlayr clicked something on this page (another episode or
    /// server, without a new page).
    clicks: u64,
    /// Taken from `next_id`: when AnymePlayr last started a video.
    played: u64,
    /// The latest intro and outro times, and when they came.
    skips: Vec<Skip>,
    skips_at: u64,
}

impl Registry {
    pub fn set_page_title(&self, title: &str) {
        self.inner.lock().unwrap().page_title = title.chars().take(300).collect();
    }

    /// Already known as something the site uses?
    #[cfg(windows)]
    pub fn has(&self, url: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        let clicks = inner.clicks;
        // As in `add`: one from before the last clicks is new again.
        let known = |e: &Entry| e.info.url == url && !e.offered && e.clicks + 1 >= clicks;
        inner.entries.iter().any(known)
    }

    /// Register a stream; returns its id if it is new.
    fn add(
        &self,
        url: Url,
        kind: StreamKind,
        frame_url: Url,
        page_url: String,
        offered: Option<String>,
    ) -> Option<u64> {
        let mut inner = self.inner.lock().unwrap();
        let subtitles = inner.entries.iter().filter(|e| e.offered).count();
        if offered.is_some() && subtitles >= MAX_OFFERED {
            return None;
        }
        // Now the site uses one it had only listed.
        if offered.is_none()
            && let Some(e) = inner
                .entries
                .iter_mut()
                .find(|e| e.offered && e.info.url == url.as_str())
        {
            e.offered = false;
            return Some(e.info.id);
        }
        // Back to an episode or server left before the last one: its video is
        // new again. The one just left may still be loading something.
        let (clicks, played) = (inner.clicks, inner.played);
        inner
            .entries
            .retain(|e| e.info.url != url.as_str() || e.clicks + 1 >= clicks);
        let audio = |e: &&Entry| e.info.kind == StreamKind::Audio;
        if inner.entries.len() - inner.entries.iter().filter(audio).count() >= MAX_STREAMS
            || inner.entries.iter().any(|e| e.info.url == url.as_str())
        {
            return None;
        }
        inner.next_id += 1;
        let info = StreamInfo {
            id: inner.next_id,
            url: url.to_string(),
            kind,
            frame_url: frame_url.to_string(),
            page_url,
            page_title: inner.page_title.clone(),
        };
        inner.entries.push(Entry {
            from: Requester {
                frame: frame_url,
                page: Url::parse(&info.page_url).ok(),
            },
            info,
            offered: offered.is_some(),
            song: None,
            clicks,
            played,
            label: offered,
            allowed: HashSet::from([url.to_string()]),
        });
        Some(inner.next_id)
    }

    /// Register an audio file, or better details of one. True if the list changed.
    fn add_song(&self, url: Url, frame_url: Url, page_url: String, given: &Song) -> bool {
        // Details of what's playing beat a link's text, which beats nothing.
        let told = match given {
            s if !s.artist.trim().is_empty() || s.cover.is_some() => 2,
            s if !s.title.trim().is_empty() => 1,
            _ => 0,
        };
        let song = given.cleaned(&url);
        let find = |inner: &Inner| {
            let mut all = inner.entries.iter();
            all.position(|e| e.info.url == url.as_str() && e.info.kind == StreamKind::Audio)
        };
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(i) = find(&inner) {
                let old = &mut inner.entries[i].song;
                let better = old
                    .as_ref()
                    .is_none_or(|(n, s)| told >= *n && *s != song && told > 0);
                if better {
                    *old = Some((told, song));
                }
                return better;
            }
            let audio = |e: &&Entry| e.info.kind == StreamKind::Audio;
            if inner.entries.iter().filter(audio).count() >= MAX_SONGS {
                return false;
            }
        }
        let id = self.add(url, StreamKind::Audio, frame_url, page_url, None);
        let mut inner = self.inner.lock().unwrap();
        match inner.entries.iter_mut().find(|e| Some(e.info.id) == id) {
            Some(e) => {
                e.song = Some((told, song));
                true
            }
            None => false,
        }
    }

    /// Audio files on the page: those it played first. Pieces of a stream are
    /// left out.
    pub fn songs(&self) -> Vec<SongInfo> {
        let inner = self.inner.lock().unwrap();
        let mut list: Vec<(u8, SongInfo)> = inner
            .entries
            .iter()
            .filter(|e| {
                let mut others = inner.entries.iter().filter(|o| o.info.id != e.info.id);
                !others.any(|o| o.allowed.contains(&e.info.url))
            })
            .filter_map(|e| {
                let (told, song) = e.song.clone()?;
                let id = e.info.id;
                let key = song.key();
                Some((told, SongInfo { id, key, song }))
            })
            .collect();
        list.sort_by_key(|(told, s)| (*told < 2, s.id));
        list.into_iter().map(|(_, s)| s).collect()
    }

    /// What to download for song `id`, and the page it was on.
    pub fn song(&self, id: u64) -> Option<(Song, String)> {
        let inner = self.inner.lock().unwrap();
        let e = inner.entries.iter().find(|e| e.info.id == id)?;
        Some((e.song.as_ref()?.1.clone(), e.info.page_url.clone()))
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.entries.clear();
        inner.pages += 1;
        inner.clicks = 0;
        inner.skips.clear();
    }

    /// Where the site says the intro and outro are.
    fn set_skips(&self, given: &[Skip]) -> bool {
        let skips = clean(given);
        if skips.is_empty() {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        // The same times again can be another episode's.
        let new = inner.skips != skips || inner.skips_at < inner.played;
        inner.next_id += 1;
        inner.skips_at = inner.next_id;
        inner.skips = skips;
        new
    }

    /// AnymePlayr starts a video. A video found after this is another one, and
    /// needs times that came after this too.
    fn playing(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.next_id += 1;
        inner.played = inner.next_id;
    }

    /// The intro and outro of video `id`, if the site gave them.
    pub fn skips(&self, id: u64) -> Vec<Skip> {
        let inner = self.inner.lock().unwrap();
        let mut entries = inner.entries.iter();
        match entries.find(|e| e.info.id == id) {
            Some(e) if inner.skips_at > e.played => inner.skips.clone(),
            _ => Vec::new(),
        }
    }

    /// AnymePlayr is about to click another episode or server on this page. For
    /// another episode, the subtitles and times so far are the wrong ones.
    pub fn clicking(&self, new_episode: bool) {
        let mut inner = self.inner.lock().unwrap();
        inner.clicks += 1;
        if new_episode {
            inner
                .entries
                .retain(|e| e.info.kind != StreamKind::Subtitle);
            inner.skips.clear();
        }
    }

    fn pages(&self) -> u64 {
        self.inner.lock().unwrap().pages
    }

    /// Video streams (not subtitles), in the order they were found. Streams
    /// that are part of another one (the quality variants of a master
    /// playlist) are left out: the player offers those as quality levels.
    pub fn videos(&self) -> Vec<StreamInfo> {
        let inner = self.inner.lock().unwrap();
        let is_part_of_other = |e: &Entry| {
            inner
                .entries
                .iter()
                .any(|o| o.info.id != e.info.id && o.allowed.contains(&e.info.url))
        };
        inner
            .entries
            .iter()
            .filter(|e| is_video(e.info.kind) && !is_part_of_other(e))
            .map(|e| e.info.clone())
            .collect()
    }

    /// AnymePlayr shows this subtitle: keep it with a download too.
    pub fn subtitle_used(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(e) = inner.entries.iter_mut().find(|e| e.info.id == id) {
            e.offered = false;
        }
    }

    /// Subtitle files the page loaded, newest first, then those it lists.
    pub fn subtitles(&self) -> Vec<SubtitleInfo> {
        let inner = self.inner.lock().unwrap();
        let mut list: Vec<SubtitleInfo> = inner
            .entries
            .iter()
            .filter(|e| e.info.kind == StreamKind::Subtitle)
            .filter_map(|e| {
                let url = Url::parse(&e.info.url).ok()?;
                Some(SubtitleInfo {
                    id: e.info.id,
                    label: e.subtitle_label(),
                    offered: e.offered,
                    src: crate::proxy::proxy_url(e.info.id, &url),
                })
            })
            .collect();
        list.reverse();
        // Listed ones in the site's order.
        let (mut offered, mut list): (Vec<_>, Vec<_>) = list.into_iter().partition(|s| s.offered);
        offered.reverse();
        list.extend(offered);
        // "Subtitles", "Subtitles 2"…: tell those with the same name apart.
        let mut seen: HashMap<String, u32> = HashMap::new();
        for s in &mut list {
            let n = seen.entry(s.label.clone()).or_default();
            *n += 1;
            if *n > 1 {
                s.label = format!("{} {n}", s.label);
            }
        }
        list
    }

    /// Address, kind and requester of a stream, to download it.
    pub fn source(&self, id: u64) -> Option<(Url, StreamKind, Requester)> {
        let inner = self.inner.lock().unwrap();
        let e = inner.entries.iter().find(|e| e.info.id == id)?;
        Some((Url::parse(&e.info.url).ok()?, e.info.kind, e.from.clone()))
    }

    /// Label, address and requester of the subtitle files in use, newest first.
    pub fn subtitle_files(&self) -> Vec<(String, Url, Requester)> {
        let inner = self.inner.lock().unwrap();
        let subs = inner.entries.iter().rev();
        subs.filter(|e| e.info.kind == StreamKind::Subtitle && !e.offered)
            .filter_map(|e| {
                let url = Url::parse(&e.info.url).ok()?;
                Some((e.subtitle_label(), url, e.from.clone()))
            })
            .collect()
    }

    pub fn is_subtitle(&self, id: u64) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .entries
            .iter()
            .any(|e| e.info.id == id && e.info.kind == StreamKind::Subtitle)
    }

    fn get(&self, id: u64) -> Option<StreamInfo> {
        let inner = self.inner.lock().unwrap();
        inner
            .entries
            .iter()
            .find(|e| e.info.id == id)
            .map(|e| e.info.clone())
    }

    /// The top-level stream `url` belongs to: itself, or the master playlist
    /// it is a variant of. The newest one wins if several contain it.
    fn resolve(&self, url: &str) -> Option<u64> {
        let inner = self.inner.lock().unwrap();
        let top_level = |e: &Entry| {
            !inner
                .entries
                .iter()
                .any(|o| o.info.id != e.info.id && o.allowed.contains(&e.info.url))
        };
        inner
            .entries
            .iter()
            .filter(|e| e.allowed.contains(url) && top_level(e) && is_video(e.info.kind))
            .map(|e| e.info.id)
            .max()
    }

    /// True if stream `id` is a single file (MP4, WebM…) at exactly `url`.
    pub fn is_progressive_file(&self, id: u64, url: &Url) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.entries.iter().any(|e| {
            e.info.id == id && e.info.kind == StreamKind::Progressive && e.info.url == url.as_str()
        })
    }

    /// If the proxy may fetch `url` for stream `id`, for whom.
    pub fn authorize(&self, id: u64, url: &Url) -> Option<Requester> {
        let inner = self.inner.lock().unwrap();
        let entry = inner.entries.iter().find(|e| e.info.id == id)?;
        entry
            .allowed
            .contains(url.as_str())
            .then(|| entry.from.clone())
    }

    /// Let the proxy fetch `url` for stream `id` (found in its playlist).
    /// Returns true if it was not allowed before.
    pub fn allow(&self, id: u64, url: &Url) -> bool {
        let mut inner = self.inner.lock().unwrap();
        match inner.entries.iter_mut().find(|e| e.info.id == id) {
            // Playlists come from the site too: never let one point the
            // proxy at the user's own machine or network.
            Some(e)
                if e.allowed.len() < MAX_ALLOWED_PER_STREAM
                    && anymeplayr_core::netguard::is_public_http(url) =>
            {
                e.allowed.insert(url.to_string())
            }
            _ => false,
        }
    }
}

fn is_video(kind: StreamKind) -> bool {
    !matches!(kind, StreamKind::Subtitle | StreamKind::Audio)
}

pub fn notify_shell<R: Runtime>(app: &AppHandle<R>) {
    let registry = app.state::<Registry>();
    let _ = app.emit_to(SHELL, "streams", registry.videos());
    let _ = app.emit_to(SHELL, "subtitles", registry.subtitles());
    let _ = app.emit_to(SHELL, "songs", registry.songs());
}

/// Where the intro and outro of stream `id` are.
#[tauri::command]
pub fn list_skips<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: u64,
) -> Result<Vec<Skip>, String> {
    require_shell(&webview)?;
    Ok(app.state::<Registry>().skips(id))
}

/// Subtitle files found on the page.
#[tauri::command]
pub fn list_subtitles<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> Result<Vec<SubtitleInfo>, String> {
    require_shell(&webview)?;
    Ok(app.state::<Registry>().subtitles())
}

fn parse_public(raw: &str) -> Option<Url> {
    if raw.len() > MAX_URL_LEN {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    anymeplayr_core::netguard::is_public_http(&url).then_some(url)
}

/// Called by the sniffer in the site webview. The only command it may call.
#[tauri::command]
pub fn report_stream<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, report: Report) {
    if webview.label() != SITE {
        return;
    }
    let page_url = webview.url().map(|u| u.to_string()).unwrap_or_default();
    on_report(&app, report, page_url);
}

/// A stream the sniffer found on `page_url`. Shared by the desktop command
/// and the iOS site view's message channel.
pub fn on_report<R: Runtime>(app: &AppHandle<R>, report: Report, page_url: String) {
    log::debug!("report_stream: {report:?}");
    if let Some(skips) = &report.skips {
        if app.state::<Registry>().set_skips(skips) {
            log::info!("intro and outro: {skips:?}");
            let _ = app.emit_to(SHELL, "skips", ());
        }
        return;
    }
    // The frame is only used as the Referer. Dev builds also accept local test
    // pages (the stream itself must still be public).
    let frame_url = parse_public(&report.frame_url).or_else(|| {
        cfg!(debug_assertions)
            .then(|| Url::parse(&report.frame_url).ok())
            .flatten()
            .filter(|u| {
                matches!(u.scheme(), "http" | "https") && report.frame_url.len() <= MAX_URL_LEN
            })
    });
    let (Some(url), Some(frame_url)) = (parse_public(&report.url), frame_url) else {
        return;
    };
    let content_type = report.content_type.as_deref().filter(|c| c.len() < 200);
    let Some(kind) = classify(url.as_str(), content_type) else {
        return;
    };
    if kind == StreamKind::Audio {
        let song = report.song.unwrap_or_default();
        return register_song(app, url, frame_url, page_url, &song);
    }
    // Only subtitles can be merely offered, and their name is cut short here.
    let offered = report.offered.filter(|_| kind == StreamKind::Subtitle);
    let offered = offered.map(|l| l.chars().take(80).collect());
    register(app, url, kind, frame_url, page_url, offered);
}

/// Windows: a stream seen on the network, asked for by the page or frame
/// `from`.
#[cfg(windows)]
pub fn on_request<R: Runtime>(
    app: &AppHandle<R>,
    url: &str,
    kind: StreamKind,
    from: &str,
    page_url: String,
) {
    let from = Url::parse(from)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && from.len() <= MAX_URL_LEN);
    if let (Some(url), Some(from)) = (parse_public(url), from) {
        register(app, url, kind, from, page_url, None);
    }
}

fn register_song<R: Runtime>(
    app: &AppHandle<R>,
    url: Url,
    frame_url: Url,
    page_url: String,
    song: &Song,
) {
    let registry = app.state::<Registry>();
    if registry.add_song(url, frame_url, page_url, song) {
        let _ = app.emit_to(SHELL, "songs", registry.songs());
    }
}

/// Audio files found on the page.
#[tauri::command]
pub fn song_list<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> Result<Vec<SongInfo>, String> {
    require_shell(&webview)?;
    Ok(app.state::<Registry>().songs())
}

fn register<R: Runtime>(
    app: &AppHandle<R>,
    url: Url,
    kind: StreamKind,
    frame_url: Url,
    page_url: String,
    offered: Option<String>,
) {
    if let Some(id) = app
        .state::<Registry>()
        .add(url.clone(), kind, frame_url, page_url, offered)
    {
        log::info!("stream found: {kind:?} {url}");
        notify_shell(app);
        if kind == StreamKind::Hls {
            // Learn its quality variants now, so they are grouped under it
            // instead of looking like separate (newer) videos.
            crate::proxy::probe_master(app.clone(), id, url);
        }
    }
}

/// When the site view opens a video file directly (not a web page), WebKit
/// shows its own viewer and the sniffer doesn't run there: register the
/// page URL itself. A web page's address can end like a file's too (a wiki
/// page "Film.webm"), so the server is asked what it is.
pub fn register_if_media_page<R: Runtime>(app: &AppHandle<R>, page: &Url) {
    if !anymeplayr_core::netguard::is_public_http(page) {
        return;
    }
    if let Some(kind) = classify(page.as_str(), None).filter(|k| *k != StreamKind::Subtitle) {
        let (app, page) = (app.clone(), page.clone());
        let opened = app.state::<Registry>().pages();
        tauri::async_runtime::spawn(async move {
            let from = Requester {
                frame: page.clone(),
                page: Some(page.clone()),
            };
            let fetcher = app.state::<Arc<Fetcher>>();
            let first_bytes = HeaderValue::from_static("bytes=0-1");
            let is_web_page = fetcher
                .request(&page, Some(first_bytes), &from)
                .await
                .is_ok_and(|r| {
                    let ct = r.headers().get(CONTENT_TYPE);
                    ct.is_some_and(|c| c.as_bytes().starts_with(b"text/html"))
                });
            if is_web_page || app.state::<Registry>().pages() != opened {
                return;
            }
            if kind == StreamKind::Audio {
                let at = page.to_string();
                register_song(&app, page.clone(), page.clone(), at, &Song::default());
            } else {
                register(
                    &app,
                    page.clone(),
                    kind,
                    page.clone(),
                    page.to_string(),
                    None,
                );
            }
        });
    }
}

#[derive(Clone, Serialize)]
struct PlayRequest {
    id: u64,
}

/// Called by the "▶ AnymePlayr" icon the sniffer draws on each video, after a real
/// click. Only streams already registered (and checked) can be played, and
/// at most one request per second is accepted. The shell decides whether to
/// act on it (only while the site is on screen).
#[tauri::command]
pub fn request_play<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, url: String) {
    if webview.label() == SITE {
        on_play_request(&app, &url);
    }
}

/// The "▶ AnymePlayr" icon was clicked (see `request_play`).
pub fn on_play_request<R: Runtime>(app: &AppHandle<R>, url: &str) {
    if url.len() > MAX_URL_LEN {
        return;
    }
    let registry = app.state::<Registry>();
    {
        let mut last = registry.last_play_request.lock().unwrap();
        let now = std::time::Instant::now();
        if last.is_some_and(|t| now.duration_since(t).as_millis() < 1000) {
            return;
        }
        *last = Some(now);
    }
    match registry.resolve(url) {
        Some(id) => {
            log::info!("play requested from page: stream {id}");
            let _ = app.emit_to(SHELL, "play-request", PlayRequest { id });
        }
        None => log::info!("play requested for an unknown stream: {url}"),
    }
}

fn require_shell<R: Runtime>(webview: &Webview<R>) -> Result<(), String> {
    (webview.label() == SHELL)
        .then_some(())
        .ok_or_else(|| "not allowed".into())
}

#[tauri::command]
pub fn list_streams<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> Result<Vec<StreamInfo>, String> {
    require_shell(&webview)?;
    Ok(app.state::<Registry>().videos())
}

#[derive(Serialize)]
pub struct PlaySource {
    src: String,
    kind: StreamKind,
}

impl PlaySource {
    pub fn new(src: String, kind: StreamKind) -> Self {
        Self { src, kind }
    }
}

/// Where the player should load stream `id` from (through the proxy).
#[tauri::command]
pub fn play_stream<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: u64,
) -> Result<PlaySource, String> {
    require_shell(&webview)?;
    let info = app.state::<Registry>().get(id).ok_or("stream is gone")?;
    let url = Url::parse(&info.url).map_err(|e| e.to_string())?;
    app.state::<Registry>().playing();
    Ok(PlaySource {
        src: crate::proxy::proxy_url(id, &url),
        kind: info.kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(r: &Registry, name: &str, offered: Option<&str>) -> Option<u64> {
        let url = Url::parse(&format!("https://cdn.example/{name}")).unwrap();
        let page = Url::parse("https://site.example/").unwrap();
        let kind = classify(url.as_str(), None).unwrap();
        let offered = offered.map(String::from);
        r.add(url, kind, page.clone(), page.into(), offered)
    }

    #[test]
    fn songs_apart_from_videos() {
        let r = Registry::default();
        let page = Url::parse("https://site.example/").unwrap();
        let url = |n: &str| Url::parse(&format!("https://cdn.example/{n}")).unwrap();
        let song = |title: &str, artist: &str| Song {
            title: title.into(),
            artist: artist.into(),
            ..Song::default()
        };
        let put = |n: &str, s: Song| r.add_song(url(n), page.clone(), page.to_string(), &s);
        assert!(put("one.mp3", song("", "")));
        assert!(put("two.mp3", song("Link text", "")));
        assert!(!put("two.mp3", song("", "")), "nothing new");
        assert!(put("two.mp3", song("Tune", "Band")));
        assert!(!put("two.mp3", song("Link text", "")), "worse details");
        let titles: Vec<_> = r.songs().into_iter().map(|s| s.song.title).collect();
        assert_eq!(titles, ["Tune", "one"]);
        assert!(r.videos().is_empty());
        // A stream's own pieces aren't songs, and songs never crowd out videos.
        let video = add(&r, "v.m3u8", None).unwrap();
        assert!(r.allow(video, &url("one.mp3")));
        assert_eq!(r.songs().len(), 1);
        for i in 0..300 {
            put(&format!("{i}.mp3"), song("", ""));
        }
        assert!(add(&r, "w.mp4", None).is_some());
        assert_eq!(r.videos().len(), 2);
    }

    #[test]
    fn going_back_finds_the_video_again() {
        let r = Registry::default();
        let first = add(&r, "2.m3u8", None).unwrap();
        assert_eq!(add(&r, "2.m3u8", None), None);
        r.clicking(true);
        // Late traffic of the episode just left.
        assert_eq!(add(&r, "2.m3u8", None), None);
        assert!(add(&r, "3.m3u8", None).is_some());
        r.clicking(true);
        assert!(add(&r, "2.m3u8", None).unwrap() > first);
        assert_eq!(add(&r, "3.m3u8", None), None);
        assert_eq!(r.videos().len(), 2);
    }

    #[test]
    fn times_belong_to_their_episode() {
        use anymeplayr_core::skip::SkipKind::Intro;
        let at = |start: f64| {
            vec![Skip {
                kind: Intro,
                start,
                end: start + 90.0,
            }]
        };
        let r = Registry::default();
        // Before or after the video: both are this episode's.
        assert!(r.set_skips(&at(10.0)));
        let first = add(&r, "1.m3u8", None).unwrap();
        assert_eq!(r.skips(first), at(10.0));
        assert!(!r.set_skips(&at(10.0)));
        r.playing();
        assert!(r.set_skips(&at(10.0)));
        assert!(r.set_skips(&at(20.0)));
        assert_eq!(r.skips(first), at(20.0));
        // The site moved on by itself, and says nothing about this one.
        r.playing();
        let second = add(&r, "2.m3u8", None).unwrap();
        assert_eq!(r.skips(second), []);
        r.set_skips(&at(30.0));
        assert_eq!(r.skips(second), at(30.0));
        // AnymePlayr opens another episode.
        r.clicking(true);
        assert_eq!(r.skips(second), []);
        r.set_skips(&at(40.0));
        r.clear();
        assert_eq!(r.skips(second), []);
        assert!(!r.set_skips(&[]));
    }

    #[test]
    fn listed_subtitles_come_after_used_ones() {
        let labels = |r: &Registry| -> Vec<_> {
            let list = r.subtitles();
            list.into_iter().map(|s| (s.label, s.offered)).collect()
        };
        let r = Registry::default();
        add(&r, "a.vtt", Some("fr"));
        let en = add(&r, "b.vtt", Some("English")).unwrap();
        add(&r, "c.vtt", None);
        let (c, fr, english) = (
            ("Subtitles".into(), false),
            "French".to_string(),
            "English".to_string(),
        );
        assert_eq!(
            labels(&r),
            [c.clone(), (fr.clone(), true), (english.clone(), true)]
        );
        // Only those in use are downloaded; one AnymePlayr shows is in use.
        assert_eq!(r.subtitle_files().len(), 1);
        r.subtitle_used(en);
        assert_eq!(labels(&r), [c, (english, false), (fr, true)]);
        assert_eq!(r.subtitle_files().len(), 2);
        // The site loads one it listed: the same entry, not a second one.
        assert!(add(&r, "a.vtt", None).is_some());
        assert_eq!(r.subtitle_files().len(), 3);
        // A second one without a name gets a number.
        add(&r, "d.vtt", None);
        let list = labels(&r);
        assert_eq!(list[0].0, "Subtitles");
        assert!(list.contains(&("Subtitles 2".into(), false)));
        r.clicking(true);
        assert!(r.subtitles().is_empty());
    }
}
