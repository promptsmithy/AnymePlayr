//! The site view on Windows (WebView2): every request it makes comes by here,
//! so AnymePlayr blocks ads and finds streams at the network level, also in frames
//! of other sites. Plus those frames themselves, and the cookies.
//!
//! WebView2 calls everything here on the main thread, while the page waits:
//! keep it quick. Addresses, headers and script results are the site's:
//! hostile input.

use crate::streams::Registry;
use anymeplayr_adblock::Blocker;
use anymeplayr_core::stream::{StreamKind, classify};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    DOMContentLoadedEventHandler, ExecuteScriptCompletedHandler,
    FrameChildFrameCreatedEventHandler, FrameCreatedEventHandler,
    FrameDOMContentLoadedEventHandler, FrameDestroyedEventHandler, NavigationStartingEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::System::Com::IStream;
use windows::core::{HSTRING, Interface, PWSTR, Result as WinResult, w};

/// Open one of AnymePlayr's own pages in the default browser. Never call it with an
/// address from a site.
pub fn open_in_browser(url: &str) -> bool {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let url = HSTRING::from(url);
    // SAFETY: plain strings that outlive the call; no window, no parameters.
    let done = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    // Above 32 means it worked, says Windows.
    done.0 as usize > 32
}

/// Encrypt something small so that only this Windows user can read it.
pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::Cryptography::{CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData};
    with_blobs(data, |from, to| unsafe {
        CryptProtectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::Cryptography::{CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData};
    with_blobs(data, |from, to| unsafe {
        CryptUnprotectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

type Blob = windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB;

fn with_blobs(
    data: &[u8],
    f: impl FnOnce(*const Blob, *mut Blob) -> WinResult<()>,
) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    let from = Blob {
        cbData: data.len().try_into().map_err(|_| "too big")?,
        pbData: data.as_ptr().cast_mut(), // only read
    };
    let mut to = Blob::default();
    f(&from, &mut to).map_err(|e| e.to_string())?;
    // SAFETY: on success Windows filled `to` with memory that is ours to free.
    unsafe {
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData.cast())));
        Ok(out)
    }
}

/// Frames kept per page; the oldest are forgotten first.
const MAX_FRAMES: usize = 30;
const MAX_ANSWER: usize = 2_000_000;
const WAIT: Duration = Duration::from_millis(800);
/// When to look for ad boxes again: many arrive after the page.
const LATER: [Duration; 3] = [
    Duration::from_millis(700),
    Duration::from_secs(2),
    Duration::from_secs(5),
];

static BLOCKER: RwLock<Option<Arc<Blocker>>> = RwLock::new(None);

thread_local! {
    /// Living frames, numbered from 1. Main thread only.
    static FRAMES: RefCell<Vec<(usize, ICoreWebView2Frame2)>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<usize> = const { Cell::new(0) };
    /// The page being opened: never blocked, whatever the lists say.
    static OPENING: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Check requests with this from now on; `None` lets everything through.
pub fn set_blocker(blocker: Option<Blocker>) {
    *BLOCKER.write().unwrap() = blocker.map(Arc::new);
}

fn blocker() -> Option<Arc<Blocker>> {
    BLOCKER.read().unwrap().clone()
}

/// The text a WebView2 getter returns.
fn text(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> Option<String> {
    let mut out = PWSTR::null();
    get(&mut out).ok()?;
    Some(take_pwstr(out))
}

fn top_url(view: &ICoreWebView2) -> String {
    // SAFETY: main thread, live webview.
    text(|p| unsafe { view.Source(p) }).unwrap_or_default()
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// Set up once, before the first page.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let done = crate::site::with_controller(app, move |view, env| {
        if let Err(e) = hook(&handle, view, env) {
            log::error!("site view: {e}");
        }
    });
    if let Err(e) = done {
        log::error!("site view: {e}");
    }
}

