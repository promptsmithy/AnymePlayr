//! Downloads: saves videos AnymePlayr found (never DRM) to files, one episode at a
//! time with parallel pieces, and serves the finished ones to the player.
//! The planning is in `anymeplayr_core::download`.
//!
//! Each download has a small JSON record in the app data folder with its
//! pieces and how far it got, so it carries on after a pause or a restart.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anymeplayr_core::download::{self as plan, Piece, Track, TrackKind};
use anymeplayr_core::range::{parse_range, total_from_content_range};
use anymeplayr_core::song::Song;
use anymeplayr_core::stream::StreamKind;
use http::{HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, Webview};
use tokio::sync::Notify;
use url::Url;

use crate::fetcher::{Fetcher, Requester};
use crate::streams::{PlaySource, Registry, SubtitleInfo};
use crate::views::SHELL;

const FILE_PIECE: u64 = 4 * 1024 * 1024;
const MAX_SUBTITLE_FILES: usize = 8;
const TRIES: u32 = 5;

type Res<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Queued,
    Downloading,
    Paused,
    Failed,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SubtitleFile {
    label: String,
    url: String,
    referer: String,
    file: String,
}

/// One download, as saved on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    id: u64,
    key: String,
    show: String,
    number: Option<u32>,
    name: Option<String>,
    page_url: String,
    next_url: Option<String>,
    height: Option<u32>,
    hls: bool,
    referer: String,
    /// The page the site view showed, as AnymePlayr saw it (see `Requester::page`).
    #[serde(default)]
    site_page: Option<String>,
    /// The video's server gets cookies. iOS would pass them on when it's
    /// redirected to another server, so AnymePlayr downloads these itself.
    #[serde(default)]
    cookies: bool,
    /// Where the files are; `None` is the standard folder. That one is looked
    /// up each time: on iOS its path changes with every app update.
    root: Option<PathBuf>,
    /// Files relative to `root`, one per track.
    files: Vec<String>,
    tracks: Vec<Track>,
    subtitles: Vec<SubtitleFile>,
    status: Status,
    error: Option<String>,
    /// Unix seconds.
    added: u64,
    /// Can't be made an MP4: don't try again.
    #[serde(default)]
    keep_ts: bool,
    /// Where the intro and outro are.
    #[serde(default)]
    skips: Vec<anymeplayr_core::skip::Skip>,
    /// A song, not an episode.
    #[serde(default)]
    song: Option<Song>,
}

impl Item {
    fn requester(&self, referer: &str) -> Res<Requester> {
        Ok(Requester {
            frame: Url::parse(referer).map_err(|e| e.to_string())?,
            page: self.site_page.as_deref().and_then(|p| Url::parse(p).ok()),
        })
    }
    fn bytes(&self) -> u64 {
        self.tracks.iter().map(Track::bytes).sum()
    }
    fn all_files(&self) -> impl Iterator<Item = &String> {
        self.files
            .iter()
            .chain(self.subtitles.iter().map(|s| &s.file))
    }
}

/// What the shell sees.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    id: u64,
    /// The same for the same episode from any site.
    key: String,
    /// The same for all episodes of a show.
    folder: String,
    show: String,
    number: Option<u32>,
    name: Option<String>,
    page_url: String,
    next_url: Option<String>,
    height: Option<u32>,
    status: Status,
    error: Option<String>,
    /// 0–1.
    progress: f64,
    bytes: u64,
    added: u64,
    /// Finished, but its file was moved or deleted.
    missing: bool,
    song: Option<SongView>,
}

#[derive(Debug, Clone, Serialize)]
struct SongView {
    title: String,
    artist: String,
    album: String,
    /// Where the shell gets the saved cover.
    cover: Option<String>,
}

#[derive(Default)]
pub struct Downloads {
    items: Mutex<Vec<Item>>,
    /// The download running now.
    running: Mutex<Option<(u64, tauri::async_runtime::JoinHandle<Res<()>>)>>,
    /// Chosen in Settings (not on iOS).
    folder: Mutex<Option<PathBuf>>,
    wake: Notify,
    last_notice: Mutex<Option<Instant>>,
    /// Played since the app started: their files may be in use.
    opened: Mutex<HashSet<u64>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn standard_root<R: Runtime>(app: &AppHandle<R>) -> Res<PathBuf> {
    let path = app.path();
    // iOS: AnymePlayr's own folder, shown in the Files app.
    let dir = if cfg!(target_os = "ios") {
        path.document_dir()
    } else {
        path.video_dir()
            .or_else(|_| path.home_dir())
            .map(|d| d.join("AnymePlayr"))
    };
    dir.map_err(|e| e.to_string())
}

fn root_of<R: Runtime>(app: &AppHandle<R>, item: &Item) -> Res<PathBuf> {
    match &item.root {
        Some(r) => Ok(r.clone()),
        None => standard_root(app),
    }
}

fn part(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

fn records<R: Runtime>(app: &AppHandle<R>) -> Res<PathBuf> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("downloads");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// A song's cover, kept with the records: not between the user's own files.
fn cover_file<R: Runtime>(app: &AppHandle<R>, id: u64) -> Res<PathBuf> {
    Ok(records(app)?.join(format!("{id}.cover")))
}

fn save<R: Runtime>(app: &AppHandle<R>, item: &Item) {
    let write = || -> Res<()> {
        let file = records(app)?.join(format!("{}.json", item.id));
        let json = serde_json::to_vec(item).map_err(|e| e.to_string())?;
        let tmp = part(&file);
        fs::write(&tmp, json)
            .and_then(|()| fs::rename(&tmp, &file))
            .map_err(|e| e.to_string())
    };
    if let Err(e) = write() {
        log::error!("downloads: saving record {}: {e}", item.id);
    }
}

impl Downloads {
    fn get(&self, id: u64) -> Option<Item> {
        let items = self.items.lock().unwrap();
        items.iter().find(|i| i.id == id).cloned()
    }

    /// Change item `id`; returns the result, or `None` if it's gone.
    fn edit<T>(&self, id: u64, f: impl FnOnce(&mut Item) -> T) -> Option<T> {
        let mut items = self.items.lock().unwrap();
        items.iter_mut().find(|i| i.id == id).map(f)
    }

    fn stop(&self, id: u64) {
        let mut running = self.running.lock().unwrap();
        if let Some((_, task)) = running.take_if(|(r, _)| *r == id) {
            task.abort();
        }
    }
}

fn view<R: Runtime>(app: &AppHandle<R>, i: &Item) -> View {
    // Subtitle pieces are tiny: they'd make the video look further from done.
    let media = || i.tracks.iter().filter(|t| t.kind != TrackKind::Subtitles);
    let done: usize = media().map(|t| t.lens.len()).sum();
    let bytes = i.bytes();
    #[cfg(target_os = "ios")]
    let (done, bytes) = if i.status != Status::Done && by_system(i) {
        let (pieces, size) = system::arrived(i);
        (done + pieces, bytes + size)
    } else {
        (done, bytes)
    };
    let total: usize = media().map(|t| t.pieces.len()).sum();
    let missing = i.status == Status::Done
        && !root_of(app, i).is_ok_and(|r| i.files.iter().all(|f| r.join(f).is_file()));
    View {
        id: i.id,
        key: i.key.clone(),
        folder: plan::show_key(&i.show),
        show: i.show.clone(),
        number: i.number,
        name: i.name.clone(),
        page_url: i.page_url.clone(),
        next_url: i.next_url.clone(),
        height: i.height,
        status: i.status,
        error: i.error.clone(),
        progress: done as f64 / total.max(1) as f64,
        bytes,
        added: i.added,
        missing,
        song: i.song.as_ref().map(|s| SongView {
            title: s.title.clone(),
            artist: s.artist.clone(),
            album: s.album.clone(),
            cover: cover_file(app, i.id)
                .is_ok_and(|f| f.is_file())
                // `added`: another song may get this id later.
                .then(|| address(i.id, &format!("cover?{}", i.added))),
        }),
    }
}

fn views<R: Runtime>(app: &AppHandle<R>) -> Vec<View> {
    let items = app.state::<Downloads>().items.lock().unwrap().clone();
    items.iter().map(|i| view(app, i)).collect()
}

fn notify<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.emit_to(SHELL, "downloads", views(app));
}

/// `notify` for progress: at most twice a second.
fn notify_progress<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<Downloads>();
    let due = {
        let mut last = state.last_notice.lock().unwrap();
        let due = last.is_none_or(|t| t.elapsed() > Duration::from_millis(500));
        if due {
            *last = Some(Instant::now());
        }
        due
    };
    if due {
        notify(app);
    }
}

