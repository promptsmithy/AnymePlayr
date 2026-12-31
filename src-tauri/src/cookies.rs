//! The site view's cookies, for the proxy: some video servers only answer
//! with them. Kept in memory only, never logged, and sent only where
//! `anymeplayr_core::cookie` allows it.

use crate::fetcher::Fetcher;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};

const FRESH: Duration = Duration::from_secs(60);
/// Playing must not hang on this.
const WAIT: Duration = Duration::from_secs(1);

/// Read them again now.
pub async fn refresh<R: Runtime>(app: &AppHandle<R>) {
    let fetcher = app.state::<Arc<Fetcher>>();
    fetcher.cookies_asked();
    match tokio::time::timeout(WAIT, imp::all(app)).await {
        Ok(Some(cookies)) => fetcher.set_cookies(cookies),
        Ok(None) => {}
        Err(_) => log::warn!("cookies: the site view didn't answer"),
    }
}

/// Read them again if that was a while ago.
pub async fn keep_fresh<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<Arc<Fetcher>>().cookies_older_than(FRESH) {
        refresh(app).await;
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod imp {
    use anymeplayr_core::cookie::Cookie;
    use block2::RcBlock;
    use objc2_foundation::{NSArray, NSHTTPCookie};
    use std::cell::Cell;
    use std::ptr::NonNull;
    use tauri::{AppHandle, Runtime};

    pub async fn all<R: Runtime>(app: &AppHandle<R>) -> Option<Vec<Cookie>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::site::with_configuration(app, move |config| {
            let tx = Cell::new(Some(tx));
            let done = RcBlock::new(move |list: NonNull<NSArray<NSHTTPCookie>>| {
                // SAFETY: WebKit passes a valid array.
                let list = unsafe { list.as_ref() };
                if let Some(tx) = tx.take() {
                    let _ = tx.send(list.iter().map(|c| read(&c)).collect());
                }
            });
            // SAFETY: main thread, live webview (`with_configuration`'s contract).
            unsafe {
                config
                    .websiteDataStore()
                    .httpCookieStore()
                    .getAllCookies(&done);
            }
        })
        .ok()?;
        rx.await.ok()
    }

    fn read(c: &NSHTTPCookie) -> Cookie {
        Cookie {
            name: c.name().to_string(),
            value: c.value().to_string(),
            domain: c.domain().to_string(),
            path: c.path().to_string(),
            secure: c.isSecure(),
            expires: c.expiresDate().map(|d| d.timeIntervalSince1970()),
        }
    }
}

#[cfg(windows)]
use crate::platform::windows::cookies as imp;

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
mod imp {
    pub async fn all<R: tauri::Runtime>(
        _: &tauri::AppHandle<R>,
    ) -> Option<Vec<anymeplayr_core::cookie::Cookie>> {
        None
    }
}