fn hook<R: Runtime>(
    app: &AppHandle<R>,
    view: &ICoreWebView2,
    env: &ICoreWebView2Environment,
) -> WinResult<()> {
    let mut token = 0;
    // SAFETY: main thread, live objects; WebView2 keeps the handlers.
    unsafe {
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(url) = args.and_then(|a| text(|p| a.Uri(p))) {
                    OPENING.set(without_fragment(&url).to_owned());
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Older WebView2 versions only report the page's own requests.
        match view.cast::<ICoreWebView2_22>() {
            Ok(view) => view.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => {
                log::warn!("site view: this WebView2 is old, frames' requests aren't checked");
                view.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?
            }
        }
        let (app2, env) = (app.clone(), env.clone());
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |view, args| {
                if let (Some(view), Some(args)) = (view, args) {
                    // A failure here must not stop the request.
                    if let Err(e) = requested(&app2, &view, &env, &args) {
                        log::debug!("request: {e}");
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let app2 = app.clone();
        view.cast::<ICoreWebView2_4>()?.add_FrameCreated(
            &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    add_frame(&app2, args.Frame()?);
                }
                Ok(())
            })),
            &mut token,
        )?;

        let app2 = app.clone();
        view.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
            &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                hide_boxes(&app2, None);
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// While the site is hidden, WebView2 may give back what it can. The page
/// goes on running, so its episode buttons still work.
pub fn save_memory<R: Runtime>(app: &AppHandle<R>, on: bool) {
    let level = if on {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let done = crate::site::with_web_view(app, move |view| {
        // Only newer versions can do this.
        if let Ok(view) = view.cast::<ICoreWebView2_19>()
            // SAFETY: main thread, live webview.
            && let Err(e) = unsafe { view.SetMemoryUsageTargetLevel(level) }
        {
            log::debug!("memory: {e}");
        }
    });
    if let Err(e) = done {
        log::debug!("memory: {e}");
    }
}

/// While AnymePlayr's player plays, the website behind it sleeps: its scripts
/// stop and it gives back memory. Anything AnymePlayr asks of it wakes it.
pub mod sleep {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
    use std::time::Duration;
    use tauri::{AppHandle, Runtime};
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::TrySuspendCompletedHandler;
    use windows::core::Interface;

    /// Late links and intro times still arrive after the video starts.
    const SETTLE: Duration = Duration::from_secs(45);

    static WANTED: AtomicBool = AtomicBool::new(false);
    static ASLEEP: AtomicBool = AtomicBool::new(false);
    /// Counts what happened, so that an old wait does nothing.
    static TURN: AtomicU64 = AtomicU64::new(0);

    pub fn set<R: Runtime>(app: &AppHandle<R>, on: bool) {
        if WANTED.swap(on, SeqCst) != on {
            wake(app);
        }
    }

    /// Awake now. If the player still plays, it sleeps again after a while.
    pub fn wake<R: Runtime>(app: &AppHandle<R>) {
        let turn = TURN.fetch_add(1, SeqCst) + 1;
        if ASLEEP.swap(false, SeqCst) {
            let done = crate::site::with_web_view(app, |view| {
                // SAFETY: main thread, live webview.
                let done = view
                    .cast::<ICoreWebView2_3>()
                    .and_then(|v| unsafe { v.Resume() });
                if let Err(e) = done {
                    log::warn!("site sleep: {e}");
                }
            });
            if let Err(e) = done {
                log::warn!("site sleep: {e}");
            }
        }
        if !WANTED.load(SeqCst) {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let still = || WANTED.load(SeqCst) && TURN.load(SeqCst) == turn;
            tokio::time::sleep(SETTLE).await;
            if !still() {
                return;
            }
            suspend(&app, turn);
        });
    }

    fn suspend<R: Runtime>(app: &AppHandle<R>, turn: u64) {
        let done = crate::site::with_web_view(app, move |view| {
            // Asked to do something in the meantime.
            if TURN.load(SeqCst) != turn {
                return;
            }
            ASLEEP.store(true, SeqCst);
            let after = TrySuspendCompletedHandler::create(Box::new(move |result, slept| {
                if (result.is_err() || !slept) && TURN.load(SeqCst) == turn {
                    ASLEEP.store(false, SeqCst);
                }
                log::info!("site sleep: {slept}");
                Ok(())
            }));
            // SAFETY: main thread, live webview. Fails while it's visible.
            let asked = view
                .cast::<ICoreWebView2_3>()
                .and_then(|v| unsafe { v.TrySuspend(&after) });
            if let Err(e) = asked {
                ASLEEP.store(false, SeqCst);
                log::info!("site sleep: {e}");
            }
        });
        if let Err(e) = done {
            log::warn!("site sleep: {e}");
        }
    }
}

// ── Requests ────────────────────────────────────────────────────────────────

/// The filter lists' word for what is asked for.
fn kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        _ => "other",
    }
}