/// Load the records and start the worker.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<Downloads>();
    match records(app).and_then(|d| fs::read_dir(d).map_err(|e| e.to_string())) {
        Ok(dir) => {
            let mut items: Vec<Item> = dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .filter_map(|p| {
                    let item = fs::read(&p)
                        .map_err(|e| e.to_string())
                        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()));
                    item.inspect_err(|e| log::error!("downloads: {}: {e}", p.display()))
                        .ok()
                })
                .collect();
            items.sort_by_key(|i| i.id);
            for i in &mut items {
                // The rules for "the same episode" may have changed since.
                i.key = match &i.song {
                    Some(s) => s.key(),
                    None => plan::episode_key(&i.show, i.number, i.name.as_deref()),
                };
                if i.status == Status::Downloading {
                    i.status = Status::Queued; // the app was closed meanwhile
                }
            }
            *state.items.lock().unwrap() = items;
        }
        Err(e) => log::error!("downloads: {e}"),
    }
    #[cfg(target_os = "ios")]
    if let Ok(root) = standard_root(app) {
        // Videos can be downloaded again: don't fill the iCloud backup.
        crate::platform::ios::exclude_from_backup(&root);
    }
    let app = app.clone();
    #[cfg(target_os = "ios")]
    system::hook();
    tauri::async_runtime::spawn(async move {
        #[cfg(target_os = "ios")]
        system::start(&app).await;
        convert_old(&app).await;
        loop {
            let state = app.state::<Downloads>();
            let next = {
                let items = state.items.lock().unwrap();
                items
                    .iter()
                    .find(|i| i.status == Status::Queued)
                    .map(|i| i.id)
            };
            let Some(id) = next else {
                keep_awake(&app, false);
                #[cfg(target_os = "ios")]
                system::release(&app);
                state.wake.notified().await;
                continue;
            };
            keep_awake(&app, state.get(id).is_some_and(|i| !by_system(&i)));
            run(&app, id).await;
        }
    });
}

/// iOS downloads this one, also while AnymePlayr isn't open. It only takes https
/// addresses; others, and the ones that need cookies, are downloaded by AnymePlayr itself.
fn by_system(item: &Item) -> bool {
    let pieces = || item.tracks.iter().flat_map(|t| &t.pieces);
    cfg!(target_os = "ios") && !item.cookies && pieces().all(|p| p.url.starts_with("https:"))
}

/// iOS stops an app's own downloads soon after the screen locks, so keep the
/// screen from locking by itself while one is running.
fn keep_awake<R: Runtime>(app: &AppHandle<R>, on: bool) {
    #[cfg(target_os = "ios")]
    let _ = app.run_on_main_thread(move || crate::platform::ios::keep_awake(on));
    #[cfg(not(target_os = "ios"))]
    let _ = (app, on);
}

/// Run one download to its end, or until it's paused or removed.
async fn run<R: Runtime>(app: &AppHandle<R>, id: u64) {
    let state = app.state::<Downloads>();
    let (tx, rx) = tokio::sync::oneshot::channel::<Res<()>>();
    {
        let mut running = state.running.lock().unwrap();
        // Paused or removed since it was picked?
        let go = state.edit(id, |i| {
            let go = i.status == Status::Queued;
            if go {
                i.status = Status::Downloading;
                i.error = None;
            }
            go
        });
        if go != Some(true) {
            return;
        }
        let app = app.clone();
        let task = tauri::async_runtime::spawn(async move {
            let result = transfer(&app, id).await;
            let _ = tx.send(result);
            Ok(())
        });
        *running = Some((id, task));
    }
    notify(app);
    // An aborted task drops `tx`: its status was already set by the command.
    let Ok(result) = rx.await else { return };
    state.running.lock().unwrap().take_if(|(r, _)| *r == id);
    let result = match result {
        Ok(()) => {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || finish(&app, id))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        }
        e => e,
    };
    if let Err(e) = result {
        log::warn!("download {id} failed: {e}");
        state.edit(id, |i| {
            i.status = Status::Failed;
            i.error = Some(e);
        });
    }
    if let Some(item) = state.get(id) {
        save(app, &item);
    }
    notify(app);
}

/// Background fetches that stop when dropped (a paused download).
struct Window(VecDeque<tauri::async_runtime::JoinHandle<Res<Vec<u8>>>>);
impl Drop for Window {
    fn drop(&mut self) {
        self.0.iter().for_each(|h| h.abort());
    }
}

fn disk(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "There's no space left on this device.".into(),
        _ => format!("The file couldn't be saved: {e}"),
    }
}

