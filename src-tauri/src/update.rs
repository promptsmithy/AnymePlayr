//! Tells the shell when a newer AnymePlayr is out. It only says so: iOS lets no app
//! replace itself, and on a computer the person downloads it from its page.

use std::time::Duration;

#[cfg(target_os = "ios")]
use anymeplayr_core::update::{Source, newer};
use anymeplayr_core::update::{Update, page};
use tauri::{AppHandle, Runtime, Webview};

use crate::views::SHELL;

const REPO: &str = "https://github.com/promptsmithy/AnymePlayr";
#[cfg(not(target_os = "ios"))]
const SOURCE: &str = "https://api.github.com/repos/promptsmithy/AnymePlayr/releases?per_page=30";
#[cfg(target_os = "ios")]
const SOURCE: &str =
    "https://raw.githubusercontent.com/promptsmithy/AnymePlayr/main/sidestore.json";
const MAX_BYTES: usize = 1024 * 1024;

/// Dev builds can read another list (`ANYMEPLAYR_UPDATE_URL`), to test the note.
fn source_url() -> String {
    let test = cfg!(debug_assertions).then(|| std::env::var("ANYMEPLAYR_UPDATE_URL").ok());
    test.flatten().unwrap_or_else(|| SOURCE.into())
}

/// The newer version, or nothing if this is the latest one. `tests`: also look
/// at test versions (computers only, SideStore's list has none).
#[tauri::command]
pub async fn update_check<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    tests: bool,
) -> Result<Option<Update>, String> {
    if webview.label() != SHELL {
        return Err("not allowed".into());
    }
    let offline = |e: reqwest::Error| {
        log::warn!("update check: {e}");
        "Couldn't check for a new version.".to_string()
    };
    let mut res = crate::proxy::client()
        .get(source_url())
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(offline)?;
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(offline)? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BYTES {
            return Err("Couldn't check for a new version.".into());
        }
    }
    let current = app.package_info().version.to_string();
    find(&app, &body, &current, tests).map_err(|e| {
        log::warn!("update check: {e}");
        "Couldn't check for a new version.".to_string()
    })
}

#[cfg(not(target_os = "ios"))]
fn find<R: Runtime>(
    _: &AppHandle<R>,
    body: &[u8],
    current: &str,
    tests: bool,
) -> serde_json::Result<Option<Update>> {
    use anymeplayr_core::update::{MAC_APP, Release, WINDOWS_APP, newer_release};
    let releases: Vec<Release> = serde_json::from_slice(body)?;
    let app = if cfg!(windows) { WINDOWS_APP } else { MAC_APP };
    Ok(newer_release(&releases, app, current, tests))
}

#[cfg(target_os = "ios")]
fn find<R: Runtime>(
    app: &AppHandle<R>,
    body: &[u8],
    current: &str,
    _tests: bool,
) -> serde_json::Result<Option<Update>> {
    let source: Source = serde_json::from_slice(body)?;
    Ok(newer(&source, &app.config().identifier, current))
}

/// Open the page of a new version in the person's browser. Not on
/// iOS: the shell doesn't offer it there.
#[tauri::command]
pub fn update_open<R: Runtime>(webview: Webview<R>, version: String) -> Result<(), String> {
    if webview.label() != SHELL {
        return Err("not allowed".into());
    }
    let page = page(REPO, &version).ok_or("not a version")?;
    #[cfg(windows)]
    let opened = crate::platform::windows::open_in_browser(&page);
    // `page` is an address on GitHub made from a checked version number.
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("/usr/bin/open")
        .arg(&page)
        .status()
        .is_ok_and(|s| s.success());
    #[cfg(not(any(windows, target_os = "macos")))]
    let opened = false;
    log::info!("update page {page}: opened {opened}");
    opened
        .then_some(())
        .ok_or_else(|| format!("Couldn't open {page}"))
}
