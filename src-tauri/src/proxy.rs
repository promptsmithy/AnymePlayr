//! `stream://` proxy: fetches stream data for the player with the headers
//! the site expects, and rewrites HLS playlists so every segment, key and
//! variant also goes through here.
//!
//! Only the shell webview may use it, and only for URLs registered for a
//! stream (see `Registry::authorize`), so it is never an open proxy.

use http::{HeaderValue, Method, Request, Response, StatusCode, header};
use std::sync::Arc;

use anymeplayr_core::playlist::{is_hls, media_segments, rewrite_hls};
use anymeplayr_core::range::{Chunks, parse_range, total_from_content_range};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tauri::{AppHandle, Manager, Runtime, UriSchemeContext, UriSchemeResponder};
use url::Url;

use crate::fetcher::{Fetched, Fetcher, Requester};
use crate::streams::Registry;
use crate::views::SHELL;

pub const SCHEME: &str = "stream";

/// Safari's user agent, so CDNs treat us like the browser the page ran in.
pub const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .dns_resolver(Arc::new(PublicOnly))
        // A public URL must not redirect the proxy to a private address.
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() >= 10 {
                a.error("too many redirects")
            } else if anymeplayr_core::netguard::is_public_http(a.url()) {
                a.follow()
            } else {
                a.error("redirect to a private address")
            }
        }))
        .build()
        .expect("failed to build HTTP client")
}

/// For the pictures on the seek bar: only this piece, without keeping it or
/// fetching what comes next.
const PEEK: &str = "peek";

/// Asks for a subtitle file's own styling (ASS) instead of WebVTT.
const STYLED: &str = "styled";

/// A subtitle file for the player: WebVTT, or if `styled` and it has styling
/// of its own, the ASS file made safe. (content type, body)
pub fn subtitle_body(body: &[u8], styled: bool) -> Option<(&'static str, Vec<u8>)> {
    let text = String::from_utf8_lossy(body);
    if styled && let Some(ass) = anymeplayr_core::subtitle::clean_ass(&text) {
        return Some(("text/x-ssa; charset=utf-8", ass.into_bytes()));
    }
    let vtt = anymeplayr_core::subtitle::to_vtt(&text)?;
    Some(("text/vtt; charset=utf-8", vtt.into_bytes()))
}

/// A public name can point at a private address: those answers are dropped.
/// The connection then uses exactly the addresses checked here.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<_> = found
                .filter(|a| anymeplayr_core::netguard::is_public_ip(a.ip()))
                .collect();
            if public.is_empty() {
                return Err("no public address for this name".into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

pub fn base() -> &'static str {
    // How Tauri exposes custom schemes on each platform.
    if cfg!(any(windows, target_os = "android")) {
        "http://stream.localhost/"
    } else {
        "stream://localhost/"
    }
}

pub fn proxy_url(id: u64, url: &Url) -> String {
    format!("{}{id}/{}", base(), hex_encode(url.as_str().as_bytes()))
}

fn parse_path(path: &str) -> Option<(u64, Url)> {
    let (id, hex) = path.trim_start_matches('/').split_once('/')?;
    let bytes = hex_decode(hex)?;
    Some((
        id.parse().ok()?,
        Url::parse(std::str::from_utf8(&bytes).ok()?).ok()?,
    ))
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn respond(status: StatusCode, body: impl Into<Vec<u8>>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(body.into())
        .unwrap()
}

pub fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if ctx.webview_label() != SHELL {
        return responder.respond(respond(StatusCode::FORBIDDEN, "forbidden"));
    }
    if req.method() == Method::OPTIONS {
        let r = Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
            .body(Vec::new())
            .unwrap();
        return responder.respond(r);
    }
    let styled = req.uri().query() == Some(STYLED);
    let peek = req.uri().query() == Some(PEEK);
    if let Some(path) = req.uri().path().strip_prefix("/local/") {
        // A finished download: from disk, off the main thread.
        let (app, path) = (ctx.app_handle().clone(), path.to_owned());
        let range = req.headers().get(header::RANGE).cloned();
        tauri::async_runtime::spawn_blocking(move || {
            let range = range.as_ref().and_then(|r| r.to_str().ok());
            responder.respond(match crate::downloads::serve(&app, &path, range, styled) {
                Ok(s) => {
                    let mut out = base_response(s.status.as_u16())
                        .header(header::CONTENT_TYPE, s.content_type)
                        .header(header::ACCEPT_RANGES, "bytes");
                    if let Some(r) = s.content_range {
                        out = out.header(header::CONTENT_RANGE, r);
                    }
                    out.body(s.body).unwrap()
                }
                Err((status, msg)) => {
                    log::warn!("download file {status} for {path}: {msg}");
                    respond(status, msg)
                }
            });
        });
        return;
    }
    let Some((id, url)) = parse_path(req.uri().path()) else {
        return responder.respond(respond(StatusCode::BAD_REQUEST, "bad stream path"));
    };
    let range = req.headers().get(header::RANGE).cloned();
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let resp = match fetch(&app, id, url.clone(), range, styled, peek).await {
            Ok(r) => r,
            Err((status, msg)) => {
                log::warn!("proxy {status} for {url}: {msg}");
                respond(status, msg)
            }
        };
        responder.respond(resp);
    });
}