async fn transfer<R: Runtime>(app: &AppHandle<R>, id: u64) -> Res<()> {
    let state = app.state::<Downloads>();
    let fetcher = app.state::<Arc<Fetcher>>().inner().clone();
    let item = state.get(id).ok_or("gone")?;
    let root = root_of(app, &item)?;
    let referer = item.requester(&item.referer)?;
    crate::cookies::keep_fresh(app).await;

    for file in item.all_files() {
        if let Some(dir) = root.join(file).parent() {
            fs::create_dir_all(dir).map_err(disk)?;
        }
    }
    for s in &item.subtitles {
        let file = root.join(&s.file);
        if file.is_file() {
            continue;
        }
        // A video without its subtitles is still worth having.
        let saved = match item.requester(&s.referer) {
            Ok(from) => save_subtitle(&fetcher, s, &from, &file).await,
            Err(e) => Err(e),
        };
        if let Err(e) = saved {
            log::warn!("download {id}: subtitles {}: {e}", s.label);
        }
    }

    if let Some(cover) = item.song.as_ref().and_then(|s| s.cover.as_ref()) {
        let to = cover_file(app, id)?;
        if !to.is_file()
            && let Err(e) = save_cover(&fetcher, cover, &referer, &to).await
        {
            log::info!("download {id}: no cover: {e}"); // fine without
        }
    }

    let keys = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let by_system = by_system(&item);
    #[cfg(target_os = "ios")]
    if by_system {
        system::enqueue(app, &item);
    }
    let mut saved = Instant::now();
    for (t, track) in item.tracks.iter().enumerate() {
        let path = part(&root.join(&item.files[t]));
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(disk)?;
        let mut first = track.lens.len();
        let have = track.bytes();
        if file.metadata().map_err(disk)?.len() < have {
            first = 0; // the unfinished file is gone: start over
            state.edit(id, |i| i.tracks[t].lens.clear());
            file.set_len(0).map_err(disk)?;
        } else {
            // Drop what was written after the last save.
            file.set_len(have).map_err(disk)?;
            if first > 0 {
                log::info!(
                    "download {id}: track {t} continues at piece {first}/{}, {have} bytes",
                    track.pieces.len()
                );
            }
        }

        if let [only] = track.pieces.as_slice()
            && !item.hls
            && only.range.is_none()
            && !by_system
        {
            if first == 0 {
                let len = stream_file(&fetcher, only, &referer, &mut file).await?;
                state.edit(id, |i| i.tracks[t].lens.push(len));
            }
            continue;
        }

        let mut waiting = track.pieces[first..].iter();
        let mut window = Window(VecDeque::new());
        for n in first.. {
            while !by_system && window.0.len() < fetcher.settings().connections {
                let Some(piece) = waiting.next().cloned() else {
                    break;
                };
                let (fetcher, referer, keys) = (fetcher.clone(), referer.clone(), keys.clone());
                window.0.push_back(tauri::async_runtime::spawn(async move {
                    fetch_piece(&fetcher, &piece, &referer, &keys).await
                }));
            }
            let len = if by_system {
                if n >= track.pieces.len() {
                    break;
                }
                #[cfg(target_os = "ios")]
                {
                    system::append(app, &item, t, n, &referer, &keys, &mut file).await?
                }
                #[cfg(not(target_os = "ios"))]
                {
                    unreachable!()
                }
            } else {
                let Some(next) = window.0.front_mut() else {
                    break;
                };
                let data = next.await.map_err(|e| e.to_string())??;
                window.0.pop_front();
                file.write_all(&data).map_err(disk)?;
                data.len() as u64
            };
            state
                .edit(id, |i| i.tracks[t].lens.push(len))
                .ok_or("gone")?;
            #[cfg(target_os = "ios")]
            if by_system {
                system::used(&item, t, n);
            }
            if saved.elapsed() > Duration::from_secs(1) {
                saved = Instant::now();
                if let Some(item) = state.get(id) {
                    save(app, &item);
                }
            }
            notify_progress(app);
        }
        file.sync_all().map_err(disk)?;
    }
    Ok(())
}

async fn save_subtitle(
    fetcher: &Fetcher,
    s: &SubtitleFile,
    referer: &Requester,
    file: &Path,
) -> Res<()> {
    let url = Url::parse(&s.url).map_err(|e| e.to_string())?;
    let f = fetcher.get_uncached(&url, None, referer).await?;
    if !(200..300).contains(&f.status) {
        return Err(format!("HTTP {}", f.status));
    }
    let styled = file.extension().is_some_and(|e| e == "ass");
    let (_, body) =
        crate::proxy::subtitle_body(&f.body, styled).ok_or("unknown subtitle format")?;
    fs::write(file, body).map_err(disk)
}

const MAX_COVER: usize = 5 * 1024 * 1024;

async fn save_cover(fetcher: &Fetcher, url: &str, referer: &Requester, file: &Path) -> Res<()> {
    let url = Url::parse(url).map_err(|e| e.to_string())?;
    let mut resp = fetcher.request(&url, None, referer).await?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut data = Vec::new();
    while let Some(c) = resp.chunk().await.map_err(|e| e.to_string())? {
        data.extend_from_slice(&c);
        if data.len() > MAX_COVER {
            return Err("too big".into());
        }
    }
    anymeplayr_core::song::picture(&data).ok_or("not a picture")?;
    fs::write(file, data).map_err(disk)
}

/// Turn an HTTP status into words the user can act on.
fn refused(status: u16) -> String {
    match status {
        401 | 403 | 404 | 410 => {
            "The site's link has expired. Open the episode again and press Download to continue."
                .into()
        }
        _ => format!("The video server answered with an error ({status})."),
    }
}

type Keys = tokio::sync::Mutex<HashMap<String, Vec<u8>>>;

async fn fetch_piece(
    fetcher: &Fetcher,
    p: &Piece,
    referer: &Requester,
    keys: &Keys,
) -> Res<Vec<u8>> {
    let url = Url::parse(&p.url).map_err(|e| e.to_string())?;
    let data = with_retries(|| async {
        // Already buffered by the player?
        if let Some(f) = fetcher.cached(&url, p.range) {
            return Ok(f.body.to_vec());
        }
        let header = p
            .range
            .and_then(|(a, b)| HeaderValue::from_str(&format!("bytes={a}-{b}")).ok());
        let f = fetcher
            .get_uncached(&url, header, referer)
            .await
            .map_err(|e| (true, e))?;
        if !(200..300).contains(&f.status) {
            return Err((f.status >= 500 || f.status == 429, refused(f.status)));
        }
        if let Some((a, b)) = p.range
            && f.body.len() as u64 != b - a + 1
        {
            return Err((true, "The video server sent the wrong part.".into()));
        }
        Ok(f.body.to_vec())
    })
    .await?;
    decrypted(fetcher, p, data, referer, keys).await
}

/// `data` without its encryption, if it has any.
async fn decrypted(
    fetcher: &Fetcher,
    p: &Piece,
    data: Vec<u8>,
    referer: &Requester,
    keys: &Keys,
) -> Res<Vec<u8>> {
    let Some(key) = &p.key else {
        return Ok(data);
    };
    let secret = {
        let mut keys = keys.lock().await;
        match keys.get(&key.url) {
            Some(k) => k.clone(),
            None => {
                let url = Url::parse(&key.url).map_err(|e| e.to_string())?;
                let k = with_retries(|| async {
                    let f = fetcher
                        .get_uncached(&url, None, referer)
                        .await
                        .map_err(|e| (true, e))?;
                    if (200..300).contains(&f.status) {
                        Ok(f.body.to_vec())
                    } else {
                        Err((f.status >= 500, refused(f.status)))
                    }
                })
                .await?;
                keys.insert(key.url.clone(), k.clone());
                k
            }
        }
    };
    plan::decrypt(data, &secret, &key.iv)
}

/// Pieces downloaded by iOS (`platform::ios_downloads`).
#[cfg(target_os = "ios")]
mod system {
    use super::*;
    use crate::platform::ios_downloads as ios;

    /// Pieces of one download; `added` tells it from an earlier one with the
    /// same id.
    fn prefix(item: &Item) -> String {
        format!("{}-{}-", item.id, item.added)
    }
    fn key(item: &Item, track: usize, piece: usize) -> String {
        format!("{}{track}-{piece}", prefix(item))
    }

    pub fn hook() {
        ios::hook_app_delegate();
    }

