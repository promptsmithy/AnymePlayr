//! The untrusted `site` webview (the website), behind one small interface.
//!
//! Desktop: a Tauri child webview laid over the shell (needs Tauri's
//! `unstable` multi-webview feature).
//! iOS: Tauri has no child webviews there, so AnymePlayr creates a plain wry
//! `WebView` as a subview of the window instead (see `ios`). It has no Tauri
//! IPC at all: the sniffer's two messages arrive through wry's message
//! channel and go to the same checks as on desktop.

use tauri::{AppHandle, Runtime};
use url::Url;

type Res<T> = Result<T, String>;

/// Only http(s) addresses count as the site's page (not about:blank).
fn web_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// Run `js` in the site's top frame and wait (up to 3 s) for its result,
/// as JSON.
pub async fn eval_json<R: Runtime>(app: &AppHandle<R>, js: &str) -> Res<String> {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = std::sync::Mutex::new(Some(tx));
    imp::eval_with_callback(app, js, move |json| {
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(json);
        }
    })?;
    let json = tokio::time::timeout(std::time::Duration::from_secs(3), rx)
        .await
        .map_err(|_| "page didn't answer")?
        .map_err(|_| "page didn't answer")?;
    if json.len() > 4_000_000 {
        return Err("page too large".into());
    }
    Ok(json)
}

pub use imp::{eval, layout, navigate, reload, set_visible, top_url};
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use imp::{with_configuration, with_web_view};
#[cfg(windows)]
pub use imp::{with_controller, with_web_view};

// ── Desktop: Tauri child webview ────────────────────────────────────────────
#[cfg(not(target_os = "ios"))]
mod imp {
    use super::{Res, web_url};
    use crate::views::{self, SITE};
    use tauri::{AppHandle, Manager, Runtime, Webview};
    use url::Url;
    #[cfg(windows)]
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2Environment};

    fn site<R: Runtime>(app: &AppHandle<R>) -> Res<Webview<R>> {
        app.get_webview(SITE)
            .ok_or_else(|| "site view missing".into())
    }

    pub fn navigate<R: Runtime>(app: &AppHandle<R>, url: &Url) -> Res<()> {
        #[cfg(windows)]
        crate::platform::windows::sleep::wake(app);
        site(app)?.navigate(url.clone()).map_err(|e| e.to_string())
    }

    pub fn set_visible<R: Runtime>(app: &AppHandle<R>, visible: bool) -> Res<()> {
        let site = site(app)?;
        if visible {
            views::layout(app);
            site.show().map_err(|e| e.to_string())
        } else {
            site.hide().map_err(|e| e.to_string())?;
            // Keyboard shortcuts go to the shell (player) once the site is hidden.
            if let Some(shell) = app.get_webview(views::SHELL) {
                shell.set_focus().map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }

    pub fn eval<R: Runtime>(app: &AppHandle<R>, js: &str) -> Res<()> {
        #[cfg(windows)]
        crate::platform::windows::sleep::wake(app);
        site(app)?.eval(js).map_err(|e| e.to_string())
    }

    pub fn eval_with_callback<R: Runtime>(
        app: &AppHandle<R>,
        js: &str,
        callback: impl Fn(String) + Send + 'static,
    ) -> Res<()> {
        #[cfg(windows)]
        crate::platform::windows::sleep::wake(app);
        site(app)?
            .eval_with_callback(js, callback)
            .map_err(|e| e.to_string())
    }

    pub fn reload<R: Runtime>(app: &AppHandle<R>) -> Res<()> {
        #[cfg(windows)]
        crate::platform::windows::sleep::wake(app);
        site(app)?.reload().map_err(|e| e.to_string())
    }

    pub fn top_url<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
        web_url(site(app).ok()?.url().ok()?.as_str())
    }

    pub fn layout<R: Runtime>(app: &AppHandle<R>) {
        views::layout(app)
    }

    /// Run `f` on the main thread with the settings of the site's WebKit view
    /// (its content rules and cookies).
    #[cfg(target_os = "macos")]
    pub fn with_configuration<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&objc2_web_kit::WKWebViewConfiguration) + Send + 'static,
    ) -> Res<()> {
        with_view(app, |view| {
            // SAFETY: main thread, live webview.
            let config = unsafe { view.configuration() };
            f(&config)
        })
    }

    /// Run `f` on the main thread with the site's WKWebView.
    #[cfg(target_os = "macos")]
    pub fn with_web_view<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&objc2::runtime::AnyObject) + Send + 'static,
    ) -> Res<()> {
        with_view(app, |view| f(view))
    }

    /// Run `f` on the main thread with the site's WebView2 and what made it.
    #[cfg(windows)]
    pub fn with_controller<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&ICoreWebView2, &ICoreWebView2Environment) + Send + 'static,
    ) -> Res<()> {
        site(app)?
            .with_webview(|w| {
                // SAFETY: Tauri hands out this webview's live controller, on
                // the main thread.
                match unsafe { w.controller().CoreWebView2() } {
                    Ok(view) => f(&view, &w.environment()),
                    Err(e) => log::error!("site view: {e}"),
                }
            })
            .map_err(|e| e.to_string())
    }

    /// Run `f` on the main thread with the site's WebView2.
    #[cfg(windows)]
    pub fn with_web_view<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&ICoreWebView2) + Send + 'static,
    ) -> Res<()> {
        with_controller(app, |view, _| f(view))
    }

    #[cfg(target_os = "macos")]
    fn with_view<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&objc2_web_kit::WKWebView) + Send + 'static,
    ) -> Res<()> {
        site(app)?
            .with_webview(|w| {
                // SAFETY: Tauri hands out this webview's live WKWebView, on
                // the main thread.
                let view = w.inner() as *const objc2_web_kit::WKWebView;
                if let Some(view) = unsafe { view.as_ref() } {
                    f(view)
                }
            })
            .map_err(|e| e.to_string())
    }
}

