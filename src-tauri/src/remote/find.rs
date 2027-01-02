//! Finds computers that run AnymePlayr with its remote turned on, through
//! Apple's own Bonjour. Only AnymePlayr announces this kind of service, so
//! nothing else in the network shows up.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const KIND: &CStr = c"_anymeplayr._tcp";
/// The user said no to "find devices on your local network".
const DENIED: i32 = -65570;
const ADD: u32 = 2;
const AGAIN: Duration = Duration::from_secs(2);

type Service = *mut c_void;
type OnBrowse =
    extern "C" fn(Service, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type OnResolve = extern "C" fn(
    Service,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

// dns_sd.h and poll.h, both in the system library.
unsafe extern "C" {
    fn DNSServiceBrowse(
        out: *mut Service,
        flags: u32,
        interface: u32,
        kind: *const c_char,
        domain: *const c_char,
        then: OnBrowse,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        out: *mut Service,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        then: OnResolve,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: Service) -> c_int;
    fn DNSServiceProcessResult(service: Service) -> i32;
    fn DNSServiceRefDeallocate(service: Service);
    fn poll(fds: *mut PollFd, count: u32, timeout: c_int) -> c_int;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// A running question to Bonjour. Ends when dropped.
struct Question(Service);

impl Question {
    /// Waits up to `ms` for answers; the callbacks run in here.
    fn wait(&self, ms: c_int) -> Result<(), i32> {
        // SAFETY: the service is alive until `self` is dropped, and the
        // context of its callbacks outlives `self` (see the callers).
        unsafe {
            let mut fd = PollFd {
                fd: DNSServiceRefSockFD(self.0),
                events: 1,
                revents: 0,
            };
            if poll(&mut fd, 1, ms) > 0 {
                match DNSServiceProcessResult(self.0) {
                    0 => {}
                    e => return Err(e),
                }
            }
        }
        Ok(())
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        // SAFETY: made by DNSServiceBrowse or DNSServiceResolve, freed once.
        unsafe { DNSServiceRefDeallocate(self.0) }
    }
}

#[derive(Default)]
struct Seen {
    error: i32,
    /// Came or went: name, domain, network.
    changes: Vec<(bool, CString, CString, u32)>,
}

extern "C" fn on_browse(
    _: Service,
    flags: u32,
    interface: u32,
    error: i32,
    name: *const c_char,
    _: *const c_char,
    domain: *const c_char,
    context: *mut c_void,
) {
    // SAFETY: `context` is the `Seen` given to DNSServiceBrowse, used by this
    // thread only; the texts are valid during the call.
    unsafe {
        let seen = &mut *context.cast::<Seen>();
        if error != 0 {
            seen.error = error;
            return;
        }
        let text = |t: *const c_char| CStr::from_ptr(t).to_owned();
        let came = flags & ADD != 0;
        seen.changes
            .push((came, text(name), text(domain), interface));
    }
}

extern "C" fn on_resolve(
    _: Service,
    _: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    host: *const c_char,
    port: u16,
    size: u16,
    text: *const u8,
    context: *mut c_void,
) {
    if error != 0 {
        return;
    }
    // SAFETY: as in `on_browse`; `text` has `size` bytes.
    unsafe {
        let host = CStr::from_ptr(host).to_string_lossy().into_owned();
        let text = match size {
            0 => &[],
            n => std::slice::from_raw_parts(text, n as usize),
        };
        *context.cast::<Option<(String, u16, String)>>() =
            Some((host, u16::from_be(port), id_in(text)));
    }
}

/// The value of `id` in a service's notes: length, `key=value`, and so on.
fn id_in(mut text: &[u8]) -> String {
    while let Some((n, rest)) = text.split_first() {
        let (one, rest) = rest.split_at((*n as usize).min(rest.len()));
        if let Some(id) = one.strip_prefix(b"id=") {
            let id = String::from_utf8_lossy(id);
            return id.chars().filter(char::is_ascii_hexdigit).collect();
        }
        text = rest;
    }
    String::new()
}

fn resolve(name: &CStr, domain: &CStr, interface: u32) -> Option<Place> {
    let mut answer: Option<(String, u16, String)> = None;
    let slot = &raw mut answer;
    let mut service: Service = std::ptr::null_mut();
    // SAFETY: the texts are only read during the call, and `answer` outlives
    // `question`, which is dropped before it's read.
    let question = unsafe {
        let error = DNSServiceResolve(
            &mut service,
            0,
            interface,
            name.as_ptr(),
            KIND.as_ptr(),
            domain.as_ptr(),
            on_resolve,
            slot.cast(),
        );
        (error == 0).then(|| Question(service))?
    };
    let end = Instant::now() + Duration::from_millis(1500);
    // SAFETY: written only inside `wait`, on this thread.
    while unsafe { (*slot).is_none() } && Instant::now() < end {
        question.wait(300).ok()?;
    }
    drop(question);
    let (host, port, id) = answer?;
    Some(Place {
        id,
        name: anymeplayr_core::remote::clean_name(&name.to_string_lossy()),
        host: host.trim_end_matches('.').into(),
        port,
    })
}

type Entry = (CString, CString, u32, Option<Place>);

/// Each computer once.
fn places(list: &[Entry]) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for p in list.iter().filter_map(|l| l.3.as_ref()) {
        if places.iter().all(|q| q.id != p.id) {
            places.push(p.clone());
        }
    }
    places
}

/// Searches until `stop`; `found` gets the whole list whenever it changes.
/// Blocks: for a thread of its own.
pub fn browse(stop: &Arc<AtomicBool>, mut found: impl FnMut(&[Place])) -> Result<(), String> {
    let explain = |e: i32| match e {
        DENIED => "local network".to_string(),
        e => format!("Couldn't search ({e})."),
    };
    let seen: *mut Seen = Box::into_raw(Box::default());
    struct Free(*mut Seen);
    impl Drop for Free {
        fn drop(&mut self) {
            // SAFETY: from Box::into_raw, after the question has ended.
            drop(unsafe { Box::from_raw(self.0) });
        }
    }
    let _free = Free(seen);
    let mut service: Service = std::ptr::null_mut();
    // SAFETY: `seen` is freed after `question` ends (drop order).
    let question = unsafe {
        let error = DNSServiceBrowse(
            &mut service,
            0,
            0,
            KIND.as_ptr(),
            std::ptr::null(),
            on_browse,
            seen.cast(),
        );
        if error != 0 {
            return Err(explain(error));
        }
        Question(service)
    };
    // One computer can answer on several networks (Wi-Fi and cable). Without a
    // place: it didn't say where it is yet.
    let mut list: Vec<Entry> = Vec::new();
    let mut asked = Instant::now();
    while !stop.load(Relaxed) {
        question.wait(400).map_err(explain)?;
        // SAFETY: only this thread uses it, and not inside `wait` now.
        let now = unsafe { std::mem::take(&mut *seen) };
        if now.error != 0 {
            return Err(explain(now.error));
        }
        // One that crashed is remembered for a while, and answers only once
        // it's back: ask again.
        let again = asked.elapsed() > AGAIN && list.iter().any(|l| l.3.is_none());
        if now.changes.is_empty() && !again {
            continue;
        }
        for (came, name, domain, interface) in now.changes {
            list.retain(|(n, _, i, _)| *n != name || *i != interface);
            if came {
                list.push((name, domain, interface, None));
            }
        }
        found(&places(&list));
        // The newest first, and shown at once: one that's gone takes a while.
        for at in (0..list.len()).rev() {
            let (name, domain, interface, place) = &mut list[at];
            if place.is_none() && !stop.load(Relaxed) {
                *place = resolve(name, domain, *interface);
                if place.is_some() {
                    found(&places(&list));
                }
            }
        }
        asked = Instant::now();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_in_the_notes() {
        assert_eq!(id_in(b"\x03v=1\x07id=ab12"), "ab12");
        assert_eq!(id_in(b"\x09id=ab"), "ab");
        assert_eq!(id_in(b"\0"), "");
    }
}
