//! Scripts in the site's embedded frames (players from other sites).
//!
//! A page can't look into a frame of another site, and AnymePlayr must not become a
//! way around that: anything the sniffer passed on would be readable, and
//! clickable, by the page. So this uses WebKit's isolated world: a script
//! environment of AnymePlayr's own in every frame, which neither the page nor the
//! frame can see or call. Frames only tell AnymePlayr that they exist; reading and
//! clicking always start here. What is read is still the site's: hostile input.
//!
//! Windows has no such worlds for frames. There the scripts run in the frame's
//! own environment: the frame could tell that AnymePlayr looked, but the page around
//! it still can't see or call anything, and the answer goes only to AnymePlayr.

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use imp::{eval, read, start};
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub use other::{eval, read, start};

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod imp {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSError, NSString};
    use objc2_web_kit::{
        WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler,
        WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    };
    use std::cell::{Cell, RefCell};
    use std::time::Duration;
    use tauri::{AppHandle, Runtime};

    const NAME: &str = "anymeplayrFrame";
    const HELLO: &str =
        "if (window !== window.top) webkit.messageHandlers.anymeplayrFrame.postMessage(0)";
    /// Frames asked per page; the oldest are forgotten first.
    const MAX_FRAMES: usize = 30;
    const MAX_ANSWER: usize = 2_000_000;
    const WAIT: Duration = Duration::from_millis(800);

    thread_local! {
        /// Frames that said hello, numbered from 1. Main thread only.
        static FRAMES: RefCell<Vec<(usize, Retained<WKFrameInfo>)>> = const { RefCell::new(Vec::new()) };
        static LAST: Cell<usize> = const { Cell::new(0) };
    }

    define_class!(
        // SAFETY: NSObject has no subclassing rules, and there's no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AnymePlayrFrameHello"]
        #[ivars = ()]
        struct Hello;

        unsafe impl NSObjectProtocol for Hello {}

        unsafe impl WKScriptMessageHandler for Hello {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn received(&self, _: &WKUserContentController, message: &WKScriptMessage) {
                // SAFETY: a live message, on the main thread.
                let frame = unsafe { message.frameInfo() };
                if unsafe { frame.isMainFrame() } {
                    return;
                }
                let id = LAST.get() + 1;
                LAST.set(id);
                FRAMES.with_borrow_mut(|f| {
                    if f.len() >= MAX_FRAMES {
                        f.remove(0);
                    }
                    f.push((id, frame));
                });
            }
        }
    );

    fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
        // SAFETY: main thread; the same name gives the same world.
        unsafe { WKContentWorld::worldWithName(&NSString::from_str("anymeplayr"), mtm) }
    }

    /// Set up once, before the first page.
    pub fn start<R: Runtime>(app: &AppHandle<R>) {
        let done = crate::site::with_configuration(app, |config| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let world = world(mtm);
            let hello = Hello::alloc(mtm).set_ivars(());
            // SAFETY: main thread, live objects; the controller keeps the handler.
            unsafe {
                let hello: Retained<Hello> = msg_send![super(hello), init];
                let controller = config.userContentController();
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*hello),
                    &world,
                    &NSString::from_str(NAME),
                );
                controller.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(HELLO),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        false,
                        &world,
                    ),
                );
            }
        });
        if let Err(e) = done {
            log::warn!("frames: {e}");
        }
    }

    /// Run `js` in one frame; `done` gets its result if that is a string, and
    /// whether the frame is still there. Main thread only.
    fn run(
        view: &AnyObject,
        frame: &WKFrameInfo,
        js: &str,
        done: impl Fn(Option<String>, bool) + 'static,
    ) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let done = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            // SAFETY: WebKit passes valid objects or null.
            let text = unsafe { result.as_ref() }
                .and_then(|r| r.downcast_ref::<NSString>())
                .map(|s| s.to_string());
            done(text, error.is_null());
        });
        // SAFETY: `view` is the live WKWebView, and the types are those of
        // -evaluateJavaScript:inFrame:inContentWorld:completionHandler:.
        unsafe {
            let _: () = msg_send![
                view,
                evaluateJavaScript: &*NSString::from_str(js),
                inFrame: frame,
                inContentWorld: &*world(mtm),
                completionHandler: &*done,
            ];
        }
    }

    /// Run `js` in every frame: (frame number, result) of those that answer
    /// in time.
    pub async fn read<R: Runtime>(app: &AppHandle<R>, js: &str) -> Vec<(usize, String)> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let js = js.to_string();
        let asked = crate::site::with_web_view(app, move |view| {
            let frames = FRAMES.with_borrow(|f| f.clone());
            for (id, frame) in frames {
                let tx = tx.clone();
                run(view, &frame, &js, move |text, alive| {
                    if !alive {
                        FRAMES.with_borrow_mut(|f| f.retain(|(i, _)| *i != id));
                    }
                    if let Some(text) = text.filter(|t| t.len() <= MAX_ANSWER) {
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
            let frame = FRAMES.with_borrow(|f| {
                let found = f.iter().find(|(i, _)| *i == id);
                found.map(|(_, frame)| frame.clone())
            });
            if let Some(frame) = frame {
                run(view, &frame, &js, |_, _| {});
            }
        })
    }
}

/// Windows: part of its own site view code.
#[cfg(windows)]
mod other {
    pub use crate::platform::windows::{eval, read};
    use tauri::{AppHandle, Runtime};

    pub fn start<R: Runtime>(_: &AppHandle<R>) {}
}

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
mod other {
    use tauri::{AppHandle, Runtime};

    pub fn start<R: Runtime>(_: &AppHandle<R>) {}

    pub async fn read<R: Runtime>(_: &AppHandle<R>, _: &str) -> Vec<(usize, String)> {
        Vec::new()
    }

    pub fn eval<R: Runtime>(_: &AppHandle<R>, _: usize, _: String) -> Result<(), String> {
        Err("not supported here yet".into())
    }
}