    pub async fn start<R: Runtime>(app: &AppHandle<R>) {
        let Ok(dir) = records(app).map(|d| d.join("pieces")) else {
            return;
        };
        let connections = app.state::<Arc<Fetcher>>().settings().connections;
        let woken = app.clone();
        ios::start(dir, connections, move || {
            // Give the pieces time to be joined, then let iOS suspend AnymePlayr.
            let app = woken.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(20)).await;
                release(&app);
            });
        })
        .await;
        let open: Vec<Item> = {
            let items = app.state::<Downloads>().items.lock().unwrap().clone();
            let open = |i: &Item| !matches!(i.status, Status::Done);
            items.into_iter().filter(open).collect()
        };
        let prefixes: Vec<String> = open.iter().map(prefix).collect();
        ios::stop(move |k| prefixes.iter().any(|p| k.starts_with(p)), true);
        for item in open.iter().filter(|i| i.status == Status::Queued) {
            if by_system(item) {
                enqueue(app, item);
            }
        }
    }

    pub fn release<R: Runtime>(app: &AppHandle<R>) {
        let _ = app.run_on_main_thread(ios::release_app);
    }

    fn job(item: &Item, track: usize, n: usize) -> Option<ios::Job> {
        let piece = &item.tracks[track].pieces[n];
        let url = Url::parse(&piece.url).ok()?;
        let from = item.requester(&item.referer).ok()?;
        let (referer, origin) = anymeplayr_core::referrer::headers_for(&from.frame, &url);
        let mut headers = vec![("User-Agent", crate::proxy::USER_AGENT.to_owned())];
        headers.extend(referer.map(|r| ("Referer", r)));
        headers.extend(origin.map(|o| ("Origin", o)));
        headers.extend(
            piece
                .range
                .map(|(a, b)| ("Range", format!("bytes={a}-{b}"))),
        );
        Some(ios::Job {
            key: key(item, track, n),
            url: url.into(),
            headers,
        })
    }

    /// Hand all missing pieces to iOS now: what it gets while AnymePlayr is open
    /// isn't put off to "a better moment".
    pub fn enqueue<R: Runtime>(app: &AppHandle<R>, item: &Item) {
        let fetcher = app.state::<Arc<Fetcher>>();
        let mut jobs = Vec::new();
        for (t, track) in item.tracks.iter().enumerate() {
            for (n, piece) in track.pieces.iter().enumerate().skip(track.lens.len()) {
                let Some(job) = job(item, t, n) else { continue };
                // Already buffered by the player?
                if let (Ok(url), Some(file)) = (Url::parse(&piece.url), ios::file(&job.key))
                    && let Some(f) = fetcher.cached(&url, piece.range)
                    && !file.exists()
                    && !ios::has(&job.key)
                    && fs::write(part(&file), &f.body)
                        .and_then(|()| fs::rename(part(&file), &file))
                        .is_ok()
                {
                    continue;
                }
                jobs.push(job);
            }
        }
        ios::add(jobs);
    }

    pub fn pause(item: &Item) {
        let p = prefix(item);
        ios::stop(move |k| !k.starts_with(&p), false);
    }

    /// Drop everything of download `id`, except the one `added` then.
    pub fn forget(id: u64, added: Option<u64>) {
        let all = format!("{id}-");
        let keep = added.map(|a| format!("{id}-{a}-"));
        ios::stop(
            move |k| !k.starts_with(&all) || keep.as_ref().is_some_and(|p| k.starts_with(p)),
            true,
        );
    }

    /// Wait for a piece and add it to the end of `file`. Returns its size.
    pub async fn append<R: Runtime>(
        app: &AppHandle<R>,
        item: &Item,
        track: usize,
        n: usize,
        referer: &Requester,
        keys: &Keys,
        file: &mut File,
    ) -> Res<u64> {
        let piece = &item.tracks[track].pieces[n];
        let key = key(item, track, n);
        let path = ios::file(&key).ok_or("iOS's downloads aren't ready")?;
        let mut tries = 0;
        let mut wait = Duration::from_secs(1);
        loop {
            let size = fs::metadata(&path).ok().map(|m| m.len());
            let right = |size| piece.range.is_none_or(|(a, b)| size == b - a + 1);
            let failure = match size {
                Some(size) if right(size) => break,
                Some(_) => {
                    let _ = fs::remove_file(&path);
                    Some((true, "The video server sent the wrong part.".to_owned()))
                }
                None => ios::take_failure(&key).map(|f| match f.status {
                    0 => (true, f.reason),
                    s => (s >= 500 || s == 429, refused(s)),
                }),
            };
            if let Some((again, e)) = failure {
                tries += 1;
                if !again || tries >= TRIES {
                    return Err(e);
                }
                log::info!("download piece {key}, try {tries}: {e}");
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            if !ios::has(&key) && !path.is_file() {
                ios::add(job(item, track, n).into_iter().collect());
            }
            ios::changed().await;
            notify_progress(app); // later pieces may have arrived
        }
        if piece.key.is_some() {
            let data = fs::read(&path).map_err(disk)?;
            let fetcher = app.state::<Arc<Fetcher>>();
            let data = decrypted(&fetcher, piece, data, referer, keys).await?;
            file.write_all(&data).map_err(disk)?;
            return Ok(data.len() as u64);
        }
        let mut from = File::open(&path).map_err(disk)?;
        std::io::copy(&mut from, file).map_err(disk)
    }

    /// Pieces that are here but not in the video yet, and their size. They
    /// arrive in any order, so without them the progress would stand still
    /// and jump.
    pub fn arrived(item: &Item) -> (usize, u64) {
        let media = item.tracks.iter().enumerate();
        media
            .filter(|(_, t)| t.kind != TrackKind::Subtitles)
            .flat_map(|(t, track)| (track.lens.len()..track.pieces.len()).map(move |n| (t, n)))
            .filter_map(|(t, n)| fs::metadata(ios::file(&key(item, t, n))?).ok())
            .fold((0, 0), |(n, size), m| (n + 1, size + m.len()))
    }

    /// The piece is in the video now.
    pub fn used(item: &Item, track: usize, n: usize) {
        if let Some(path) = ios::file(&key(item, track, n)) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Try again after errors marked `true` (the connection dropped, the server
/// is busy), waiting longer each time.
async fn with_retries<T, F>(mut f: impl FnMut() -> F) -> Res<T>
where
    F: Future<Output = Result<T, (bool, String)>>,
{
    let mut wait = Duration::from_secs(1);
    for n in 1.. {
        match f().await {
            Ok(v) => return Ok(v),
            Err((again, e)) if !again || n == TRIES => return Err(e),
            Err((_, e)) => log::info!("download piece, try {n}: {e}"),
        }
        tokio::time::sleep(wait).await;
        wait *= 2;
    }
    unreachable!()
}

/// A single file from a server that can't send parts: straight to disk.
async fn stream_file(
    fetcher: &Fetcher,
    p: &Piece,
    referer: &Requester,
    file: &mut File,
) -> Res<u64> {
    let url = Url::parse(&p.url).map_err(|e| e.to_string())?;
    let mut resp = fetcher.request(&url, None, referer).await?;
    if !resp.status().is_success() {
        return Err(refused(resp.status().as_u16()));
    }
    let mut len = 0;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        file.write_all(&chunk).map_err(disk)?;
        len += chunk.len() as u64;
    }
    Ok(len)
}

/// Give the finished files their names and retire an older copy.
fn finish<R: Runtime>(app: &AppHandle<R>, id: u64) -> Res<()> {
    let state = app.state::<Downloads>();
    let item = state.get(id).ok_or("gone")?;
    let root = root_of(app, &item)?;
    for f in &item.files {
        let file = root.join(f);
        let from = part(&file);
        // Already renamed if an earlier try stopped half-way.
        if from.exists() {
            fs::rename(from, file).map_err(disk)?;
        }
    }
    let item = match to_mp4(&root, &item) {
        Some(Ok(new)) => new,
        Some(Err(e)) => {
            log::info!("download {id} stays as it is: {e}");
            Item {
                keep_ts: true,
                ..item
            }
        }
        None => item,
    };
    if state.get(id).is_none() {
        delete_files(app, &item, &[]); // removed meanwhile
        return Err("gone".into());
    }
    let kept: Vec<PathBuf> = item.all_files().map(|f| root.join(f)).collect();
    let old: Vec<Item> = {
        let mut items = state.items.lock().unwrap();
        let old = items
            .extract_if(.., |i| i.key == item.key && i.id != id)
            .collect();
        if let Some(i) = items.iter_mut().find(|i| i.id == id) {
            *i = Item {
                status: Status::Done,
                error: None,
                ..item.clone()
            };
        }
        old
    };
    for o in &old {
        delete_files(app, o, &kept);
    }
    log::info!("download {id} finished: {} bytes", item.bytes());
    Ok(())
}

/// Make a finished MPEG-TS download an MP4, which other apps can play too.
/// `None` if it's something else. The original is deleted only when the MP4 is
/// complete; on an error it stays.
fn to_mp4(root: &Path, item: &Item) -> Option<Res<Item>> {
    let mut media = item
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind != TrackKind::Subtitles);
    let (Some((n, video)), None) = (media.next(), media.next()) else {
        return None; // separate sound
    };
    if !item.hls || item.keep_ts || video.ext != "ts" {
        return None;
    }
    let name = item.files[n].strip_suffix(".ts")?;
    Some(convert(root, item, n, name))
}

fn convert(root: &Path, item: &Item, n: usize, name: &str) -> Res<Item> {
    let started = Instant::now();
    let source = root.join(&item.files[n]);
    let target = format!("{name}.mp4");
    let unfinished = part(&root.join(&target));
    let work = || -> Res<_> {
        let input = File::open(&source).map_err(disk)?;
        let output = File::create(&unfinished).map_err(disk)?;
        let info = anymeplayr_core::remux::ts_to_mp4(input, &output)?;
        output.sync_all().map_err(disk)?;
        // As long as the site said? Else something was left out.
        let expected: f64 = item.tracks[n].pieces.iter().map(|p| p.duration).sum();
        let off = (info.duration - expected).abs();
        if expected > 0.0 && off > (expected * 0.02).max(5.0) {
            return Err(format!(
                "it became {:.0} s long, not {expected:.0} s",
                info.duration
            ));
        }
        Ok(info)
    };
    let info = work().inspect_err(|_| {
        let _ = fs::remove_file(&unfinished);
    })?;

    // Subtitles from inside the stream become files next to the video.
    let mut subtitles = item.subtitles.clone();
    for (t, track) in item.tracks.iter().enumerate() {
        if track.kind != TrackKind::Subtitles {
            continue;
        }
        let data = fs::read(root.join(&item.files[t])).map_err(disk)?;
        let mut rest = data.as_slice();
        let pieces: Vec<_> = track
            .lens
            .iter()
            .map(|&len| {
                let (piece, after) = rest.split_at(rest.len().min(len as usize));
                rest = after;
                String::from_utf8_lossy(piece)
            })
            .collect();
        let vtt = anymeplayr_core::subtitle::join_vtt(pieces.iter().map(|p| &**p), info.start);
        let label = if track.name.is_empty() {
            &track.language
        } else {
            &track.name
        };
        let file = format!(
            "{name}.sub{}.{}.vtt",
            subtitles.len() + 1,
            plan::safe_name(label)
        );
        fs::write(root.join(&file), vtt).map_err(disk)?;
        subtitles.push(SubtitleFile {
            label: label.clone(),
            url: String::new(),
            referer: String::new(),
            file,
        });
    }

    fs::rename(&unfinished, root.join(&target)).map_err(disk)?;
    for f in &item.files {
        let _ = fs::remove_file(root.join(f));
    }
    log::info!(
        "download {} is an MP4 now: {} bytes, {:?}",
        item.id,
        info.bytes,
        started.elapsed()
    );
    let mut whole = item.tracks[n].pieces[0].clone();
    (whole.range, whole.key, whole.duration) = (None, None, info.duration);
    let mut track = Track::new(TrackKind::Video, "", "", vec![whole]);
    track.ext = "mp4".into();
    track.lens = vec![info.bytes];
    Ok(Item {
        hls: false,
        files: vec![target],
        tracks: vec![track],
        subtitles,
        ..item.clone()
    })
}

/// Convert what older versions of AnymePlayr downloaded.
async fn convert_old<R: Runtime>(app: &AppHandle<R>) {
    let done: Vec<Item> = {
        let items = app.state::<Downloads>().items.lock().unwrap().clone();
        items
            .into_iter()
            .filter(|i| i.status == Status::Done)
            .collect()
    };
    for item in done {
        let app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Downloads>();
            let Ok(root) = root_of(&app, &item) else {
                return;
            };
            // Nothing may start to play the old file meanwhile.
            let opened = state.opened.lock().unwrap();
            if opened.contains(&item.id)
                || !item.files.iter().all(|f| root.join(f).is_file())
                || state.get(item.id).is_none()
            {
                return;
            }
            let new = match to_mp4(&root, &item) {
                None => return,
                Some(Ok(new)) => new,
                Some(Err(e)) => {
                    log::info!("download {} stays as it is: {e}", item.id);
                    Item {
                        keep_ts: true,
                        ..item
                    }
                }
            };
            state.edit(new.id, |i| *i = new.clone());
            drop(opened);
            save(&app, &new);
            notify(&app);
        })
        .await;
    }
}

