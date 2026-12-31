//! The main window: a trusted `shell` webview (our UI) with the untrusted
//! `site` webview (the website) laid over it, below the top bar.
//!
//! Desktop: two Tauri webviews in one window (Tauri's `unstable` feature).
//! iOS: the shell is the window's own webview and the site is a native wry
//! webview added over it (see `site.rs`).

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewUrl, WindowEvent};
#[cfg(not(target_os = "ios"))]
use tauri::{
    LogicalPosition, LogicalSize, WebviewBuilder, WindowBuilder,
    webview::{NewWindowResponse, PageLoadEvent},
};

#[cfg(not(target_os = "ios"))]
pub const MAIN_WINDOW: &str = "main";
pub const SHELL: &str = "shell";
pub const SITE: &str = "site";

/// Height of the shell's top bar in logical pixels. Must match
/// `--topbar-height` in `ui/src/app.css`.
pub const TOPBAR_HEIGHT: f64 = 52.0;

/// Events sent from the site webview to the shell.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SiteEvent {
    Navigating { url: String },
    Loaded { url: String },
    Title { title: String, url: String },
    PopupBlocked { url: String },
}

/// Where the site view starts, in logical pixels from the top of the window:
/// the bottom of the shell's top bar. The shell reports it (on iPhone it
/// includes the notch / status bar area).
#[derive(Default)]
pub struct SiteTop(std::sync::Mutex<Option<f64>>);

pub fn site_top<R: Runtime>(app: &AppHandle<R>) -> f64 {
    app.try_state::<SiteTop>()
        .and_then(|t| *t.0.lock().unwrap())
        .unwrap_or(TOPBAR_HEIGHT)
}

pub fn set_site_top<R: Runtime>(app: &AppHandle<R>, top: f64) {
    if let Some(t) = app.try_state::<SiteTop>() {
        *t.0.lock().unwrap() = Some(top.clamp(0.0, 400.0));
    }
    crate::site::layout(app);
}

pub fn send<R: Runtime>(app: &AppHandle<R>, event: SiteEvent) {
    if let Err(e) = app.emit_to(SHELL, "site", event) {
        log::warn!("could not send site event to shell: {e}");
    }
}

/// iOS: the shell is the window's webview; the site is added over it.
#[cfg(target_os = "ios")]
pub fn create_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let window = tauri::WebviewWindowBuilder::new(app, SHELL, WebviewUrl::App("index.html".into()))
        .build()?;
    if let Err(e) = crate::site::imp::create(app, &window) {
        log::error!("could not create the site view: {e}");
    }
    let app_resize = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } = event {
            crate::site::layout(&app_resize);
        }
    });
    Ok(())
}

/// Dev builds on Windows: more WebView2 arguments (`ANYMEPLAYR_BROWSER_ARGS`), so
/// that scripts/windows-test.mjs can use the app. Both webviews need the same.
#[cfg(not(target_os = "ios"))]
fn for_tests<R: Runtime>(webview: WebviewBuilder<R>) -> WebviewBuilder<R> {
    #[cfg(all(windows, debug_assertions))]
    if let Ok(more) = std::env::var("ANYMEPLAYR_BROWSER_ARGS") {
        // The first two are what wry passes by itself.
        return webview.additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --autoplay-policy=no-user-gesture-required {more}"
        ));
    }
    webview
}

