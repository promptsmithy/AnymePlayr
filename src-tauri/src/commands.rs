//! Commands for the shell webview only. Every command checks the caller's
//! label so the untrusted site webview can never drive the app.

use tauri::{AppHandle, Manager, Runtime, Webview};

use crate::site;
use crate::views::{self, SHELL};

type CmdResult<T> = Result<T, String>;

/// Only the shell may drive the site view.
fn from_shell<R: Runtime>(caller: &Webview<R>) -> CmdResult<()> {
    if caller.label() == SHELL {
        Ok(())
    } else {
        Err("not allowed".into())
    }
}

/// Resolve address-bar input and load it in the site view.
/// Returns the URL that is being loaded. `show: false` loads it behind
/// AnymePlayr's player (switching episodes) instead of bringing the site forward.
#[tauri::command]
pub fn navigate<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    input: String,
    show: Option<bool>,
) -> CmdResult<String> {
    from_shell(&webview)?;
    let url =
        anymeplayr_core::address::resolve_input(&input, anymeplayr_core::address::DEFAULT_SEARCH)
            .ok_or("nothing to open")?;
    site::navigate(&app, &url)?;
    if show.unwrap_or(true) {
        site::set_visible(&app, true)?;
    }
    Ok(url.to_string())
}

#[tauri::command]
pub fn go_back<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<()> {
    from_shell(&webview)?;
    site::eval(&app, "history.back()")
}

#[tauri::command]
pub fn go_forward<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<()> {
    from_shell(&webview)?;
    site::eval(&app, "history.forward()")
}

#[tauri::command]
pub fn reload<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<()> {
    from_shell(&webview)?;
    site::reload(&app)
}

/// Show the site view, or hide it to reveal the shell (home screen, player).
/// `plays_on`: it's only covered (settings), so its media isn't paused.
#[tauri::command]
pub fn show_site<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    visible: bool,
    plays_on: Option<bool>,
) -> CmdResult<()> {
    from_shell(&webview)?;
    let covered = !visible && plays_on.unwrap_or(false);
    site::eval(
        &app,
        &format!("window.__anymeplayrCovered && window.__anymeplayrCovered({covered})"),
    )?;
    site::set_visible(&app, visible)?;
    // Behind the settings it may still play.
    #[cfg(windows)]
    crate::platform::windows::save_memory(&app, !visible && !covered);
    Ok(())
}

/// Pause the site's own video/audio and keep it paused while AnymePlayr's player
/// is open (`hold = true`), or let it play again.
#[tauri::command]
pub fn hold_site_media<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    hold: bool,
) -> CmdResult<()> {
    from_shell(&webview)?;
    site::eval(
        &app,
        &format!("window.__anymeplayrHold && window.__anymeplayrHold({hold})"),
    )
}

/// Windows: while AnymePlayr's player plays (`on`), the hidden website sleeps.
/// Does nothing elsewhere.
#[tauri::command]
pub fn site_sleep<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, on: bool) -> CmdResult<()> {
    from_shell(&webview)?;
    #[cfg(windows)]
    crate::platform::windows::sleep::set(&app, on);
    let _ = (app, on);
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevStart {
    url: String,
    autoplay: bool,
}

/// Dev builds only: a URL to open at startup (`ANYMEPLAYR_START_URL`) and whether
/// to play the first stream found (`ANYMEPLAYR_DEV_AUTOPLAY=1`), so the whole flow
/// can be tested without clicking. Always `None` in release builds.
#[tauri::command]
pub fn dev_start_url<R: Runtime>(webview: Webview<R>) -> Option<DevStart> {
    if !cfg!(debug_assertions) || webview.label() != SHELL {
        return None;
    }
    Some(DevStart {
        url: std::env::var("ANYMEPLAYR_START_URL").ok()?,
        autoplay: std::env::var("ANYMEPLAYR_DEV_AUTOPLAY").is_ok_and(|v| v == "1"),
    })
}

/// Dev builds only: write a line from the shell UI to the app log.
#[tauri::command]
pub fn dev_log<R: Runtime>(webview: Webview<R>, msg: String) {
    if cfg!(debug_assertions) && webview.label() == SHELL {
        log::info!("[ui] {}", msg.chars().take(500).collect::<String>());
    }
}

/// Apply download settings from the Settings screen (also sent at startup).
#[tauri::command]
pub fn set_network_settings<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    settings: crate::fetcher::NetSettings,
) -> CmdResult<crate::fetcher::NetSettings> {
    if webview.label() != SHELL {
        return Err("not allowed".into());
    }
    let fetcher = app.state::<std::sync::Arc<crate::fetcher::Fetcher>>();
    fetcher.set_settings(settings);
    Ok(fetcher.settings())
}