/// Delete an item's files and record, except the files in `keep`.
fn delete_files<R: Runtime>(app: &AppHandle<R>, item: &Item, keep: &[PathBuf]) {
    if let Ok(root) = root_of(app, item) {
        for f in item.all_files() {
            let file = root.join(f);
            for path in [part(&file), file] {
                if !keep.contains(&path) {
                    let _ = fs::remove_file(path);
                }
            }
        }
        // The show's folder, if that was its last file.
        if let Some(dir) = item.files.first().and_then(|f| Path::new(f).parent())
            && dir != Path::new("")
        {
            let _ = fs::remove_dir(root.join(dir));
        }
    }
    if let Ok(dir) = records(app) {
        let _ = fs::remove_file(dir.join(format!("{}.json", item.id)));
        let _ = fs::remove_file(dir.join(format!("{}.cover", item.id)));
    }
}

// ── Commands (shell only) ──────────────────────────────────────────────────

fn require_shell<R: Runtime>(webview: &Webview<R>) -> Res<()> {
    (webview.label() == SHELL)
        .then_some(())
        .ok_or_else(|| "not allowed".into())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// The stream to save.
    stream: u64,
    show: String,
    number: Option<u32>,
    name: Option<String>,
    page_url: String,
    next_url: Option<String>,
    /// Wanted quality; the best one if missing.
    height: Option<u32>,
    /// Download again even if it's already there.
    replace: bool,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Started {
    Started {
        item: View,
    },
    /// Already downloaded, or on its way.
    Exists {
        item: View,
    },
}

struct Plan {
    height: Option<u32>,
    tracks: Vec<Track>,
}

async fn fetch_playlist(fetcher: &Fetcher, url: &str, referer: &Requester) -> Res<(String, Url)> {
    let url = Url::parse(url).map_err(|e| e.to_string())?;
    let f = fetcher.get_uncached(&url, None, referer).await?;
    if !(200..300).contains(&f.status) {
        return Err(refused(f.status));
    }
    if !anymeplayr_core::playlist::is_hls(&f.body) {
        return Err("The video's playlist couldn't be read.".into());
    }
    Ok((String::from_utf8_lossy(&f.body).into_owned(), f.final_url))
}

async fn make_plan(
    fetcher: &Fetcher,
    url: &Url,
    kind: StreamKind,
    referer: &Requester,
    height: Option<u32>,
) -> Res<Plan> {
    match kind {
        StreamKind::Hls => {
            let (body, base) = fetch_playlist(fetcher, url.as_str(), referer).await?;
            let Some(choice) = plan::choose(&body, &base, height) else {
                let pieces = plan::media_pieces(&body, &base)?;
                return Ok(Plan {
                    height,
                    tracks: vec![Track::new(TrackKind::Video, "", "", pieces)],
                });
            };
            let choice = choice?;
            let mut tracks = Vec::new();
            for r in &choice.renditions {
                let track = async {
                    let (body, base) = fetch_playlist(fetcher, &r.url, referer).await?;
                    let pieces = plan::media_pieces(&body, &base)?;
                    Ok::<_, String>(Track::new(r.kind, &r.name, &r.language, pieces))
                };
                match track.await {
                    Ok(t) => tracks.push(t),
                    Err(e) if r.kind == TrackKind::Subtitles => {
                        log::warn!("download: subtitles {}: {e}", r.name)
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(Plan {
                height: choice.height.or(height),
                tracks,
            })
        }
        StreamKind::Progressive | StreamKind::Audio => {
            // Ask for one byte, to learn the size and whether parts work.
            let resp = fetcher
                .request(url, Some(HeaderValue::from_static("bytes=0-0")), referer)
                .await?;
            let status = resp.status().as_u16();
            if !(200..300).contains(&status) {
                return Err(refused(status));
            }
            let is_text = resp
                .headers()
                .get(http::header::CONTENT_TYPE)
                .is_some_and(|c| c.as_bytes().starts_with(b"text/"));
            if kind == StreamKind::Audio && is_text {
                return Err("The site sent a web page instead of the audio file.".into());
            }
            let total = resp
                .headers()
                .get(http::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(total_from_content_range)
                .filter(|n| status == 206 && *n > 0);
            let pieces = match total {
                Some(n) => plan::file_pieces(url, n, FILE_PIECE),
                None => {
                    let mut p = plan::file_pieces(url, 1, 1);
                    p[0].range = None;
                    p
                }
            };
            if kind == StreamKind::Audio {
                let mut track = Track::new(TrackKind::Audio, "", "", pieces);
                track.ext = anymeplayr_core::song::extension(url)
                    .unwrap_or("mp3")
                    .into();
                return Ok(Plan {
                    height: None,
                    tracks: vec![track],
                });
            }
            let mut track = Track::new(TrackKind::Video, "", "", pieces);
            let ext = url.path().rsplit('.').next().unwrap_or("");
            track.ext = ["mp4", "webm", "m4v", "mov"]
                .into_iter()
                .find(|e| ext.eq_ignore_ascii_case(e))
                .unwrap_or("mp4")
                .into();
            Ok(Plan {
                height,
                tracks: vec![track],
            })
        }
        _ => Err("AnymePlayr can't download this kind of video yet.".into()),
    }
}

/// What `View::key` would be for this episode, to look it up in the list.
#[tauri::command]
pub fn download_key<R: Runtime>(
    webview: Webview<R>,
    show: String,
    number: Option<u32>,
    name: Option<String>,
) -> Res<String> {
    require_shell(&webview)?;
    Ok(plan::episode_key(&show, number, name.as_deref()))
}

/// Download a video, unless that episode is already there.
#[tauri::command]
pub async fn download_start<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    request: Request,
) -> Res<Started> {
    require_shell(&webview)?;
    let state = app.state::<Downloads>();
    let short = |s: &str| s.trim().chars().take(200).collect::<String>();
    let name = request.name.as_deref().map(short).filter(|n| !n.is_empty());
    let show = match short(&request.show) {
        s if s.is_empty() => "Videos".to_owned(),
        s => s,
    };
    // One folder per show: use the name it already has here, however this
    // site writes it.
    let folder_key = plan::show_key(&show);
    let show = {
        let items = state.items.lock().unwrap();
        let known = items.iter().find(|i| plan::show_key(&i.show) == folder_key);
        known.map_or(show, |i| i.show.clone())
    };
    let key = plan::episode_key(&show, request.number, name.as_deref());

    let twin = |state: &Downloads| {
        let items = state.items.lock().unwrap();
        items.iter().rev().find(|i| i.key == key).cloned()
    };
    let old = twin(&state);
    if let Some(old) = &old {
        let v = view(&app, old);
        let busy = matches!(old.status, Status::Queued | Status::Downloading);
        if busy || (old.status == Status::Done && !v.missing && !request.replace) {
            return Ok(Started::Exists { item: v });
        }
    }

    let registry = app.state::<Registry>();
    let (url, kind, referer) = registry
        .source(request.stream)
        .ok_or("This video isn't open any more. Open the page again.")?;
    let fetcher = app.state::<Arc<Fetcher>>().inner().clone();
    crate::cookies::keep_fresh(&app).await;
    let mut plan = make_plan(&fetcher, &url, kind, &referer, request.height).await?;
    // iOS fetches the pieces itself, so check the site's playlist here.
    let public =
        |u: &str| Url::parse(u).is_ok_and(|u| anymeplayr_core::netguard::is_public_http(&u));
    let cookies = gets_cookies(&fetcher, &plan, &referer);
    let mut pieces = plan.tracks.iter().flat_map(|t| &t.pieces);
    if !pieces.all(|p| public(&p.url) && p.key.as_ref().is_none_or(|k| public(&k.url))) {
        return Err("This video's playlist isn't safe to download.".into());
    }

    let hls = kind == StreamKind::Hls;
    let (folder, stem) = plan::file_names(&show, request.number, name.as_deref());
    let files: Vec<String> = plan
        .tracks
        .iter()
        .enumerate()
        .map(|(n, t)| match n {
            0 => format!("{folder}/{stem}.{}", t.ext),
            _ => format!("{folder}/{stem}.{n}.{}", t.ext),
        })
        .collect();
    let subtitles = registry
        .subtitle_files()
        .into_iter()
        .take(MAX_SUBTITLE_FILES)
        .enumerate()
        .map(|(n, (label, url, referer))| SubtitleFile {
            file: format!(
                "{folder}/{stem}.sub{}.{}.{}",
                n + 1,
                plan::safe_name(&label),
                // Keep the styling these may have.
                match url.path().to_ascii_lowercase() {
                    p if p.ends_with(".ass") || p.ends_with(".ssa") => "ass",
                    _ => "vtt",
                }
            ),
            label,
            url: url.into(),
            referer: referer.frame.into(),
        })
        .collect();

    // Someone may have pressed twice while the playlist was loading.
    if let Some(i) = twin(&state)
        && matches!(i.status, Status::Queued | Status::Downloading)
    {
        return Ok(Started::Exists {
            item: view(&app, &i),
        });
    }

    let root = state.folder.lock().unwrap().clone();
    // An unfinished one: carry on if it's the same video, else start over.
    let unfinished = old.filter(|i| matches!(i.status, Status::Paused | Status::Failed));
    let mut root_kept = root;
    if let Some(old) = &unfinished {
        let same = old.hls == hls
            && old.height == plan.height
            && old.files == files
            && old.tracks.len() == plan.tracks.len()
            && plan
                .tracks
                .iter_mut()
                .zip(&old.tracks)
                .all(|(new, old)| new.continue_from(old));
        if same {
            root_kept = old.root.clone();
        } else {
            plan.tracks.iter_mut().for_each(|t| t.lens.clear());
            delete_files(&app, old, &[]);
        }
        state.items.lock().unwrap().retain(|i| i.id != old.id);
    }
    let item = {
        let mut items = state.items.lock().unwrap();
        let id = match &unfinished {
            Some(old) => old.id,
            None => items.iter().map(|i| i.id).max().unwrap_or(0) + 1,
        };
        let item = Item {
            id,
            key,
            show,
            number: request.number,
            name,
            page_url: request.page_url,
            next_url: request.next_url,
            height: plan.height,
            hls,
            cookies,
            site_page: referer.page.map(String::from),
            referer: referer.frame.into(),
            root: root_kept,
            files,
            tracks: plan.tracks,
            subtitles,
            status: Status::Queued,
            error: None,
            added: now(),
            keep_ts: false,
            skips: registry.skips(request.stream),
            song: None,
        };
        items.push(item.clone());
        item
    };
    Ok(launch(&app, &item))
}

/// Does the video's server get cookies?
fn gets_cookies(fetcher: &Fetcher, plan: &Plan, referer: &Requester) -> bool {
    let firsts = plan.tracks.iter().flat_map(|t| t.pieces.first());
    firsts
        .filter_map(|p| Url::parse(&p.url).ok())
        .any(|u| fetcher.cookie_header(&u, referer).is_some())
}

/// Start a download just added to the list.
fn launch<R: Runtime>(app: &AppHandle<R>, item: &Item) -> Started {
    save(app, item);
    #[cfg(target_os = "ios")]
    {
        // An unfinished copy with old addresses may still have pieces there.
        system::forget(item.id, Some(item.added));
        if by_system(item) {
            system::enqueue(app, item);
        }
    }
    app.state::<Downloads>().wake.notify_one();
    notify(app);
    Started::Started {
        item: view(app, item),
    }
}

/// The folder for songs.
const SONGS: &str = "Songs";

/// Download an audio file found on the page, unless that song is already there.
#[tauri::command]
pub async fn song_download<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: u64,
) -> Res<Started> {
    require_shell(&webview)?;
    const GONE: &str = "This song isn't open any more. Open the page again.";
    let state = app.state::<Downloads>();
    let registry = app.state::<Registry>();
    let (song, page_url) = registry.song(id).ok_or(GONE)?;
    let (url, kind, referer) = registry.source(id).ok_or(GONE)?;
    let key = song.key();
    // Finished or on its way; an unfinished one starts over.
    let there = |state: &Downloads| {
        let items = state.items.lock().unwrap();
        let old = items.iter().find(|i| i.key == key).cloned()?;
        let v = view(&app, &old);
        let keep = match old.status {
            Status::Queued | Status::Downloading => true,
            Status::Done => !v.missing,
            Status::Paused | Status::Failed => false,
        };
        keep.then_some(Started::Exists { item: v })
    };
    if let Some(found) = there(&state) {
        return Ok(found);
    }
    let fetcher = app.state::<Arc<Fetcher>>().inner().clone();
    crate::cookies::keep_fresh(&app).await;
    let plan = make_plan(&fetcher, &url, kind, &referer, None).await?;
    let cookies = gets_cookies(&fetcher, &plan, &referer);
    // Someone may have pressed twice meanwhile.
    if let Some(found) = there(&state) {
        return Ok(found);
    }
    let ext = plan.tracks.first().ok_or(GONE)?.ext.clone();
    let root = state.folder.lock().unwrap().clone();
    let (item, old) = {
        let mut items = state.items.lock().unwrap();
        let old: Vec<Item> = items.extract_if(.., |i| i.key == key).collect();
        // Names that differ in the app can be the same as a file.
        let stem = song.file_name();
        let taken = |f: &str| {
            let mut all = items.iter().flat_map(|i| &i.files);
            all.any(|o| o.to_lowercase() == f.to_lowercase())
        };
        let file = (1..)
            .map(|n| match n {
                1 => format!("{SONGS}/{stem}.{ext}"),
                _ => format!("{SONGS}/{stem} ({n}).{ext}"),
            })
            .find(|f| !taken(f))
            .ok_or(GONE)?;
        let ids = items.iter().chain(&old).map(|i| i.id);
        let item = Item {
            id: ids.max().unwrap_or(0) + 1,
            key: key.clone(),
            show: SONGS.into(),
            number: None,
            name: Some(song.title.clone()),
            page_url,
            next_url: None,
            height: None,
            hls: false,
            cookies,
            site_page: referer.page.map(String::from),
            referer: referer.frame.into(),
            root,
            files: vec![file],
            tracks: plan.tracks,
            subtitles: Vec::new(),
            status: Status::Queued,
            error: None,
            added: now(),
            keep_ts: false,
            skips: Vec::new(),
            song: Some(song),
        };
        items.push(item.clone());
        (item, old)
    };
    for o in &old {
        #[cfg(target_os = "ios")]
        system::forget(o.id, None);
        delete_files(&app, o, &[]);
    }
    Ok(launch(&app, &item))
}

#[tauri::command]
pub fn download_list<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Res<Vec<View>> {
    require_shell(&webview)?;
    Ok(views(&app))
}

#[tauri::command]
pub fn download_pause<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, id: u64) -> Res<()> {
    require_shell(&webview)?;
    set_status(&app, id, Status::Paused)
}

#[tauri::command]
pub fn download_resume<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, id: u64) -> Res<()> {
    require_shell(&webview)?;
    set_status(&app, id, Status::Queued)
}

fn set_status<R: Runtime>(app: &AppHandle<R>, id: u64, to: Status) -> Res<()> {
    let state = app.state::<Downloads>();
    let changed = state
        .edit(id, |i| {
            let ok = match to {
                Status::Paused => matches!(i.status, Status::Queued | Status::Downloading),
                _ => matches!(i.status, Status::Paused | Status::Failed),
            };
            if ok {
                i.status = to;
                i.error = None;
            }
            ok
        })
        .ok_or("That download is gone.")?;
    if changed {
        if to == Status::Paused {
            state.stop(id);
        }
        if let Some(item) = state.get(id) {
            save(app, &item);
            #[cfg(target_os = "ios")]
            match to {
                Status::Paused => system::pause(&item),
                _ if by_system(&item) => system::enqueue(app, &item),
                _ => {}
            }
        }
        state.wake.notify_one();
        notify(app);
    }
    Ok(())
}

/// Delete a download and its files.
#[tauri::command]
pub fn download_remove<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, id: u64) -> Res<()> {
    require_shell(&webview)?;
    let state = app.state::<Downloads>();
    state.stop(id);
    #[cfg(target_os = "ios")]
    system::forget(id, None);
    let item = {
        let mut items = state.items.lock().unwrap();
        let n = items.iter().position(|i| i.id == id);
        n.map(|n| items.remove(n))
    };
    if let Some(item) = item {
        // Another copy of this episode may use the same names.
        let keep: Vec<PathBuf> = {
            let items = state.items.lock().unwrap().clone();
            items
                .iter()
                .filter(|i| i.key == item.key)
                .filter_map(|i| Some((root_of(&app, i).ok()?, i)))
                .flat_map(|(r, i)| i.all_files().map(|f| r.join(f)).collect::<Vec<_>>())
                .collect()
        };
        delete_files(&app, &item, &keep);
    }
    notify(&app);
    Ok(())
}