type ProxyResult = Result<Response<Vec<u8>>, (StatusCode, String)>;

fn bad_gateway(e: String) -> (StatusCode, String) {
    (StatusCode::BAD_GATEWAY, e)
}

fn base_response(status: u16) -> http::response::Builder {
    Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Length, Content-Range",
        )
}

/// Pass an upstream response on as it is.
fn passthrough(f: &Fetched) -> Response<Vec<u8>> {
    let mut out = base_response(f.status);
    for (name, value) in [
        (header::CONTENT_TYPE, &f.content_type),
        (header::CONTENT_RANGE, &f.content_range),
        (header::ACCEPT_RANGES, &f.accept_ranges),
    ] {
        if let Some(v) = value {
            out = out.header(name, v);
        }
    }
    out.body(f.body.to_vec()).unwrap()
}

async fn fetch<R: Runtime>(
    app: &AppHandle<R>,
    id: u64,
    url: Url,
    range: Option<HeaderValue>,
    styled: bool,
    peek: bool,
) -> ProxyResult {
    let registry = app.state::<Registry>();
    let from = registry.authorize(id, &url).ok_or((
        StatusCode::FORBIDDEN,
        "not a registered stream URL".to_string(),
    ))?;
    let fetcher = app.state::<Arc<Fetcher>>().inner().clone();
    fetcher.in_use();
    crate::cookies::keep_fresh(app).await;

    // Subtitles: whatever the format, the player gets WebVTT.
    if registry.is_subtitle(id) {
        let f = fetcher
            .get_uncached(&url, None, &from)
            .await
            .map_err(bad_gateway)?;
        if !(200..300).contains(&f.status) {
            let status = StatusCode::from_u16(f.status).unwrap_or(StatusCode::BAD_GATEWAY);
            return Err((status, "the site refused this subtitle".to_string()));
        }
        let (content_type, body) = subtitle_body(&f.body, styled).ok_or((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unknown subtitle format".to_string(),
        ))?;
        registry.subtitle_used(id);
        return Ok(base_response(200)
            .header(header::CONTENT_TYPE, content_type)
            .body(body)
            .unwrap());
    }

    // Single video files: parallel chunks.
    if registry.is_progressive_file(id, &url) {
        if peek {
            return peek_file(&fetcher, &url, &from, range).await;
        }
        return fetch_chunked(&fetcher, &url, &from, range).await;
    }

    if peek && let Some(f) = fetcher.cached(&url, None).filter(|_| range.is_none()) {
        return Ok(passthrough(&f));
    }

    // HLS segments we know about: cached, and the next ones prefetched.
    if range.is_none()
        && !peek
        && let Some(next) = fetcher.segments_after(id, &url, fetcher.settings().segments_ahead)
    {
        if cfg!(debug_assertions) {
            let hit = fetcher.is_known(&url, None);
            log::info!(
                "segment {} {}",
                if hit { "HIT " } else { "miss" },
                url.path()
            );
        }
        // The segment the player is waiting for comes first; only then start
        // the background downloads, so they don't share its bandwidth
        // (measured with anymeplayr-bench: more parallel downloads made the first
        // piece arrive later without raising throughput).
        let result = fetcher.get(&url, None, &from).await;
        fetcher.prefetch(next.into_iter().map(|u| (u, None)).collect(), from.clone());
        let f = result.map_err(bad_gateway)?;
        fetcher.given(&url, None);
        return Ok(passthrough(&f));
    }

    // Everything else (playlists, keys…): straight through, never cached.
    let f = fetcher
        .get_uncached(&url, range, &from)
        .await
        .map_err(bad_gateway)?;
    let looks_hls = f
        .content_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .contains("mpegurl")
        || is_hls(&f.body);
    if !((200..300).contains(&f.status) && looks_hls) {
        return Ok(passthrough(&f));
    }

    let text = String::from_utf8_lossy(&f.body);
    if !peek && let Some(segments) = media_segments(&text, &f.final_url) {
        fetcher.set_media_playlist(id, &f.final_url, segments);
    }
    let mut added = false;
    let rewritten = rewrite_hls(&text, &f.final_url, |u| {
        added |= registry.allow(id, u);
        proxy_url(id, u)
    });
    // Variants found in this playlist are now part of this stream, so the
    // shell's list of sources changes.
    if added {
        crate::streams::notify_shell(app);
    }
    Ok(base_response(f.status)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(rewritten.into_bytes())
        .unwrap())
}