/// How long a closed player's video stays in memory, in case it's opened again.
const KEEP_VIDEO: std::time::Duration = std::time::Duration::from_secs(30);

/// AnymePlayr's player closed: its video needn't stay in memory. Windows only: the
/// shell doesn't call it elsewhere.
#[tauri::command]
pub fn player_closed<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<()> {
    from_shell(&webview)?;
    let fetcher = app.state::<std::sync::Arc<crate::fetcher::Fetcher>>();
    let fetcher = fetcher.inner().clone();
    tauri::async_runtime::spawn(async move { fetcher.free_after(KEEP_VIDEO).await });
    Ok(())
}

/// Collects the page's links and clickable items (see the file).
const PAGE_JS: &str = include_str!("../inject/page.js");

/// Episodes (previous / next, title) and option groups (servers, Sub/Dub…)
/// of the page in the site view.
#[tauri::command]
pub async fn page_info<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> CmdResult<anymeplayr_core::episode::PageInfo> {
    from_shell(&webview)?;
    let top = format!("({PAGE_JS})(false)");
    let in_frames = format!("({PAGE_JS})(true)");
    let (json, frames) = tokio::join!(
        site::eval_json(&app, &top),
        crate::frames::read(&app, &in_frames)
    );
    let json = json?;
    // The script returns a JSON string, which the webview JSON-encodes again.
    let inner: String = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let page: anymeplayr_core::episode::Page =
        serde_json::from_str(&inner).map_err(|e| e.to_string())?;
    // Embedded players: whatever isn't readable is left out.
    let mut frames: Vec<(usize, anymeplayr_core::episode::Page)> = frames
        .into_iter()
        .filter_map(|(id, json)| Some((id, serde_json::from_str(&json).ok()?)))
        .collect();
    let mut docs = std::collections::HashSet::new();
    frames.retain(|(_, f)| f.player && docs.insert(f.doc.to_bits()));
    let info = anymeplayr_core::episode::analyze(&page, &frames);
    log::info!(
        "page: {:?} / {:?} #{:?} {:?} prev={:?} next={:?} options={:?} ({} links, {} items, {} frames, {})",
        info.episode.title,
        info.episode.show,
        info.episode.number,
        info.episode.name,
        info.episode.prev,
        info.episode.next,
        info.options
            .iter()
            .map(|g| g.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        page.links.len(),
        page.items.len(),
        frames.len(),
        page.visibility
    );
    Ok(info)
}

/// What the built-in list says about a downloaded episode.
#[tauri::command]
pub fn filler_info<R: Runtime>(
    webview: Webview<R>,
    show: String,
    number: u32,
) -> CmdResult<Option<anymeplayr_core::filler::Filler>> {
    from_shell(&webview)?;
    Ok(anymeplayr_core::filler::look(&show, number))
}

/// Click an item `page_info` found (an episode, a server…).
#[tauri::command]
pub fn page_click<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    index: usize,
    new_episode: bool,
) -> CmdResult<()> {
    from_shell(&webview)?;
    let (frame, item) = anymeplayr_core::episode::split_index(index);
    if item >= 3000 {
        return Err("no such item".into());
    }
    let js = format!(
        "(() => {{ const el = (window.__anymeplayrClick || [])[{item}]; if (el && el.isConnected) el.click() }})()"
    );
    app.state::<crate::streams::Registry>()
        .clicking(new_episode);
    crate::streams::notify_shell(&app);
    match frame {
        Some(frame) => {
            #[cfg(windows)]
            crate::platform::windows::sleep::wake(&app);
            crate::frames::eval(&app, frame, js)
        }
        None => site::eval(&app, &js),
    }
}