fn requested<R: Runtime>(
    app: &AppHandle<R>,
    view: &ICoreWebView2,
    env: &ICoreWebView2Environment,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> WinResult<()> {
    // SAFETY: main thread, live objects for the duration of the event.
    let (request, context) = unsafe {
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
        args.ResourceContext(&mut context)?;
        (args.Request()?, context)
    };
    let Some(url) = text(|p| unsafe { request.Uri(p) }) else {
        return Ok(());
    };
    if !url.starts_with("http") {
        return Ok(());
    }
    let document = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT;
    if document && OPENING.with_borrow(|o| o == without_fragment(&url)) {
        return Ok(());
    }
    let page = top_url(view);
    // The page or frame that asks. Some sites hide it.
    let referer = unsafe { request.Headers() }
        .ok()
        .and_then(|h| text(|p| unsafe { h.GetHeader(w!("Referer"), p) }))
        .filter(|r| !r.is_empty());
    let from = referer.as_deref().unwrap_or(&page);

    if let Some(blocker) = blocker()
        && blocker.blocks(&url, &page, from, kind(context))
    {
        log::debug!("adblock: stopped {url}");
        // SAFETY: as above.
        unsafe {
            let answer =
                env.CreateWebResourceResponse(None::<&IStream>, 403, w!("Blocked"), w!(""))?;
            args.SetResponse(&answer)?;
        }
        return Ok(());
    }
    if !document {
        found(app, &url, from, &page);
    }
    Ok(())
}

/// A stream the page didn't tell the sniffer about, or one in a frame. Songs
/// are left to the sniffer, which also knows their names.
fn found<R: Runtime>(app: &AppHandle<R>, url: &str, from: &str, page: &str) {
    let Some(kind) = classify(url, None).filter(|k| *k != StreamKind::Audio) else {
        return;
    };
    if app.state::<Registry>().has(url) {
        return;
    }
    crate::streams::on_request(app, url, kind, from, page.to_owned());
}

// ── Frames ──────────────────────────────────────────────────────────────────

fn add_frame<R: Runtime>(app: &AppHandle<R>, frame: ICoreWebView2Frame) {
    let Ok(frame2) = frame.cast::<ICoreWebView2Frame2>() else {
        return;
    };
    let id = LAST.get() + 1;
    LAST.set(id);
    FRAMES.with_borrow_mut(|f| {
        if f.len() >= MAX_FRAMES {
            f.remove(0);
        }
        f.push((id, frame2.clone()));
    });
    let mut token = 0;
    let (inner, outer) = (app.clone(), app.clone());
    // SAFETY: main thread, live objects; WebView2 keeps the handlers.
    let done = unsafe {
        frame
            .add_Destroyed(
                &FrameDestroyedEventHandler::create(Box::new(move |_, _| {
                    FRAMES.with_borrow_mut(|f| f.retain(|(i, _)| *i != id));
                    Ok(())
                })),
                &mut token,
            )
            .and_then(|()| {
                frame2.add_DOMContentLoaded(
                    &FrameDOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                        hide_boxes(&outer, Some(id));
                        Ok(())
                    })),
                    &mut token,
                )
            })
            .and_then(|()| match frame.cast::<ICoreWebView2Frame7>() {
                // Players are often a frame inside a frame.
                Ok(frame) => frame.add_FrameCreated(
                    &FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            add_frame(&inner, args.Frame()?);
                        }
                        Ok(())
                    })),
                    &mut token,
                ),
                Err(_) => Ok(()),
            })
    };
    if let Err(e) = done {
        log::warn!("frames: {e}");
    }
}