/// Chunk size for single files and chunks served per request. How many
/// are prefetched after that is a user setting (`mp4_ahead_mb`).
const CHUNKS: Chunks = Chunks { size: 1024 * 1024 };
const CHUNKS_PER_RESPONSE: u64 = 4;
/// Requests smaller than this only ask what the file is.
const PROBE: u64 = 1024;
/// How long a response waits for more than its first chunk.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// A small part of a single file, for a picture of it.
async fn peek_file(
    fetcher: &Arc<Fetcher>,
    url: &Url,
    from: &Requester,
    range: Option<HeaderValue>,
) -> ProxyResult {
    let (start, end) = range
        .as_ref()
        .and_then(|v| v.to_str().ok())
        .and_then(parse_range)
        .unwrap_or((0, None));
    let last = start.saturating_add(CHUNKS.size - 1);
    let last = end.map_or(last, |e| e.min(last));
    let part = HeaderValue::from_str(&format!("bytes={start}-{last}")).unwrap();
    let answer = fetcher.request(url, Some(part), from).await;
    let answer = answer.map_err(bad_gateway)?;
    // Otherwise it's the whole file, or an error.
    if answer.status() != StatusCode::PARTIAL_CONTENT {
        return Err(bad_gateway("no parts of this file".into()));
    }
    let mut out = base_response(206).header(header::ACCEPT_RANGES, "bytes");
    for name in [header::CONTENT_TYPE, header::CONTENT_RANGE] {
        if let Some(v) = answer.headers().get(&name) {
            out = out.header(name, v);
        }
    }
    let body = answer.bytes().await;
    let body = body.map_err(|e| bad_gateway(e.to_string()))?;
    Ok(out.body(body.to_vec()).unwrap())
}

