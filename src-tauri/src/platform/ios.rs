//! iOS: which way the screen may turn.
//!
//! tao's root view controller keeps the allowed orientations in a
//! `supportedInterfaceOrientations` property with a setter. Changing it only
//! takes effect when the device next rotates, so on iOS 16+ we also ask the
//! window scene to rotate now (`requestGeometryUpdate`).

use std::ffi::c_void;

use block2::Block;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send, sel};

// UIInterfaceOrientationMask
const LANDSCAPE: usize = (1 << 3) | (1 << 4);
const PORTRAIT: usize = 1 << 1;
const ALL_BUT_UPSIDE_DOWN: usize = PORTRAIT | LANDSCAPE;

/// Light, dark (`Some`) or the system's look (`None`) for the app's window:
/// both webviews and the status bar follow it.
pub fn set_dark(view_controller: *mut c_void, dark: Option<bool>) {
    // UIUserInterfaceStyle: 0 unspecified (follow the system), 1 light, 2 dark.
    let style: isize = match dark {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    // SAFETY: `view_controller` is a live UIViewController from Tauri's iOS
    // webview handle; `view` and `window` may be nil, which is checked.
    unsafe {
        let Some(vc) = (view_controller as *mut AnyObject).as_ref() else {
            return;
        };
        let view: *mut AnyObject = msg_send![vc, view];
        let Some(view) = view.as_ref() else { return };
        let window: *mut AnyObject = msg_send![view, window];
        if let Some(window) = window.as_ref() {
            let _: () = msg_send![window, setOverrideUserInterfaceStyle: style];
        }
    }
}

/// Hide the status bar (time, Focus, battery) and let the home indicator fade
/// out while a video fills the screen. tao's view controller has both setters.
pub fn set_immersive(view_controller: *mut c_void, on: bool) {
    // SAFETY: `view_controller` is a live UIViewController from Tauri's iOS
    // webview handle; each selector is checked before it is sent.
    unsafe {
        let Some(vc) = (view_controller as *mut AnyObject).as_ref() else {
            return;
        };
        let responds = |s| -> bool { msg_send![vc, respondsToSelector: s] };
        if responds(sel!(setPrefersStatusBarHidden:)) {
            let () = msg_send![vc, setPrefersStatusBarHidden: on];
        }
        if responds(sel!(setPrefersHomeIndicatorAutoHidden:)) {
            let () = msg_send![vc, setPrefersHomeIndicatorAutoHidden: on];
        }
    }
}

/// Allow only landscape (`true`), or every orientation but upside down.
/// Leaving landscape turns the screen back to portrait first: allowing every
/// orientation alone would leave it sideways until the phone is turned.
/// Must run on the main thread with the webview's view controller.
pub fn lock_landscape(view_controller: *mut c_void, landscape: bool) {
    let mask = if landscape {
        LANDSCAPE
    } else {
        ALL_BUT_UPSIDE_DOWN
    };
    // SAFETY: `view_controller` comes from Tauri's iOS webview handle and is a
    // live UIViewController; each selector is checked before it is sent.
    unsafe {
        let Some(vc) = (view_controller as *mut AnyObject).as_ref() else {
            return;
        };
        let responds = |obj: &AnyObject, s| -> bool { msg_send![obj, respondsToSelector: s] };
        if responds(vc, sel!(setSupportedInterfaceOrientations:)) {
            let () = msg_send![vc, setSupportedInterfaceOrientations: mask];
        }
        if responds(vc, sel!(setNeedsUpdateOfSupportedInterfaceOrientations)) {
            let () = msg_send![vc, setNeedsUpdateOfSupportedInterfaceOrientations];
        }

        // iOS 16+: rotate now instead of waiting for the device to move.
        let Some(prefs_class) = AnyClass::get(c"UIWindowSceneGeometryPreferencesIOS") else {
            return;
        };
        let view: *mut AnyObject = msg_send![vc, view];
        let Some(view) = view.as_ref() else { return };
        let window: *mut AnyObject = msg_send![view, window];
        let Some(window) = window.as_ref() else {
            return;
        };
        let scene: *mut AnyObject = msg_send![window, windowScene];
        let Some(scene) = scene.as_ref() else { return };
        if !responds(
            scene,
            sel!(requestGeometryUpdateWithPreferences:errorHandler:),
        ) {
            return;
        }
        let prefs: Allocated<AnyObject> = msg_send![prefs_class, alloc];
        let turn_to = if landscape { LANDSCAPE } else { PORTRAIT };
        let prefs: Retained<AnyObject> = msg_send![prefs, initWithInterfaceOrientations: turn_to];
        let no_handler: Option<&Block<dyn Fn(*mut AnyObject)>> = None;
        let () = msg_send![scene, requestGeometryUpdateWithPreferences: &*prefs, errorHandler: no_handler];
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}
// SAFETY: same layout and type encoding as CoreGraphics' structs (64-bit).
unsafe impl objc2::Encode for CGPoint {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl objc2::Encode for CGSize {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl objc2::Encode for CGRect {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

/// UIEdgeInsets.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Insets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}
// SAFETY: same layout and type encoding as UIKit's struct (64-bit).
unsafe impl objc2::Encode for Insets {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "UIEdgeInsets",
        &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING],
    );
}

/// Place a UIView `top` points below its parent's top edge, filling the rest
/// of the parent, and keep it that way when the parent resizes (rotation).
/// `bar`: the top bar's height without the notch. The view never covers it,
/// even when `top` was measured before iOS knew the notch (app start).
/// wry's `set_bounds` does nothing on iOS. Main thread only.
pub fn fill_below(view: *mut c_void, top: f64, bar: f64) {
    // UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight
    const FLEXIBLE_SIZE: usize = (1 << 1) | (1 << 4);
    // SAFETY: `view` is the site's live WKWebView (a UIView), used on the main thread.
    unsafe {
        let Some(view) = (view as *mut AnyObject).as_ref() else {
            return;
        };
        let parent: *mut AnyObject = msg_send![view, superview];
        let Some(parent) = parent.as_ref() else {
            return;
        };
        let bounds: CGRect = msg_send![parent, bounds];
        let safe: Insets = msg_send![parent, safeAreaInsets];
        // Sideways, iOS still reports an upright iPhone's margins: the notch is
        // at the side then (app.css does the same).
        let (w, h) = (bounds.size.width, bounds.size.height);
        let sideways = w > h && h < 600.0;
        let notch = if sideways { 0.0 } else { safe.top };
        let top = top.max(notch + bar);
        let frame = CGRect {
            origin: CGPoint { x: 0.0, y: top },
            size: CGSize {
                width: bounds.size.width,
                height: (bounds.size.height - top).max(0.0),
            },
        };
        log::debug!(
            "site frame: parent {}x{}, top {top}",
            bounds.size.width,
            bounds.size.height
        );
        let () = msg_send![view, setFrame: frame];
        let () = msg_send![view, setAutoresizingMask: FLEXIBLE_SIZE];
        // The page would leave room for that notch as well.
        // UIScrollViewContentInsetAdjustmentBehavior: 0 automatic, 2 never.
        let scroll: *mut AnyObject = msg_send![view, scrollView];
        if let Some(scroll) = scroll.as_ref() {
            let behavior: isize = if sideways { 2 } else { 0 };
            let () = msg_send![scroll, setContentInsetAdjustmentBehavior: behavior];
        }
    }
}

// ── System volume ───────────────────────────────────────────────────────────
// A web page can't change the volume on iOS (`video.volume` is read-only).
// Apps set the system volume through the slider inside an MPVolumeView; while
// that view is in the window, iOS also skips its own volume overlay, so the
// player's gesture readout is the only one shown.

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {}
#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {}

thread_local! {
    static VOLUME_VIEW: std::cell::RefCell<Option<Retained<AnyObject>>> =
        const { std::cell::RefCell::new(None) };
}

/// The hidden volume view's slider, created on first use.
/// SAFETY (caller): main thread, `view_controller` is the app's live root VC.
unsafe fn volume_slider(view_controller: *mut c_void) -> Option<Retained<AnyObject>> {
    unsafe {
        let view_class = AnyClass::get(c"MPVolumeView")?;
        let slider_class = AnyClass::get(c"UISlider")?;
        let volume_view = VOLUME_VIEW.with(|v| v.borrow().clone()).or_else(|| {
            let vc = (view_controller as *mut AnyObject).as_ref()?;
            let root: *mut AnyObject = msg_send![vc, view];
            let root = root.as_ref()?;
            let frame = CGRect {
                origin: CGPoint {
                    x: -1000.0,
                    y: -1000.0,
                },
                size: CGSize {
                    width: 10.0,
                    height: 10.0,
                },
            };
            let alloc: Allocated<AnyObject> = msg_send![view_class, alloc];
            let view: Retained<AnyObject> = msg_send![alloc, initWithFrame: frame];
            let () = msg_send![root, addSubview: &*view];
            VOLUME_VIEW.with(|v| *v.borrow_mut() = Some(view.clone()));
            Some(view)
        })?;
        // The slider may sit deeper than the first level, depending on the iOS version.
        find_subview(&volume_view, slider_class, 3)
    }
}

/// The first view of `class` under `view`, searching `depth` levels down.
/// SAFETY (caller): main thread, `view` is a live UIView.
unsafe fn find_subview(
    view: &AnyObject,
    class: &AnyClass,
    depth: u8,
) -> Option<Retained<AnyObject>> {
    unsafe {
        let subviews: *mut AnyObject = msg_send![view, subviews];
        let subviews = subviews.as_ref()?;
        let count: usize = msg_send![subviews, count];
        for i in 0..count {
            let sub: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
            let Some(sub) = sub.as_ref() else { continue };
            let found: bool = msg_send![sub, isKindOfClass: class];
            if found {
                return Retained::retain(sub as *const AnyObject as *mut AnyObject);
            }
            if depth > 1
                && let Some(deeper) = find_subview(sub, class, depth - 1)
            {
                return Some(deeper);
            }
        }
        None
    }
}

/// The system volume, 0–1, as the audio session reports it (it follows the
/// volume buttons too). Main thread only.
pub fn volume(view_controller: *mut c_void) -> Option<f32> {
    // SAFETY: main thread; standard AVAudioSession call, then a live UISlider.
    unsafe {
        // Create the hidden volume view now, so its slider is ready when the
        // player first changes the volume.
        let slider = volume_slider(view_controller);
        if let Some(session_class) = AnyClass::get(c"AVAudioSession") {
            let session: *mut AnyObject = msg_send![session_class, sharedInstance];
            if let Some(session) = session.as_ref() {
                let value: f32 = msg_send![session, outputVolume];
                return Some(value);
            }
        }
        let value: f32 = msg_send![&*slider?, value];
        Some(value)
    }
}

/// Set the system volume, 0–1. Main thread only.
pub fn set_volume(view_controller: *mut c_void, value: f32) {
    // UIControlEventValueChanged
    const VALUE_CHANGED: usize = 1 << 12;
    // SAFETY: main thread; the slider is a live UISlider.
    unsafe {
        let Some(slider) = volume_slider(view_controller) else {
            log::warn!("system volume: no MPVolumeView slider");
            return;
        };
        let value = value.clamp(0.0, 1.0);
        let () = msg_send![&*slider, setValue: value, animated: false];
        let () = msg_send![&*slider, sendActionsForControlEvents: VALUE_CHANGED];
    }
}

/// Stop the screen from locking by itself (`false`: back to normal).
/// Main thread only.
pub fn keep_awake(on: bool) {
    // SAFETY: standard UIApplication calls, on the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, setIdleTimerDisabled: on];
        }
    }
}

/// Ask iOS for up to 25 more seconds in the background. Main thread only.
pub fn stay_awake() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    // SAFETY (both blocks): UIApplication calls with valid arguments; ending a
    // task that has ended already is allowed, and may happen on any thread.
    fn end(task: &AtomicUsize) {
        let id = task.swap(0, Ordering::SeqCst); // 0: UIBackgroundTaskInvalid
        if id != 0 {
            unsafe {
                let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
                let () = msg_send![app, endBackgroundTask: id];
            }
        }
    }
    let task = Arc::new(AtomicUsize::new(0));
    let expired = task.clone();
    // iOS stops the app for good if a task is still open when time is up.
    let handler = block2::RcBlock::new(move || end(&expired));
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let id: usize = msg_send![app, beginBackgroundTaskWithExpirationHandler: &*handler];
        task.store(id, Ordering::SeqCst);
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(25)).await;
        end(&task);
    });
}

/// Leave this folder out of iCloud and computer backups.
pub fn exclude_from_backup(dir: &std::path::Path) {
    use objc2_foundation::NSString;
    let path = NSString::from_str(&dir.to_string_lossy());
    let key = NSString::from_str("NSURLIsExcludedFromBackupKey");
    // SAFETY: Foundation calls with valid arguments; a null error is allowed.
    let ok: bool = unsafe {
        let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: &*path];
        let yes: *mut AnyObject = msg_send![class!(NSNumber), numberWithBool: true];
        let error: *mut *mut AnyObject = std::ptr::null_mut();
        msg_send![url, setResourceValue: yes, forKey: &*key, error: error]
    };
    if !ok {
        log::warn!("downloads: folder not excluded from backups");
    }
}
