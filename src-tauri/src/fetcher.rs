//! Downloads for the proxy, with a shared in-memory cache and parallel
//! prefetching — the "download manager" part of AnymePlayr.
//!
//! * HLS: when the player asks for a segment, the next few segments are
//!   fetched in the background over several connections at once.
//! * Single files (MP4…): split into fixed chunks; a window of chunks is
//!   fetched in parallel and the next chunks are prefetched.
//!
//! Requests for the same piece share one download (a `OnceCell` per cache
//! key), so the player never downloads something a prefetch already started.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::spill::Spill;
use anymeplayr_core::cookie::Cookie;
use bytes::Bytes;
use http::{HeaderValue, header};
use tokio::sync::{OnceCell, Semaphore};
use url::Url;

/// On whose behalf a request is made.
#[derive(Debug, Clone)]
pub struct Requester {
    /// The page or frame that loaded the stream, as the site reported it:
    /// sent as Referer.
    pub frame: Url,
    /// The page open in the site view, as AnymePlayr saw it: decides about cookies.
    pub page: Option<Url>,
}

/// User-adjustable download settings (Settings → Playback & network).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetSettings {
    /// Parallel background downloads across all streams.
    pub connections: usize,
    /// HLS segments downloaded ahead of the one the player asked for.
    pub segments_ahead: usize,
    /// Megabytes of a single file (MP4…) downloaded ahead.
    pub mp4_ahead_mb: u64,
    /// Memory for downloaded video before old pieces are dropped, in MB.
    pub cache_mb: usize,
    /// Windows: temporary files for watched video, in MB. 0: none.
    #[serde(default)]
    pub disk_mb: usize,
}

impl Default for NetSettings {
    /// Measured with `anymeplayr-bench` (Dec 2026, public test CDNs): 4 parallel
    /// downloads over HTTP/2 were as fast or faster than 8 or 12, and more
    /// only delayed the first piece. Re-measure against your own site.
    fn default() -> Self {
        Self {
            connections: 4,
            segments_ahead: 6,
            mp4_ahead_mb: 4,
            cache_mb: 256,
            disk_mb: 1024,
        }
    }
}

impl NetSettings {
    /// Keep values in a sane range whatever the UI sends.
    pub fn clamped(self) -> Self {
        Self {
            connections: self.connections.clamp(1, 16),
            segments_ahead: self.segments_ahead.clamp(0, 30),
            mp4_ahead_mb: self.mp4_ahead_mb.clamp(0, 64),
            cache_mb: self.cache_mb.clamp(32, 2048),
            disk_mb: self.disk_mb.min(4096),
        }
    }
}

/// Pieces the player hasn't had yet may take this much more than the setting:
/// dropping them would only mean downloading them twice.
const AHEAD_EXTRA: usize = 64 * 1024 * 1024;
/// Most media playlists remembered per stream (video, audio, subtitles…).
const PLAYLISTS_PER_STREAM: usize = 16;
/// Streams whose playlists are kept; older ones are forgotten (ids only grow).
const STREAMS_KEPT: usize = 8;

#[derive(Debug)]
pub struct Fetched {
    pub status: u16,
    pub final_url: Url,
    pub content_type: Option<String>,
    pub content_range: Option<String>,
    pub accept_ranges: Option<String>,
    pub body: Bytes,
}

type Cell = Arc<OnceCell<Result<Arc<Fetched>, String>>>;
/// Media playlist URL → its segment URLs in order.
type Playlists = HashMap<String, Arc<Vec<String>>>;

#[derive(Default)]
struct Cache {
    cells: HashMap<String, Cell>,
    /// Finished entries, oldest first.
    done: VecDeque<Piece>,
    bytes: usize,
}

struct Piece {
    key: String,
    len: usize,
    /// The player has had it: only useful for going back.
    given: bool,
}

impl Cache {
    /// Drop pieces until at most `limit` bytes are left: the oldest first, or
    /// (`watched_first`) those the player has had. Returns the latter, in case
    /// they're kept elsewhere.
    fn trim(&mut self, limit: usize, watched_first: bool) -> Vec<(String, Arc<Fetched>)> {
        let mut watched = Vec::new();
        while self.bytes > limit {
            let at = match self.done.iter().position(|p| p.given) {
                _ if !watched_first => 0,
                Some(i) => i,
                None if self.bytes > limit + AHEAD_EXTRA => 0,
                None => break,
            };
            let Some(old) = self.done.remove(at) else {
                break;
            };
            self.bytes -= old.len;
            let cell = self.cells.remove(&old.key);
            let piece = cell.and_then(|c| c.get()?.clone().ok());
            if let Some(piece) = piece.filter(|_| old.given) {
                watched.push((old.key, piece));
            }
        }
        watched
    }
}