#[derive(Serialize)]
pub struct LocalSource {
    source: PlaySource,
    subtitles: Vec<SubtitleInfo>,
    skips: Vec<anymeplayr_core::skip::Skip>,
}

/// How to play a finished download.
#[tauri::command]
pub fn download_play<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: u64,
) -> Res<LocalSource> {
    require_shell(&webview)?;
    app.state::<Downloads>().opened.lock().unwrap().insert(id);
    let item = app
        .state::<Downloads>()
        .get(id)
        .filter(|i| i.status == Status::Done)
        .ok_or("That download isn't finished.")?;
    if view(&app, &item).missing {
        return Err("The downloaded file was moved or deleted.".into());
    }
    let root = root_of(&app, &item)?;
    let kind = if item.hls {
        StreamKind::Hls
    } else {
        StreamKind::Progressive
    };
    Ok(LocalSource {
        source: PlaySource::new(
            address(id, if item.hls { "index.m3u8" } else { "file" }),
            kind,
        ),
        subtitles: item
            .subtitles
            .iter()
            .enumerate()
            .filter(|(_, s)| root.join(&s.file).is_file())
            .map(|(n, s)| SubtitleInfo {
                id: n as u64,
                label: s.label.clone(),
                src: address(id, &format!("s{n}")),
                offered: false,
            })
            .collect(),
        skips: item.skips,
    })
}