/// Serve a byte range of a single file, downloading it as 1 MB chunks in
/// parallel (like a download manager) and prefetching what comes next.
async fn fetch_chunked(
    fetcher: &Arc<Fetcher>,
    url: &Url,
    from: &Requester,
    range: Option<HeaderValue>,
) -> ProxyResult {
    let (start, end) = range
        .as_ref()
        .and_then(|v| v.to_str().ok())
        .and_then(parse_range)
        .unwrap_or((0, None));
    let first_index = CHUNKS.index_of(start);
    if cfg!(debug_assertions) {
        let hit = fetcher.is_known(url, Some(CHUNKS.bounds(first_index, None)));
        log::info!(
            "chunk {} bytes={start}-{end:?}",
            if hit { "HIT " } else { "miss" }
        );
    }
    let first_range = Some(CHUNKS.bounds(first_index, None));
    // WebKit starts with a few requests for 2-8 bytes, to learn what the file
    // is, and gives up after about 10 s. From a slow server a whole chunk can
    // take longer: ask for just those bytes too, and use what comes first.
    if let Some(end) = end.filter(|e| *e >= start && e - start < PROBE)
        && fetcher.cached(url, first_range).is_none()
    {
        // In a task of its own, so the chunk goes on loading either way.
        let chunk = {
            let (fetcher, url, from) = (fetcher.clone(), url.clone(), from.clone());
            tauri::async_runtime::spawn(async move {
                fetcher.get(&url, first_range, &from).await.is_ok()
            })
        };
        let few = HeaderValue::from_str(&format!("bytes={start}-{end}")).unwrap();
        tokio::select! {
            _ = chunk => {}
            answer = fetcher.get_uncached(url, Some(few), from) => {
                if let Some(f) = answer.ok().filter(|f| f.status == 206) {
                    return Ok(passthrough(&f));
                }
            }
        }
    }
    let started = tokio::time::Instant::now();
    let first = fetcher
        .get(url, first_range, from)
        .await
        .map_err(bad_gateway)?;

    // The server ignored the range and sent the whole file, or gave no size:
    // nothing to split, pass it on.
    let total = first
        .content_range
        .as_deref()
        .and_then(total_from_content_range);
    let (206, Some(total)) = (first.status, total) else {
        return Ok(passthrough(&first));
    };
    if start >= total {
        return Ok(base_response(416)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"))
            .body(Vec::new())
            .unwrap());
    }

    let window_end = start + CHUNKS_PER_RESPONSE * CHUNKS.size - 1;
    let last_byte = end.unwrap_or(u64::MAX).min(window_end).min(total - 1);
    let last_index = CHUNKS.index_of(last_byte);

    // The rest of this window, in parallel.
    let handles: Vec<_> = (first_index + 1..=last_index)
        .map(|i| {
            let (fetcher, url, from) = (fetcher.clone(), url.clone(), from.clone());
            tauri::async_runtime::spawn(async move {
                fetcher
                    .get(&url, Some(CHUNKS.bounds(i, Some(total))), &from)
                    .await
            })
        })
        .collect();
    let mut pieces = vec![first];
    // Hand over what has arrived by then; the player asks for the rest, which
    // goes on loading. A piece that failed is asked for again too.
    let deadline = started + PATIENCE;
    for h in handles {
        match tokio::time::timeout_at(deadline, h).await {
            Ok(Ok(Ok(piece))) => pieces.push(piece),
            _ => break,
        }
    }
    let arrived = (first_index + pieces.len() as u64) * CHUNKS.size;
    let last_byte = last_byte.min(arrived - 1);

    // What comes after, in the background.
    let chunks_ahead = fetcher.settings().mp4_ahead_mb * 1024 * 1024 / CHUNKS.size;
    let ahead_end = (last_index + chunks_ahead).min(CHUNKS.count(total) - 1);
    let ahead = (last_index + 1..=ahead_end)
        .map(|i| (url.clone(), Some(CHUNKS.bounds(i, Some(total)))))
        .collect();
    fetcher.prefetch(ahead, from.clone());
    // The last one may go out only in part: it's asked for again.
    fetcher.given(url, first_range);
    for i in first_index + 1..CHUNKS.index_of(last_byte + 1) {
        fetcher.given(url, Some(CHUNKS.bounds(i, Some(total))));
    }

    let mut body = Vec::with_capacity((last_byte - start + 1) as usize);
    let mut offset = first_index * CHUNKS.size;
    for piece in &pieces {
        let from = start.saturating_sub(offset) as usize;
        let to = ((last_byte + 1).saturating_sub(offset) as usize).min(piece.body.len());
        if from < to {
            body.extend_from_slice(&piece.body[from..to]);
        }
        offset += piece.body.len() as u64;
    }
    let mut out = base_response(206)
        .header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{last_byte}/{total}"),
        )
        .header(header::ACCEPT_RANGES, "bytes");
    if let Some(ct) = &pieces[0].content_type {
        out = out.header(header::CONTENT_TYPE, ct);
    }
    Ok(out.body(body).unwrap())
}

/// Fetch an HLS playlist once and, if it is a master playlist, register its
/// variants as part of stream `id`. Runs in the background; failures are
/// ignored (the player then learns the variants when it plays).
pub fn probe_master<R: Runtime>(app: AppHandle<R>, id: u64, url: Url) {
    const MAX_PLAYLIST: usize = 2 * 1024 * 1024;
    tauri::async_runtime::spawn(async move {
        let registry = app.state::<Registry>();
        let Some(from) = registry.authorize(id, &url) else {
            return;
        };
        // The page has just set its cookies.
        crate::cookies::refresh(&app).await;
        let fetcher = app.state::<Arc<Fetcher>>();
        let Ok(resp) = fetcher.request(&url, None, &from).await else {
            return;
        };
        if !resp.status().is_success() {
            return;
        }
        let final_url = resp.url().clone();
        let Ok(body) = resp.bytes().await else {
            return;
        };
        if body.len() > MAX_PLAYLIST || !is_hls(&body) {
            return;
        }
        let text = String::from_utf8_lossy(&body);
        if !text.contains("#EXT-X-STREAM-INF") {
            return; // a media playlist: nothing to group
        }
        let mut added = false;
        rewrite_hls(&text, &final_url, |u| {
            added |= registry.allow(id, u);
            String::new()
        });
        if added {
            crate::streams::notify_shell(&app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_paths_round_trip() {
        let url = Url::parse("https://cdn.example/a b/master.m3u8?x=1&y=%2F").unwrap();
        let proxied = proxy_url(7, &url);
        let path = proxied.split_once("localhost").unwrap().1;
        assert_eq!(parse_path(path), Some((7, url)));
        assert_eq!(parse_path("/7/zz"), None);
        assert_eq!(parse_path("/x/00"), None);
    }
}