fn frame(id: usize) -> Option<ICoreWebView2Frame2> {
    FRAMES.with_borrow(|f| f.iter().find(|(i, _)| *i == id).map(|(_, f)| f.clone()))
}

/// What a script that returns text returned; WebView2 gives it as JSON.
fn answer(json: &str) -> Option<String> {
    (json.len() <= 2 * MAX_ANSWER)
        .then(|| serde_json::from_str::<String>(json).ok())
        .flatten()
        .filter(|t| t.len() <= MAX_ANSWER)
}

/// Run `js` in a frame, or in the page itself; `done` gets the text it
/// returned. Main thread only.
fn run(
    view: &ICoreWebView2,
    frame: Option<&ICoreWebView2Frame2>,
    js: &str,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let js = HSTRING::from(js);
    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, json: String| {
        done(result.ok().and_then(|()| answer(&json)));
        Ok(())
    }));
    // SAFETY: main thread; a destroyed frame only gives an error.
    let asked = unsafe {
        match frame {
            Some(frame) => frame.ExecuteScript(&js, &handler),
            None => view.ExecuteScript(&js, &handler),
        }
    };
    if let Err(e) = asked {
        log::debug!("script: {e}");
    }
}

/// Run `js` in every frame: (frame number, result) of those that answer in
/// time.
pub async fn read<R: Runtime>(app: &AppHandle<R>, js: &str) -> Vec<(usize, String)> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let js = js.to_string();
    let asked = crate::site::with_web_view(app, move |view| {
        for (id, frame) in FRAMES.with_borrow(|f| f.clone()) {
            let tx = tx.clone();
            run(view, Some(&frame), &js, move |text| {
                if let Some(text) = text {
                    let _ = tx.send((id, text));
                }
            });
        }
    });
    let mut out = Vec::new();
    if asked.is_ok() {
        // Ends when every frame has answered: each held a sender.
        let _ = tokio::time::timeout(WAIT, async {
            while let Some(answer) = rx.recv().await {
                out.push(answer);
            }
        })
        .await;
    }
    out
}

/// Run `js` in frame number `id`.
pub fn eval<R: Runtime>(app: &AppHandle<R>, id: usize, js: String) -> Result<(), String> {
    crate::site::with_web_view(app, move |view| {
        if let Some(frame) = frame(id) {
            run(view, Some(&frame), &js, |_| {});
        }
    })
}

/// Run `js` in every frame, but not in the page itself.
pub fn eval_in_frames<R: Runtime>(app: &AppHandle<R>, js: &'static str) {
    let done = crate::site::with_web_view(app, move |view| {
        for (_, frame) in FRAMES.with_borrow(|f| f.clone()) {
            run(view, Some(&frame), js, |_| {});
        }
    });
    if let Err(e) = done {
        log::warn!("frames: {e}");
    }
}

// ── Ad boxes ────────────────────────────────────────────────────────────────

const NAMES_JS: &str = include_str!("../../inject/adboxes.js");

#[derive(Deserialize)]
struct Names {
    url: String,
    classes: Vec<String>,
    ids: Vec<String>,
}

/// Hide the ad boxes of a frame (`None`: the page), now and a few times more.
fn hide_boxes<R: Runtime>(app: &AppHandle<R>, id: Option<usize>) {
    if blocker().is_none() {
        return;
    }
    hide_boxes_now(app, id);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for wait in LATER {
            tokio::time::sleep(wait).await;
            hide_boxes_now(&app, id);
        }
    });
}