#[derive(Serialize)]
pub struct Folder {
    path: String,
    /// The user may choose another one (not on iOS).
    changeable: bool,
}

fn folder_info<R: Runtime>(app: &AppHandle<R>) -> Res<Folder> {
    let chosen = app.state::<Downloads>().folder.lock().unwrap().clone();
    let path = chosen.map_or_else(|| standard_root(app), Ok)?;
    Ok(Folder {
        path: path.display().to_string(),
        changeable: cfg!(not(target_os = "ios")),
    })
}

/// Use the saved folder (`None`: the standard one) for new downloads.
#[tauri::command]
pub fn download_set_folder<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    path: Option<String>,
) -> Res<Folder> {
    require_shell(&webview)?;
    let path = path
        .map(PathBuf::from)
        .filter(|p| cfg!(not(target_os = "ios")) && p.is_absolute() && p.is_dir());
    *app.state::<Downloads>().folder.lock().unwrap() = path;
    folder_info(&app)
}

/// Ask the user for a folder. `None` if they cancel.
#[tauri::command]
pub async fn download_choose_folder<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> Res<Option<String>> {
    require_shell(&webview)?;
    #[cfg(target_os = "ios")]
    {
        let _ = app;
        Ok(None)
    }
    #[cfg(not(target_os = "ios"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog().file().pick_folder(move |f| {
            let _ = tx.send(f);
        });
        let picked = rx.await.ok().flatten();
        Ok(picked
            .and_then(|f| f.into_path().ok())
            .map(|p| p.display().to_string()))
    }
}