// ── iOS: wry WebView as a subview ───────────────────────────────────────────
#[cfg(target_os = "ios")]
pub mod imp {
    use super::{Res, web_url};
    use crate::views::{self, SiteEvent, send};
    use std::cell::RefCell;
    use std::sync::mpsc;
    use std::time::Duration;
    use tauri::{AppHandle, Manager, Runtime};
    use url::Url;

    thread_local! {
        /// wry's WebView isn't `Send`: it lives on the main thread only.
        static SITE: RefCell<Option<wry::WebView>> = const { RefCell::new(None) };
    }

    unsafe extern "C" {
        fn pthread_main_np() -> i32;
    }

    /// Run `f` with the site view on the main thread and return its result.
    /// Commands may run on other threads, so hop over when needed.
    fn with_site<R: Runtime, T: Send + 'static>(
        app: &AppHandle<R>,
        f: impl FnOnce(&wry::WebView) -> T + Send + 'static,
    ) -> Res<T> {
        let run = move || {
            SITE.with(|s| match s.try_borrow() {
                Ok(s) => s
                    .as_ref()
                    .map(f)
                    .ok_or_else(|| "site view missing".to_string()),
                Err(_) => Err("site view busy".to_string()),
            })
        };
        // SAFETY: plain libc call, no arguments.
        if unsafe { pthread_main_np() } != 0 {
            return run();
        }
        let (tx, rx) = mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(run());
        })
        .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(3))
            .map_err(|_| "site view didn't answer".to_string())?
    }

    fn wry_err(e: wry::Error) -> String {
        e.to_string()
    }

    pub fn navigate<R: Runtime>(app: &AppHandle<R>, url: &Url) -> Res<()> {
        let url = url.to_string();
        with_site(app, move |w| w.load_url(&url).map_err(wry_err))?
    }

    pub fn set_visible<R: Runtime>(app: &AppHandle<R>, visible: bool) -> Res<()> {
        if visible {
            layout(app);
        }
        with_site(app, move |w| w.set_visible(visible).map_err(wry_err))?
    }

    pub fn eval<R: Runtime>(app: &AppHandle<R>, js: &str) -> Res<()> {
        let js = js.to_string();
        with_site(app, move |w| w.evaluate_script(&js).map_err(wry_err))?
    }

    pub fn eval_with_callback<R: Runtime>(
        app: &AppHandle<R>,
        js: &str,
        callback: impl Fn(String) + Send + 'static,
    ) -> Res<()> {
        let js = js.to_string();
        with_site(app, move |w| {
            w.evaluate_script_with_callback(&js, callback)
                .map_err(wry_err)
        })?
    }

    pub fn reload<R: Runtime>(app: &AppHandle<R>) -> Res<()> {
        with_site(app, |w| w.reload().map_err(wry_err))?
    }

    pub fn top_url<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
        with_site(app, |w| w.url().ok())
            .ok()
            .flatten()
            .as_deref()
            .and_then(web_url)
    }

    /// The site fills the window below the shell's top bar (whose bottom,
    /// notch included, the shell reports with `set_site_top`).
    pub fn layout<R: Runtime>(app: &AppHandle<R>) {
        let top = views::site_top(app);
        let _ = with_site(app, move |w| {
            use wry::WebViewExtIOS;
            let view = w.webview();
            crate::platform::ios::fill_below(
                objc2::rc::Retained::as_ptr(&view) as *mut _,
                top,
                views::TOPBAR_HEIGHT,
            );
        });
    }

    /// Run `f` on the main thread with the settings of the site's WebKit view
    /// (its content rules and cookies).
    pub fn with_configuration<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&objc2_web_kit::WKWebViewConfiguration) + Send + 'static,
    ) -> Res<()> {
        with_site(app, move |w| {
            use wry::WebViewExtIOS;
            // SAFETY: main thread, live webview.
            let config = unsafe { w.webview().configuration() };
            f(&config)
        })
    }

    /// Run `f` on the main thread with the site's WKWebView.
    pub fn with_web_view<R: Runtime>(
        app: &AppHandle<R>,
        f: impl FnOnce(&objc2::runtime::AnyObject) + Send + 'static,
    ) -> Res<()> {
        with_site(app, move |w| {
            use wry::WebViewExtIOS;
            let view = w.webview();
            // SAFETY: a live Objective-C object, kept by `view`.
            f(unsafe { &*objc2::rc::Retained::as_ptr(&view).cast() })
        })
    }

    /// Messages from the sniffer: `{"cmd": "...", "args": {...}}`. Hostile
    /// input, checked exactly like the desktop commands.
    fn on_message<R: Runtime>(app: &AppHandle<R>, body: &str) {
        #[derive(serde::Deserialize)]
        struct Msg {
            cmd: String,
            args: serde_json::Value,
        }
        if body.len() > 16_384 {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Msg>(body) else {
            return;
        };
        match msg.cmd.as_str() {
            "report_stream" => {
                let Some(report) = msg
                    .args
                    .get("report")
                    .and_then(|r| serde_json::from_value(r.clone()).ok())
                else {
                    return;
                };
                // Called on the main thread while no borrow is held.
                let page = SITE
                    .with(|s| s.try_borrow().ok().and_then(|s| s.as_ref()?.url().ok()))
                    .unwrap_or_default();
                crate::streams::on_report(app, report, page);
            }
            "request_play" => {
                if let Some(url) = msg.args.get("url").and_then(|u| u.as_str()) {
                    crate::streams::on_play_request(app, url);
                }
            }
            _ => {}
        }
    }

    /// Create the site view over the shell window. Main thread only.
    pub fn create<R: Runtime>(app: &AppHandle<R>, window: &tauri::WebviewWindow<R>) -> Res<()> {
        let app_ipc = app.clone();
        let app_load = app.clone();
        let app_title = app.clone();
        let app_popup = app.clone();
        let webview = wry::WebViewBuilder::new()
            .with_url("about:blank")
            .with_visible(false)
            // Media with sound needs a tap; the sniffer also stops muted autoplay.
            .with_autoplay(false)
            .with_back_forward_navigation_gestures(true)
            // `__ANYMEPLAYR_IPC__` tells the sniffer to use wry's channel.
            .with_initialization_script_for_main_only(
                concat!(
                    "window.__ANYMEPLAYR_IPC__ = 'wry';\n",
                    include_str!("../inject/sniffer.js")
                ),
                false,
            )
            .with_ipc_handler(move |req| on_message(&app_ipc, req.body()))
            .with_navigation_handler(|url| {
                log::debug!("site frame navigating: {url}");
                true
            })
            .with_on_page_load_handler(move |event, url| match event {
                wry::PageLoadEvent::Started => {
                    log::info!("site navigating: {url}");
                    app_load.state::<crate::streams::Registry>().clear();
                    crate::streams::notify_shell(&app_load);
                    send(&app_load, SiteEvent::Navigating { url });
                }
                wry::PageLoadEvent::Finished => {
                    log::info!("site loaded: {url}");
                    if let Ok(page) = Url::parse(&url) {
                        crate::streams::register_if_media_page(&app_load, &page);
                    }
                    send(&app_load, SiteEvent::Loaded { url });
                }
            })
            .with_document_title_changed_handler(move |title| {
                app_title
                    .state::<crate::streams::Registry>()
                    .set_page_title(&title);
                let url = SITE
                    .with(|s| s.try_borrow().ok().and_then(|s| s.as_ref()?.url().ok()))
                    .as_deref()
                    .and_then(web_url)
                    .unwrap_or_default();
                send(&app_title, SiteEvent::Title { title, url })
            })
            // Pop-ups and new tabs are almost always ads: block them, as on desktop.
            .with_new_window_req_handler(move |url, _| {
                send(&app_popup, SiteEvent::PopupBlocked { url });
                wry::NewWindowResponse::Deny
            })
            .build_as_child(window)
            .map_err(wry_err)?;
        SITE.with(|s| *s.borrow_mut() = Some(webview));
        layout(app);
        Ok(())
    }
}