fn hide_boxes_now<R: Runtime>(app: &AppHandle<R>, id: Option<usize>) {
    let done = crate::site::with_web_view(app, move |view| {
        let target = id.and_then(frame);
        if id.is_some() && target.is_none() {
            return; // gone
        }
        let (view2, target2) = (view.clone(), target.clone());
        run(view, target.as_ref(), NAMES_JS, move |text| {
            let Some(names) = text.and_then(|t| serde_json::from_str::<Names>(&t).ok()) else {
                return;
            };
            let Some(blocker) = blocker() else { return };
            let page = top_url(&view2);
            let hide = blocker.hides(&page, &names.url, &names.classes, &names.ids);
            if let Some(js) = hide_script(&hide) {
                run(&view2, target2.as_ref(), &js, |_| {});
            }
        });
    });
    if let Err(e) = done {
        log::debug!("ad boxes: {e}");
    }
}

/// One rule each, so that one the browser doesn't know can't spoil the rest.
/// A constructed sheet also works on pages that forbid inline styles.
fn hide_script(selectors: &[String]) -> Option<String> {
    if selectors.is_empty() {
        return None;
    }
    let css: String = selectors
        .iter()
        .map(|s| format!("{s}{{display:none!important}}\n"))
        .collect();
    let css = serde_json::to_string(&css).ok()?;
    Some(format!(
        "(() => {{ const s = new CSSStyleSheet(); s.replaceSync({css}); \
         document.adoptedStyleSheets = [...document.adoptedStyleSheets, s] }})()"
    ))
}

// ── Cookies ─────────────────────────────────────────────────────────────────

pub mod cookies {
    use super::text;
    use anymeplayr_core::cookie::Cookie;
    use tauri::{AppHandle, Runtime};
    use webview2_com::GetCookiesCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows::core::{BOOL, Interface, PCWSTR, Result as WinResult};

    /// Not through Tauri: its cookies don't say whether they are meant for a
    /// whole domain or for one host.
    pub async fn all<R: Runtime>(app: &AppHandle<R>) -> Option<Vec<Cookie>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::site::with_web_view(app, move |view| {
            let done = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                if let (Ok(()), Some(list)) = (result, list) {
                    let cookies = read_all(&list);
                    log::debug!("cookies: {}", cookies.len());
                    let _ = tx.send(cookies);
                }
                Ok(())
            }));
            // SAFETY: main thread, live webview. No address: all cookies.
            let asked = view
                .cast::<ICoreWebView2_2>()
                .and_then(|v| unsafe { v.CookieManager() })
                .and_then(|m| unsafe { m.GetCookies(PCWSTR::null(), &done) });
            if let Err(e) = asked {
                log::warn!("cookies: {e}");
            }
        })
        .ok()?;
        rx.await.ok()
    }

    fn read_all(list: &ICoreWebView2CookieList) -> Vec<Cookie> {
        let mut count = 0;
        // SAFETY: main thread, live list.
        unsafe {
            if list.Count(&mut count).is_err() {
                return Vec::new();
            }
            (0..count)
                .filter_map(|i| read(&list.GetValueAtIndex(i).ok()?).ok()?)
                .collect()
        }
    }

    /// SAFETY: main thread, a live cookie.
    unsafe fn read(c: &ICoreWebView2Cookie) -> WinResult<Option<Cookie>> {
        unsafe {
            let (mut secure, mut session, mut expires) = (BOOL(0), BOOL(0), 0.0);
            c.IsSecure(&mut secure)?;
            c.IsSession(&mut session)?;
            c.Expires(&mut expires)?;
            let parts = (
                text(|p| c.Name(p)),
                text(|p| c.Value(p)),
                text(|p| c.Domain(p)),
                text(|p| c.Path(p)),
            );
            let (Some(name), Some(value), Some(domain), Some(path)) = parts else {
                return Ok(None);
            };
            Ok(Some(Cookie {
                name,
                value,
                domain,
                path,
                secure: secure.as_bool(),
                expires: (!session.as_bool()).then_some(expires),
            }))
        }
    }
}
