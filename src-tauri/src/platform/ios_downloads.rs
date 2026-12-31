//! Downloads by iOS itself (a background `NSURLSession`): they go on while
//! AnymePlayr is suspended, and iOS wakes the app when they're done.
//!
//! One task per piece. A finished piece is a file named after its key in
//! `dir`; `downloads.rs` joins them. Tasks outlive the app's process, so what
//! is under way is asked from iOS at the start.

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, class, define_class, msg_send, sel};
use objc2_foundation::{
    NSArray, NSBundle, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL,
    NSURLRequestCachePolicy, NSURLSession, NSURLSessionConfiguration, NSURLSessionDelegate,
    NSURLSessionDownloadDelegate, NSURLSessionDownloadTask, NSURLSessionTask,
    NSURLSessionTaskDelegate,
};
use tokio::sync::Notify;

pub struct Job {
    pub key: String,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
}

/// Why a piece failed: the HTTP status, or 0 if there was no answer.
pub struct Failure {
    pub status: u16,
    pub reason: String,
}

struct State {
    session: Retained<NSURLSession>,
    dir: PathBuf,
    /// Keys of the tasks iOS has.
    known: Mutex<HashSet<String>>,
    failed: Mutex<HashMap<String, Failure>>,
    changed: Notify,
    /// Called when iOS woke the app and has told it everything.
    events_done: Box<dyn Fn() + Send + Sync>,
}
// SAFETY: NSURLSession may be used from any thread; the rest already is Sync.
unsafe impl Send for State {}
unsafe impl Sync for State {}

static STATE: OnceLock<State> = OnceLock::new();

type Handler = RcBlock<dyn Fn()>;
struct Waiting(Handler);
// SAFETY: only called on the main thread (`release_app`).
unsafe impl Send for Waiting {}
/// iOS's "you may suspend me again", while it has the app awake.
static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

define_class!(
    // SAFETY: NSObject has no subclassing rules, and there's no Drop.
    #[unsafe(super(NSObject))]
    #[name = "AnymePlayrDownloadDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSURLSessionDelegate for Delegate {
        #[unsafe(method(URLSessionDidFinishEventsForBackgroundURLSession:))]
        fn finished_events(&self, _session: &NSURLSession) {
            if let Some(s) = STATE.get() {
                (s.events_done)();
            }
        }
    }

    unsafe impl NSURLSessionTaskDelegate for Delegate {
        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn completed(&self, _: &NSURLSession, task: &NSURLSessionTask, error: Option<&NSError>) {
            // NSURLErrorCancelled: paused, or the app was closed by hand.
            const CANCELLED: isize = -999;
            let (Some(s), Some(key)) = (STATE.get(), key_of(task)) else {
                return;
            };
            if let Some(e) = error
                && e.code() != CANCELLED
            {
                s.fail(&key, 0, e.localizedDescription().to_string());
            }
            s.known.lock().unwrap().remove(&key);
            s.changed.notify_waiters();
        }
    }

    unsafe impl NSURLSessionDownloadDelegate for Delegate {
        #[unsafe(method(URLSession:downloadTask:didFinishDownloadingToURL:))]
        fn downloaded(&self, _: &NSURLSession, task: &NSURLSessionDownloadTask, file: &NSURL) {
            let (Some(s), Some(key)) = (STATE.get(), key_of(task)) else {
                return;
            };
            let status = task
                .response()
                .and_then(|r| r.downcast::<NSHTTPURLResponse>().ok())
                .map_or(0, |r| r.statusCode() as u16);
            if !(200..300).contains(&status) {
                s.fail(&key, status, format!("HTTP {status}"));
                return;
            }
            // iOS deletes its file when this returns.
            let from = file.path().map(|p| PathBuf::from(p.to_string()));
            let moved = from
                .ok_or_else(|| std::io::ErrorKind::NotFound.into())
                .and_then(|f| fs::rename(f, s.dir.join(&key)));
            if let Err(e) = moved {
                s.fail(&key, 0, e.to_string());
            }
        }
    }
);

impl State {
    fn fail(&self, key: &str, status: u16, reason: String) {
        let failure = Failure { status, reason };
        self.failed.lock().unwrap().insert(key.into(), failure);
    }
}

/// Our name for a task, checked: it becomes a file name.
fn key_of(task: &NSURLSessionTask) -> Option<String> {
    let key = task.taskDescription()?.to_string();
    let ok = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    ok.then_some(key)
}

extern "C-unwind" fn handle_events(
    _delegate: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    _session: *mut AnyObject,
    done: &DynBlock<dyn Fn()>,
) {
    log::info!("downloads: iOS woke AnymePlayr");
    *WAITING.lock().unwrap() = Some(Waiting(done.copy()));
}

/// Have iOS hand us its completion handler when it wakes the app. tao's app
/// delegate has no such method, so add it. Main thread, once.
pub fn hook_app_delegate() {
    const TYPES: &CStr = c"v@:@@@?";
    // SAFETY: the function has the signature that UIKit documents for this
    // selector, and TYPES describes it. The delegate is alive (it is the app's).
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let Some(app) = app.as_ref() else { return };
        let delegate: *mut AnyObject = msg_send![app, delegate];
        let Some(delegate) = delegate.as_ref() else {
            return;
        };
        let class = delegate.class() as *const AnyClass as *mut AnyClass;
        let f: extern "C-unwind" fn(
            &AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            &DynBlock<dyn Fn()>,
        ) = handle_events;
        let imp: Imp = std::mem::transmute(f);
        let selector = sel!(application:handleEventsForBackgroundURLSession:completionHandler:);
        if !objc2::ffi::class_addMethod(class, selector, imp, TYPES.as_ptr()).as_bool() {
            log::warn!("downloads: iOS can't tell AnymePlayr when it's done");
        }
    }
}