/// The address of the site's top page (single-page sites change it without
/// loading a page), or None while nothing is loaded.
#[tauri::command]
pub fn site_url<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<Option<String>> {
    from_shell(&webview)?;
    Ok(site::top_url(&app))
}

/// iOS: keep the screen in landscape while AnymePlayr's player is open
/// (`lock = true`), or let it turn freely again. Does nothing elsewhere.
#[tauri::command]
pub fn set_landscape<R: Runtime>(webview: Webview<R>, lock: bool) -> CmdResult<()> {
    from_shell(&webview)?;
    #[cfg(target_os = "ios")]
    webview
        .with_webview(move |w| crate::platform::ios::lock_landscape(w.view_controller(), lock))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "ios"))]
    let _ = (webview, lock);
    Ok(())
}

/// Ad blocker settings: on or off, and the sites where it stays off.
#[tauri::command]
pub fn set_adblock<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    settings: crate::adblock::Settings,
) -> CmdResult<()> {
    from_shell(&webview)?;
    app.state::<crate::adblock::Adblock>().set(settings);
    Ok(())
}

#[tauri::command]
pub fn adblock_status<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> CmdResult<crate::adblock::Status> {
    from_shell(&webview)?;
    Ok(app.state::<crate::adblock::Adblock>().status())
}

/// iOS: hide the status bar while the player is open. Does nothing elsewhere.
#[tauri::command]
pub fn set_immersive<R: Runtime>(webview: Webview<R>, on: bool) -> CmdResult<()> {
    from_shell(&webview)?;
    #[cfg(target_os = "ios")]
    webview
        .with_webview(move |w| crate::platform::ios::set_immersive(w.view_controller(), on))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "ios"))]
    let _ = on;
    Ok(())
}

/// Light or dark look for the whole app: "light", "dark", or "system" to
/// follow the OS. Set on the window, so the shell's `prefers-color-scheme`,
/// the site view and (on iPhone) the status bar all follow it.
#[tauri::command]
pub fn set_theme<R: Runtime>(webview: Webview<R>, theme: String) -> CmdResult<()> {
    from_shell(&webview)?;
    let dark = match theme.as_str() {
        "light" => Some(false),
        "dark" => Some(true),
        "system" => None,
        _ => return Err("bad theme".into()),
    };
    #[cfg(target_os = "ios")]
    webview
        .with_webview(move |w| crate::platform::ios::set_dark(w.view_controller(), dark))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "ios"))]
    webview
        .window()
        .set_theme(dark.map(|d| {
            if d {
                tauri::Theme::Dark
            } else {
                tauri::Theme::Light
            }
        }))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Where the shell's top bar ends (logical px), so the site view starts
/// below it. On iPhone this includes the status bar / notch area.
#[tauri::command]
pub fn set_site_top<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, top: f64) -> CmdResult<()> {
    from_shell(&webview)?;
    if !top.is_finite() {
        return Err("bad value".into());
    }
    views::set_site_top(&app, top);
    Ok(())
}

/// iOS: the system volume (0–1), which the player's drag gesture changes
/// (pages can't set `video.volume` there). None elsewhere.
#[tauri::command]
pub async fn system_volume<R: Runtime>(webview: Webview<R>) -> CmdResult<Option<f32>> {
    from_shell(&webview)?;
    #[cfg(target_os = "ios")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        webview
            .with_webview(move |w| {
                let _ = tx.send(crate::platform::ios::volume(w.view_controller()));
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "ios"))]
    Ok(None)
}

/// iOS: set the system volume (0–1). Does nothing elsewhere.
#[tauri::command]
pub fn set_system_volume<R: Runtime>(webview: Webview<R>, volume: f32) -> CmdResult<()> {
    from_shell(&webview)?;
    if !volume.is_finite() {
        return Err("bad value".into());
    }
    #[cfg(target_os = "ios")]
    webview
        .with_webview(move |w| crate::platform::ios::set_volume(w.view_controller(), volume))
        .map_err(|e| e.to_string())?;
    Ok(())
}