pub struct Fetcher {
    client: reqwest::Client,
    cache: Mutex<Cache>,
    settings: Mutex<NetSettings>,
    /// Replaced when the number of connections changes; downloads already
    /// running keep their permit from the old one.
    prefetch_permits: Mutex<Arc<Semaphore>>,
    /// Media playlists seen for each stream id.
    playlists: Mutex<HashMap<u64, Playlists>>,
    /// The site view's cookies, and when they were last asked for.
    cookies: Mutex<(Vec<Cookie>, Option<Instant>)>,
    /// Counts the player's requests, to see whether one is still open.
    asked: AtomicU64,
    /// Windows, where the limit is small: see `Cache::trim`.
    watched_first: bool,
    /// Where watched video goes when there's no room in memory (Windows).
    spill: OnceLock<Arc<Spill>>,
}

fn key(url: &Url, range: Option<(u64, u64)>) -> String {
    match range {
        Some((a, b)) => format!("{url}|{a}-{b}"),
        None => format!("{url}|all"),
    }
}

fn header_str(h: &http::HeaderMap, name: header::HeaderName) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

impl Fetcher {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            cache: Mutex::default(),
            settings: Mutex::new(NetSettings::default()),
            prefetch_permits: Mutex::new(Arc::new(Semaphore::new(
                NetSettings::default().connections,
            ))),
            playlists: Mutex::default(),
            cookies: Mutex::default(),
            asked: AtomicU64::new(0),
            watched_first: cfg!(windows),
            spill: OnceLock::new(),
        }
    }

    pub fn settings(&self) -> NetSettings {
        *self.settings.lock().unwrap()
    }

    pub fn set_settings(&self, new: NetSettings) {
        let new = new.clamped();
        let old = std::mem::replace(&mut *self.settings.lock().unwrap(), new);
        if old.connections != new.connections {
            *self.prefetch_permits.lock().unwrap() = Arc::new(Semaphore::new(new.connections));
        }
        if let Some(spill) = self.spill.get() {
            spill.set_max(new.disk_mb * 1024 * 1024);
        }
        log::info!("network settings: {new:?}");
    }

    pub fn set_cookies(&self, cookies: Vec<Cookie>) {
        self.cookies.lock().unwrap().0 = cookies;
    }

    pub fn cookies_asked(&self) {
        self.cookies.lock().unwrap().1 = Some(Instant::now());
    }

    pub fn cookies_older_than(&self, age: Duration) -> bool {
        let asked = self.cookies.lock().unwrap().1;
        asked.is_none_or(|t| t.elapsed() > age)
    }

    /// The `Cookie` header for a request, if the site has cookies for it.
    pub fn cookie_header(&self, url: &Url, from: &Requester) -> Option<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let cookies = self.cookies.lock().unwrap();
        anymeplayr_core::cookie::header(&cookies.0, from.page.as_ref()?, url, now.as_secs_f64())
    }

    /// Send a request without reading the answer's body.
    pub async fn request(
        &self,
        url: &Url,
        range: Option<HeaderValue>,
        from: &Requester,
    ) -> Result<reqwest::Response, String> {
        // Every request of the proxy and the downloads comes through here.
        if !anymeplayr_core::netguard::is_public_http(url) {
            return Err("not a public address".into());
        }
        // Send what a browser would send from the frame.
        let mut request = self.client.get(url.clone());
        let (referer, origin) = anymeplayr_core::referrer::headers_for(&from.frame, url);
        if let Some(r) = referer {
            request = request.header(header::REFERER, r);
        }
        if let Some(o) = origin {
            request = request.header(header::ORIGIN, o);
        }
        // reqwest drops this header if the server redirects to another host.
        let cookie = self.cookie_header(url, from);
        if let Some(mut c) = cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
            c.set_sensitive(true);
            request = request.header(header::COOKIE, c);
        }
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        request.send().await.map_err(|e| e.to_string())
    }

    async fn download(
        &self,
        url: &Url,
        range: Option<HeaderValue>,
        from: &Requester,
    ) -> Result<Fetched, String> {
        let resp = self.request(url, range, from).await?;
        let status = resp.status().as_u16();
        let final_url = resp.url().clone();
        let headers = resp.headers().clone();
        let body = resp.bytes().await.map_err(|e| e.to_string())?;
        Ok(Fetched {
            status,
            final_url,
            content_type: header_str(&headers, header::CONTENT_TYPE),
            content_range: header_str(&headers, header::CONTENT_RANGE),
            accept_ranges: header_str(&headers, header::ACCEPT_RANGES),
            body,
        })
    }

    /// Fetch without caching (playlists, keys, anything that may change).
    pub async fn get_uncached(
        &self,
        url: &Url,
        range: Option<HeaderValue>,
        from: &Requester,
    ) -> Result<Fetched, String> {
        self.download(url, range, from).await
    }

    /// Fetch through the cache. `range` is an inclusive byte range.
    pub async fn get(
        &self,
        url: &Url,
        range: Option<(u64, u64)>,
        from: &Requester,
    ) -> Result<Arc<Fetched>, String> {
        let k = key(url, range);
        let cell = {
            let mut cache = self.cache.lock().unwrap();
            cache.cells.entry(k.clone()).or_default().clone()
        };
        let result = cell
            .get_or_init(|| async {
                if let Some(f) = self.read_spill(&k).await {
                    self.account(&k, f.body.len());
                    return Ok(Arc::new(f));
                }
                let header =
                    range.map(|(a, b)| HeaderValue::from_str(&format!("bytes={a}-{b}")).unwrap());
                let fetched = self.download(url, header, from).await;
                match fetched {
                    Ok(f) if (200..300).contains(&f.status) => {
                        self.account(&k, f.body.len());
                        Ok(Arc::new(f))
                    }
                    Ok(f) => Err(format!("HTTP {}", f.status)),
                    Err(e) => Err(e),
                }
            })
            .await
            .clone();
        if result.is_err() {
            // Don't remember failures: the next request tries again.
            self.cache.lock().unwrap().cells.remove(&k);
        }
        result
    }

    fn account(&self, k: &str, len: usize) {
        let limit = self.settings().cache_mb * 1024 * 1024;
        let mut cache = self.cache.lock().unwrap();
        cache.done.push_back(Piece {
            key: k.to_owned(),
            len,
            given: false,
        });
        cache.bytes += len;
        let watched = cache.trim(limit, self.watched_first);
        drop(cache);
        self.to_spill(watched);
    }

    /// Keep watched video in temporary files from now on.
    #[cfg_attr(not(windows), allow(dead_code))] // see lib.rs
    pub fn use_spill(&self, spill: Spill) {
        let _ = self.spill.set(Arc::new(spill));
    }

    async fn read_spill(&self, key: &str) -> Option<Fetched> {
        let (spill, key) = (self.spill.get()?.clone(), key.to_owned());
        let read = tauri::async_runtime::spawn_blocking(move || spill.get(&key));
        let found = read.await.ok().flatten()?;
        log::info!("video: a watched piece from its file");
        Some(found)
    }

    fn to_spill(&self, watched: Vec<(String, Arc<Fetched>)>) {
        let Some(spill) = self.spill.get().filter(|_| !watched.is_empty()) else {
            return;
        };
        let spill = spill.clone();
        tauri::async_runtime::spawn_blocking(move || {
            for (key, piece) in watched {
                spill.put(key, &piece);
            }
        });
    }

    /// The player got this piece.
    pub fn given(&self, url: &Url, range: Option<(u64, u64)>) {
        if !self.watched_first {
            return;
        }
        let k = key(url, range);
        let limit = self.settings().cache_mb * 1024 * 1024;
        let mut cache = self.cache.lock().unwrap();
        if let Some(p) = cache.done.iter_mut().find(|p| p.key == k) {
            p.given = true;
        }
        let watched = cache.trim(limit, self.watched_first);
        drop(cache);
        self.to_spill(watched);
    }

    /// The player asked for something.
    pub fn in_use(&self) {
        self.asked.fetch_add(1, Ordering::Relaxed);
    }

    /// The player closed: drop its video from memory, unless one asks for
    /// something again within `wait` (the same video, or the next episode).
    pub async fn free_after(&self, wait: Duration) {
        let asked = self.asked.load(Ordering::Relaxed);
        tokio::time::sleep(wait).await;
        if self.asked.load(Ordering::Relaxed) == asked {
            self.free();
        }
    }

    /// Pieces still being downloaded stay.
    fn free(&self) {
        let mut cache = self.cache.lock().unwrap();
        for p in std::mem::take(&mut cache.done) {
            cache.cells.remove(&p.key);
        }
        let bytes = std::mem::take(&mut cache.bytes);
        drop(cache);
        log::info!("video memory: {} MB freed", bytes / (1024 * 1024));
        if let Some(spill) = self.spill.get().cloned() {
            tauri::async_runtime::spawn_blocking(move || spill.clear());
        }
    }

    /// A piece that is already in memory.
    pub fn cached(&self, url: &Url, range: Option<(u64, u64)>) -> Option<Arc<Fetched>> {
        let cache = self.cache.lock().unwrap();
        cache.cells.get(&key(url, range))?.get()?.clone().ok()
    }

    pub fn is_known(&self, url: &Url, range: Option<(u64, u64)>) -> bool {
        self.cache
            .lock()
            .unwrap()
            .cells
            .contains_key(&key(url, range))
    }

    /// Download pieces in the background, at most `connections` at
    /// a time across the whole app. Pieces already cached or in flight are
    /// skipped.
    pub fn prefetch(self: &Arc<Self>, items: Vec<(Url, Option<(u64, u64)>)>, from: Requester) {
        for (url, range) in items {
            if self.is_known(&url, range) {
                continue;
            }
            let this = Arc::clone(self);
            let from = from.clone();
            tauri::async_runtime::spawn(async move {
                let permits = this.prefetch_permits.lock().unwrap().clone();
                let Ok(_permit) = permits.acquire_owned().await else {
                    return;
                };
                if let Err(e) = this.get(&url, range, &from).await {
                    log::debug!("prefetch failed for {url}: {e}");
                }
            });
        }
    }

    /// Remember the segments of a media playlist served for stream `id`.
    pub fn set_media_playlist(&self, id: u64, playlist: &Url, segments: Vec<Url>) {
        let mut all = self.playlists.lock().unwrap();
        while all.len() >= STREAMS_KEPT && !all.contains_key(&id) {
            let Some(&oldest) = all.keys().min() else {
                break;
            };
            all.remove(&oldest);
        }
        let lists = all.entry(id).or_default();
        if lists.len() >= PLAYLISTS_PER_STREAM && !lists.contains_key(playlist.as_str()) {
            lists.clear();
        }
        let segments = segments.into_iter().map(String::from).collect();
        lists.insert(playlist.to_string(), Arc::new(segments));
    }

    /// If `url` is a known segment of stream `id`, the segments after it.
    pub fn segments_after(&self, id: u64, url: &Url, n: usize) -> Option<Vec<Url>> {
        let all = self.playlists.lock().unwrap();
        for segments in all.get(&id)?.values() {
            if let Some(i) = segments.iter().position(|s| s == url.as_str()) {
                return Some(
                    segments[i + 1..]
                        .iter()
                        .take(n)
                        .filter_map(|s| Url::parse(s).ok())
                        .collect(),
                );
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_a_piece() -> Fetcher {
        let f = Fetcher::new(reqwest::Client::new());
        let mut cache = f.cache.lock().unwrap();
        cache.cells.insert("done".into(), Cell::default());
        cache.cells.insert("still loading".into(), Cell::default());
        drop(cache);
        f.account("done", 1000);
        f
    }

    fn left(f: &Fetcher) -> (usize, usize, usize) {
        let c = f.cache.lock().unwrap();
        (c.cells.len(), c.done.len(), c.bytes)
    }

    #[tokio::test]
    async fn video_is_freed_after_the_player_closes() {
        let f = with_a_piece();
        f.free_after(Duration::ZERO).await;
        assert_eq!(left(&f), (1, 0, 0));
    }

    #[test]
    fn watched_pieces_go_first() {
        const MB: usize = 1024 * 1024;
        let mut f = Fetcher::new(reqwest::Client::new());
        f.watched_first = true;
        f.set_settings(NetSettings {
            cache_mb: 32,
            ..NetSettings::default()
        });
        let url = |n: usize| Url::parse(&format!("https://cdn.example/{n}.ts")).unwrap();
        let add = |n: usize| f.account(&key(&url(n), None), 12 * MB);
        let kept = || -> Vec<String> {
            let c = f.cache.lock().unwrap();
            let name = |p: &Piece| p.key[20..].split('.').next().unwrap().to_owned();
            c.done.iter().map(name).collect()
        };
        (0..4).for_each(add);
        // Over the limit, but none was watched.
        assert_eq!(kept(), ["0", "1", "2", "3"]);
        f.given(&url(1), None);
        assert_eq!(kept(), ["0", "2", "3"]);
        f.given(&url(0), None);
        assert_eq!(kept(), ["2", "3"]);
        // Never without any limit.
        (4..40).for_each(add);
        assert!(f.cache.lock().unwrap().bytes <= 32 * MB + AHEAD_EXTRA);
    }

    #[tokio::test]
    async fn video_stays_if_it_goes_on() {
        let f = with_a_piece();
        let again = async { f.in_use() };
        tokio::join!(f.free_after(Duration::from_millis(50)), again);
        assert_eq!(left(&f), (2, 1, 1000));
    }
}