/// Tell iOS the app has finished what it was woken for. Main thread only.
pub fn release_app() {
    if let Some(Waiting(done)) = WAITING.lock().unwrap().take() {
        log::info!("downloads: done for now, AnymePlayr may sleep");
        done.call(());
    }
}

/// Connect to iOS's downloads, once. `connections` per server.
pub async fn start(
    dir: PathBuf,
    connections: usize,
    events_done: impl Fn() + Send + Sync + 'static,
) {
    if let Err(e) = fs::create_dir_all(&dir) {
        log::error!("downloads: {}: {e}", dir.display());
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let bundle = NSBundle::mainBundle().bundleIdentifier();
        let name = bundle.map_or("anymeplayr".into(), |b| b.to_string());
        let name = NSString::from_str(&format!("{name}.downloads"));
        let config = NSURLSessionConfiguration::backgroundSessionConfigurationWithIdentifier(&name);
        config.setHTTPMaximumConnectionsPerHost(connections as isize);
        config.setHTTPShouldSetCookies(false);
        config.setURLCache(None);
        config.setTimeoutIntervalForResource(24.0 * 3600.0);
        // SAFETY: a plain NSObject subclass without instance variables.
        let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
        // SAFETY: no queue: the session makes its own serial one.
        let session = unsafe {
            NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
                &config,
                Some(ProtocolObject::from_ref(&*delegate)),
                None,
            )
        };
        let state = State {
            session,
            dir,
            known: Mutex::default(),
            failed: Mutex::default(),
            changed: Notify::new(),
            events_done: Box::new(events_done),
        };
        if STATE.set(state).is_err() {
            return;
        }
        let tx = Mutex::new(Some(tx));
        tasks(move |all| {
            if let Some(s) = STATE.get() {
                s.known
                    .lock()
                    .unwrap()
                    .extend(all.iter().filter_map(|t| key_of(t)));
            }
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(all.len());
            }
        });
    }
    if let Ok(n) = rx.await
        && n > 0
    {
        log::info!("downloads: iOS still has {n} pieces to get");
    }
}

fn tasks(f: impl Fn(Vec<Retained<NSURLSessionTask>>) + Send + 'static) {
    let Some(s) = STATE.get() else { return };
    let block = RcBlock::new(move |all: std::ptr::NonNull<NSArray<NSURLSessionTask>>| {
        // SAFETY: valid for the duration of the call.
        f(unsafe { all.as_ref() }.to_vec());
    });
    // SAFETY: the closure is Send.
    unsafe { s.session.getAllTasksWithCompletionHandler(&block) };
}

/// Where the piece will be when it's there.
pub fn file(key: &str) -> Option<PathBuf> {
    STATE.get().map(|s| s.dir.join(key))
}

/// Hand pieces to iOS, except the ones it has and the finished ones.
pub fn add(jobs: Vec<Job>) {
    let Some(s) = STATE.get() else { return };
    for job in jobs {
        if s.dir.join(&job.key).is_file() || !s.known.lock().unwrap().insert(job.key.clone()) {
            continue;
        }
        s.failed.lock().unwrap().remove(&job.key);
        let Some(url) = NSURL::URLWithString(&NSString::from_str(&job.url)) else {
            s.fail(&job.key, 400, "a broken address".into());
            continue;
        };
        let request = NSMutableURLRequest::requestWithURL(&url);
        request.setCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
        for (name, value) in &job.headers {
            request.setValue_forHTTPHeaderField(
                Some(&NSString::from_str(value)),
                &NSString::from_str(name),
            );
        }
        let task = s.session.downloadTaskWithRequest(&request);
        task.setTaskDescription(Some(&NSString::from_str(&job.key)));
        task.resume();
    }
}

pub fn has(key: &str) -> bool {
    STATE
        .get()
        .is_some_and(|s| s.known.lock().unwrap().contains(key))
}

pub fn take_failure(key: &str) -> Option<Failure> {
    STATE.get()?.failed.lock().unwrap().remove(key)
}

/// Wait until some piece is done or has failed (or a little while).
pub async fn changed() {
    if let Some(s) = STATE.get() {
        let _ = tokio::time::timeout(Duration::from_secs(1), s.changed.notified()).await;
    }
}

/// Stop the tasks whose key isn't wanted; `files`: also delete their pieces.
pub fn stop(wanted: impl Fn(&str) -> bool + Send + 'static, files: bool) {
    let Some(s) = STATE.get() else { return };
    s.known.lock().unwrap().retain(|k| wanted(k));
    s.failed.lock().unwrap().retain(|k, _| wanted(k));
    if files {
        for entry in fs::read_dir(&s.dir).into_iter().flatten().flatten() {
            if !entry.file_name().to_str().is_some_and(&wanted) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    tasks(move |all| {
        for t in all {
            // Wanted again since (paused and continued)? Then let it go on.
            let keep = key_of(&t).is_some_and(|k| {
                let known = |s: &State| s.known.lock().unwrap().contains(&k);
                wanted(&k) || STATE.get().is_some_and(known)
            });
            if !keep {
                t.cancel();
            }
        }
    });
}
