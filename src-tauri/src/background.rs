//! Playing with the screen locked or another app in front, and the sleep timer.
//!
//! The timer runs here, not in the shell's page: while a website plays, the
//! shell itself is silent and iOS may slow its timers down.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use tauri::{AppHandle, Emitter, Manager, Runtime, Webview};

use crate::site;
use crate::views::SHELL;

type CmdResult<T> = Result<T, String>;

const MAX_SLEEP: u64 = 12 * 60 * 60;

/// Counts timer changes, so a replaced timer knows it's over.
#[derive(Default)]
pub struct SleepTimer(AtomicU64);

fn from_shell<R: Runtime>(caller: &Webview<R>) -> CmdResult<()> {
    if caller.label() == SHELL {
        Ok(())
    } else {
        Err("not allowed".into())
    }
}

/// Pause everything after `seconds`; `None` turns the timer off.
#[tauri::command]
pub fn set_sleep_timer<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    seconds: Option<u64>,
) -> CmdResult<()> {
    from_shell(&webview)?;
    let turn = app.state::<SleepTimer>().0.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(seconds) = seconds else {
        return Ok(());
    };
    // By the clock on the wall: other clocks stand still while a phone sleeps.
    let end = SystemTime::now() + Duration::from_secs(seconds.clamp(1, MAX_SLEEP));
    tauri::async_runtime::spawn(async move {
        while SystemTime::now() < end {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if app.state::<SleepTimer>().0.load(Ordering::SeqCst) != turn {
                return;
            }
        }
        log::info!("sleep timer: time is up");
        pause_site(&app);
        let _ = app.emit_to(SHELL, "sleep", ());
    });
    Ok(())
}

/// Pause whatever the website plays, in all its frames.
fn pause_site<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let done = site::with_web_view(app, |view| {
        let no_handler: Option<&block2::Block<dyn Fn()>> = None;
        // SAFETY: a live WKWebView on the main thread; the handler may be nil.
        unsafe {
            let () = objc2::msg_send![view, pauseAllMediaPlaybackWithCompletionHandler: no_handler];
        }
    });
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let done = {
        const PAUSE: &str = "document.querySelectorAll('video, audio').forEach((m) => m.pause())";
        #[cfg(windows)]
        crate::platform::windows::eval_in_frames(app, PAUSE);
        site::eval(app, PAUSE)
    };
    if let Err(e) = done {
        log::warn!("sleep timer: {e}");
    }
}

/// iOS: whether websites may go on playing when the app isn't on screen. The
/// same for every site; see `__anymeplayrBackground` in inject/sniffer.js.
#[tauri::command]
pub fn set_site_background<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    on: bool,
) -> CmdResult<()> {
    from_shell(&webview)?;
    let js = format!("window.__anymeplayrBackground && window.__anymeplayrBackground({on})");
    #[cfg(target_os = "ios")]
    {
        use objc2::{MainThreadMarker, MainThreadOnly};
        use objc2_foundation::NSString;
        use objc2_web_kit::{WKUserScript, WKUserScriptInjectionTime};
        // Pages opened from now on, in every frame. Scripts run in the order
        // they were added: after the sniffer, and the latest choice wins.
        let source = js.clone();
        site::with_configuration(&app, move |config| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            // SAFETY: main thread, live objects.
            unsafe {
                config.userContentController().addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(&source),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        false,
                    ),
                );
            }
        })?;
    }
    // The page that's open now.
    site::eval(&app, &js)
}

/// iOS: some seconds more in the background although nothing plays, to load
/// the next episode. Does nothing elsewhere.
#[tauri::command]
pub fn stay_awake<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> CmdResult<()> {
    from_shell(&webview)?;
    #[cfg(target_os = "ios")]
    app.run_on_main_thread(crate::platform::ios::stay_awake)
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "ios"))]
    let _ = app;
    Ok(())
}