#[cfg(not(target_os = "ios"))]
pub fn create_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let (width, height) = (1200.0, 780.0);
    let window = WindowBuilder::new(app, MAIN_WINDOW)
        .title("AnymePlayr")
        .inner_size(width, height)
        .min_inner_size(640.0, 420.0)
        // Smaller on a small screen.
        .prevent_overflow()
        .center()
        .build()?;

    let shell = for_tests(WebviewBuilder::new(
        SHELL,
        WebviewUrl::App("index.html".into()),
    ));
    window.add_child(
        shell,
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(width, height),
    )?;

    let app_load = app.clone();
    let app_title = app.clone();
    let app_popup = app.clone();
    let site = WebviewBuilder::new(SITE, WebviewUrl::External("about:blank".parse().unwrap()))
        // Also called for every frame (ads, embedded players, about:blank),
        // so the shell isn't told: it shows the top page's address only.
        .on_navigation(move |url| {
            log::debug!("site frame navigating: {url}");
            true
        })
        .initialization_script_for_all_frames(include_str!("../inject/sniffer.js"))
        .on_page_load(move |webview, payload| match payload.event() {
            // A new page: streams from the previous one no longer apply.
            PageLoadEvent::Started => {
                log::info!("site navigating: {}", payload.url());
                app_load.state::<crate::streams::Registry>().clear();
                crate::streams::notify_shell(&app_load);
                send(
                    &app_load,
                    SiteEvent::Navigating {
                        url: payload.url().to_string(),
                    },
                );
            }
            PageLoadEvent::Finished => {
                let page = webview
                    .url()
                    .ok()
                    .filter(|u| matches!(u.scheme(), "http" | "https"))
                    .map(|u| u.to_string());
                if page.as_deref() != Some(payload.url().as_str()) {
                    log::debug!("frame loaded: {}", payload.url());
                    return;
                }
                log::info!("site loaded: {}", payload.url());
                crate::streams::register_if_media_page(&app_load, payload.url());
                send(
                    &app_load,
                    SiteEvent::Loaded {
                        url: payload.url().to_string(),
                    },
                )
            }
        })
        .on_document_title_changed(move |webview, title| {
            app_title
                .state::<crate::streams::Registry>()
                .set_page_title(&title);
            // Single-page sites change the address without loading a page;
            // they usually change the title at the same time.
            let url = webview
                .url()
                .ok()
                .filter(|u| matches!(u.scheme(), "http" | "https"))
                .map(|u| u.to_string())
                .unwrap_or_default();
            send(&app_title, SiteEvent::Title { title, url })
        })
        // Pop-ups and new tabs are almost always ads on video sites: block
        // them and let the shell offer to open the URL in place instead.
        .on_new_window(move |url, _| {
            send(
                &app_popup,
                SiteEvent::PopupBlocked {
                    url: url.to_string(),
                },
            );
            NewWindowResponse::Deny
        });

    let site = window.add_child(
        for_tests(site),
        LogicalPosition::new(0.0, TOPBAR_HEIGHT),
        LogicalSize::new(width, height - TOPBAR_HEIGHT),
    )?;
    // The shell starts on its home screen; the site appears on navigate.
    site.hide()?;
    layout(app);

    let app_resize = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } = event {
            layout(&app_resize);
        }
    });
    Ok(())
}

/// Place the shell over the whole content area and the site below the top
/// bar. Called at startup, on resize and whenever the site is shown.
#[cfg(not(target_os = "ios"))]
pub fn layout<R: Runtime>(app: &AppHandle<R>) {
    let (Some(shell), Some(site)) = (app.get_webview(SHELL), app.get_webview(SITE)) else {
        return;
    };

    #[cfg(target_os = "macos")]
    {
        use crate::platform::macos::{Placement, place};
        place(&shell, Placement::Full);
        place(&site, Placement::BelowTopBar(site_top(app)));
    }

    #[cfg(not(target_os = "macos"))]
    {
        let Some(window) = app.get_window(MAIN_WINDOW) else {
            return;
        };
        let Ok(size) = window.inner_size() else {
            return;
        };
        let size = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
        // Not Tauri's auto_resize: it keeps the proportions the shell had to
        // the window at first, and that may be smaller than asked for.
        let _ = shell.set_bounds(tauri::Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(size.width, size.height).into(),
        });
        // Position and size together, never separately (see macos.rs).
        let _ = site.set_bounds(tauri::Rect {
            position: LogicalPosition::new(0.0, site_top(app)).into(),
            size: LogicalSize::new(size.width, (size.height - site_top(app)).max(0.0)).into(),
        });
    }
}
