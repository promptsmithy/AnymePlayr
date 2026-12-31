//! WebKit content rule lists (macOS and iOS): compile them, and attach them to
//! the site view. The shell never gets them.

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSError, NSString};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use tauri::{AppHandle, Runtime};

const PREFIX: &str = "anymeplayr-";

thread_local! {
    /// Compiled lists by name. Main thread only, like everything WebKit.
    static LISTS: RefCell<HashMap<String, Retained<WKContentRuleList>>> = RefCell::default();
}

/// Compile `json` as `id`, or with `None` get the list compiled as `id`
/// earlier (WebKit keeps them on disk). False if that failed.
pub async fn load<R: Runtime>(app: &AppHandle<R>, id: String, json: Option<String>) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let queued = app.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let name = NSString::from_str(&id);
        let compiling = json.is_some();
        let tx = Cell::new(Some(tx));
        // WebKit calls this on the main thread.
        let done = RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            // SAFETY: both are valid or null for the duration of the call.
            let (list, err) = unsafe { (Retained::retain(list), err.as_ref()) };
            let ok = list.is_some();
            if let Some(list) = list {
                LISTS.with(|l| l.borrow_mut().insert(id.clone(), list));
            } else if compiling {
                log::error!("adblock: compiling {id}: {err:?}");
            }
            if let Some(tx) = tx.take() {
                let _ = tx.send(ok);
            }
        });
        // SAFETY: main thread, and no argument is null.
        unsafe {
            let Some(store) = WKContentRuleListStore::defaultStore(mtm) else {
                return;
            };
            match json {
                Some(json) => store
                    .compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                        Some(&name),
                        Some(&NSString::from_str(&json)),
                        Some(&done),
                    ),
                None => store
                    .lookUpContentRuleListForIdentifier_completionHandler(Some(&name), Some(&done)),
            }
        }
    });
    queued.is_ok() && rx.await.unwrap_or(false)
}

/// Use exactly these loaded lists in the site view, and delete AnymePlayr's other
/// compiled lists unless `ids` is empty (blocking turned off, maybe briefly).
pub fn activate<R: Runtime>(app: &AppHandle<R>, ids: Vec<String>) {
    let result = crate::site::with_configuration(app, move |config| {
        let started = std::time::Instant::now();
        LISTS.with(|l| {
            let mut lists = l.borrow_mut();
            lists.retain(|id, _| ids.contains(id));
            // SAFETY: main thread (the closure's contract).
            unsafe {
                let controller = config.userContentController();
                controller.removeAllContentRuleLists();
                for list in lists.values() {
                    controller.addContentRuleList(list);
                }
            }
        });
        log::info!(
            "adblock: {} rule lists in use, set in {:?}",
            ids.len(),
            started.elapsed()
        );
        if !ids.is_empty() {
            delete_others(ids);
        }
    });
    if let Err(e) = result {
        log::error!("adblock: {e}");
    }
}

fn delete_others(keep: Vec<String>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: main thread; WebKit passes a valid array or null.
    unsafe {
        let Some(store) = WKContentRuleListStore::defaultStore(mtm) else {
            return;
        };
        let store2 = store.clone();
        let done = RcBlock::new(move |names: *mut NSArray<NSString>| {
            let Some(names) = names.as_ref() else { return };
            let ignore = RcBlock::new(|_: *mut NSError| {});
            for name in names.iter() {
                let id = name.to_string();
                if id.starts_with(PREFIX) && !keep.contains(&id) {
                    store2.removeContentRuleListForIdentifier_completionHandler(
                        Some(&name),
                        Some(&ignore),
                    );
                }
            }
        });
        store.getAvailableContentRuleListIdentifiers(Some(&done));
    }
}