// ── Playing finished downloads ─────────────────────────────────────────────

fn address(id: u64, what: &str) -> String {
    format!("{}local/{id}/{what}", crate::proxy::base())
}

/// Bytes sent per answer when the player asks for a file without an end.
const WINDOW: u64 = 4 * 1024 * 1024;

pub struct Served {
    pub status: StatusCode,
    pub content_type: &'static str,
    pub content_range: Option<String>,
    pub body: Vec<u8>,
}

/// Answer `stream://localhost/local/<id>/<what>`:
/// `index.m3u8`, `t<n>.m3u8`, `t<n>/<offset>-<len>`, `s<n>` or `file`.
pub fn serve<R: Runtime>(
    app: &AppHandle<R>,
    path: &str,
    range: Option<&str>,
    styled: bool,
) -> Result<Served, (StatusCode, String)> {
    let missing = || (StatusCode::NOT_FOUND, "no such download".to_string());
    let broken = |e: std::io::Error| (StatusCode::NOT_FOUND, e.to_string());
    let (id, what) = path.split_once('/').ok_or_else(missing)?;
    let id: u64 = id.parse().map_err(|_| missing())?;
    let item = app
        .state::<Downloads>()
        .get(id)
        .filter(|i| i.status == Status::Done)
        .ok_or_else(missing)?;
    let root = root_of(app, &item).map_err(|e| (StatusCode::NOT_FOUND, e))?;
    let ok = |content_type, body| Served {
        status: StatusCode::OK,
        content_type,
        content_range: None,
        body,
    };
    const HLS: &str = "application/vnd.apple.mpegurl";
    let playlist = |n: usize| {
        let t = item.tracks.get(n).ok_or_else(missing)?;
        let list = t.local_playlist(|o, len| address(id, &format!("t{n}/{o}-{len}")));
        Ok(ok(HLS, list.into_bytes()))
    };

    if what == "index.m3u8" {
        if item.tracks.len() == 1 {
            return playlist(0);
        }
        let master = plan::local_master(&item.tracks, |n| address(id, &format!("t{n}.m3u8")));
        return Ok(ok(HLS, master.into_bytes()));
    }
    if let Some(n) = what
        .strip_prefix('t')
        .and_then(|w| w.strip_suffix(".m3u8")?.parse().ok())
    {
        return playlist(n);
    }
    if what == "cover" {
        let file = cover_file(app, id).map_err(|e| (StatusCode::NOT_FOUND, e))?;
        let body = fs::read(file).map_err(broken)?;
        let (_, content_type) = anymeplayr_core::song::picture(&body).ok_or_else(missing)?;
        return Ok(ok(content_type, body));
    }
    if let Some(n) = what.strip_prefix('s').and_then(|n| n.parse::<usize>().ok()) {
        let s = item.subtitles.get(n).ok_or_else(missing)?;
        let body = fs::read(root.join(&s.file)).map_err(broken)?;
        let (content_type, body) =
            crate::proxy::subtitle_body(&body, styled).ok_or_else(missing)?;
        return Ok(ok(content_type, body));
    }
    if let Some((n, piece)) = what.strip_prefix('t').and_then(|w| w.split_once('/')) {
        let parse = || {
            let (offset, len) = piece.split_once('-')?;
            Some((
                n.parse::<usize>().ok()?,
                offset.parse::<u64>().ok()?,
                len.parse::<u64>().ok()?,
            ))
        };
        let (n, offset, len) = parse().ok_or_else(missing)?;
        // Only pieces that exist.
        let track = item.tracks.get(n).ok_or_else(missing)?;
        if !track.lens.contains(&len) {
            return Err(missing());
        }
        let body = read_part(&root.join(&item.files[n]), offset, len).map_err(broken)?;
        return Ok(ok("application/octet-stream", body));
    }
    if what != "file" || item.hls {
        return Err(missing());
    }
    let file = root.join(item.files.first().ok_or_else(missing)?);
    let total = fs::metadata(&file).map_err(broken)?.len();
    let (start, end) = range.and_then(parse_range).unwrap_or((0, None));
    if start >= total {
        return Err((StatusCode::RANGE_NOT_SATISFIABLE, "past the end".into()));
    }
    let end = end
        .unwrap_or(u64::MAX)
        .min(start.saturating_add(WINDOW - 1))
        .min(total - 1);
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let content_type = match ext {
        e if item.song.is_some() => anymeplayr_core::song::content_type(e),
        "webm" => "video/webm",
        _ => "video/mp4",
    };
    Ok(Served {
        status: StatusCode::PARTIAL_CONTENT,
        content_type,
        content_range: Some(format!("bytes {start}-{end}/{total}")),
        body: read_part(&file, start, end - start + 1).map_err(broken)?,
    })
}

fn read_part(file: &Path, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(file)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut body = Vec::new();
    f.take(len).read_to_end(&mut body)?;
    Ok(body)
}
