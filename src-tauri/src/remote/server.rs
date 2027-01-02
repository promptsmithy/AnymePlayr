//! The computer's side: waits for phones in the home network.

use super::secure::{self, Code, Half, Key, Res, Seal, Side, random};
use super::{Answer, Greeting, HANDSHAKE, Hello, PORT, PULSE, SILENCE, TYPING};
use anymeplayr_core::remote::{Command, State, clean_name, is_home};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Runtime, Webview};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::views::SHELL;

const MOST_PHONES: usize = 20;
const MOST_LINKS: usize = 8;
/// Pairings started in `TRIES_IN` before the computer stops showing codes.
const TRIES: usize = 6;
const TRIES_IN: Duration = Duration::from_secs(600);

#[derive(Clone, Serialize, Deserialize)]
struct Phone {
    id: String,
    name: String,
    #[serde(with = "super::key_text")]
    key: Key,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// This computer's id: random, only to recognise it.
    id: String,
    phones: Vec<Phone>,
}

/// What the server needs from the app, so that it can be tested without one.
trait Host: Send + Sync + 'static {
    /// Show the code, or take it away.
    fn code(&self, code: Option<(Code, &str)>);
    fn command(&self, command: Command);
    /// The paired or connected phones changed.
    fn changed(&self);
    fn save(&self, saved: &Saved);
}

/// For the log. Never a name or an address.
fn log_line(text: &str) {
    crate::helplog::line(&format!("remote: {text}"));
}

struct Shared {
    host: Box<dyn Host>,
    name: String,
    saved: Mutex<Saved>,
    state: watch::Sender<Option<State>>,
    connected: Mutex<Vec<String>>,
    tries: Mutex<Vec<Instant>>,
    pairing: tokio::sync::Mutex<()>,
}

impl Shared {
    fn phone(&self, id: &str) -> Option<Phone> {
        let saved = self.saved.lock().unwrap();
        saved.phones.iter().find(|p| p.id == id).cloned()
    }

    fn may_try(&self) -> bool {
        let mut tries = self.tries.lock().unwrap();
        tries.retain(|t| t.elapsed() < TRIES_IN);
        if tries.len() >= TRIES {
            return false;
        }
        tries.push(Instant::now());
        true
    }

    async fn serve<S: AsyncRead + AsyncWrite + Unpin>(&self, mut link: S) -> Res<()> {
        let greeting = Greeting {
            anymeplayr: 1,
            id: self.saved.lock().unwrap().id.clone(),
            name: self.name.clone(),
        };
        let json = |v: &_| serde_json::to_vec(v).map_err(|e: serde_json::Error| e.to_string());
        let greeting = serde_json::to_vec(&greeting).map_err(|e| e.to_string())?;
        secure::write(&mut link, &greeting).await?;
        let late = |_| "no answer".to_string();
        let hello = timeout(HANDSHAKE, secure::read(&mut link)).await;
        let hello: Hello =
            serde_json::from_slice(&hello.map_err(late)??).map_err(|e| e.to_string())?;
        match hello {
            Hello::Pair { key, name } => {
                let theirs = B64.decode(key).map_err(|e| e.to_string())?;
                let free = self.pairing.try_lock();
                let Some(_one) = free.ok().filter(|_| self.may_try()) else {
                    log_line("a phone had to wait before pairing");
                    return secure::write(&mut link, &json(&Answer::Busy)?).await;
                };
                let half = Half::new()?;
                secure::write(&mut link, &json(&Answer::Key(B64.encode(&half.public)))?).await?;
                let name = clean_name(&name);
                let code = secure::new_code()?;
                self.host.code(Some((code, &name)));
                // Takes the code away however this ends.
                struct Hide<'a>(&'a dyn Host);
                impl Drop for Hide<'_> {
                    fn drop(&mut self) {
                        self.0.code(None);
                    }
                }
                let _hide = Hide(&*self.host);
                let key = half.pair(&mut link, Side::Computer, &theirs, code);
                let key = timeout(TYPING, key).await.map_err(late).and_then(|k| k);
                log_line(if key.is_ok() {
                    "a phone is paired"
                } else {
                    "a phone didn't pair: wrong code, or none"
                });
                let key = key?;
                self.tries.lock().unwrap().clear();
                let mut saved = self.saved.lock().unwrap();
                saved.phones.push(Phone {
                    id: secure::phone_id(&key),
                    name,
                    key,
                });
                let extra = saved.phones.len().saturating_sub(MOST_PHONES);
                saved.phones.drain(..extra);
                self.host.save(&saved);
                drop(saved);
                self.host.changed();
                Ok(())
            }
            Hello::Open { id, nonce } => {
                let Some(phone) = self.phone(&id) else {
                    log_line("a phone that isn't paired anymore");
                    return secure::write(&mut link, &json(&Answer::Unknown)?).await;
                };
                let theirs = B64.decode(nonce).map_err(|e| e.to_string())?;
                let mine: [u8; 32] = random()?;
                secure::write(&mut link, &json(&Answer::Nonce(B64.encode(mine)))?).await?;
                let mut from = Seal::new(&phone.key, Side::Phone, &theirs, &mine)?;
                let to = Seal::new(&phone.key, Side::Computer, &theirs, &mine)?;
                // Its first message proves that it has the key.
                let first = from.receive::<_, Command>(&mut link);
                timeout(HANDSHAKE, first).await.map_err(late)??;
                self.connected.lock().unwrap().push(id.clone());
                self.host.changed();
                struct Gone<'a>(&'a Shared, String);
                impl Drop for Gone<'_> {
                    fn drop(&mut self) {
                        let mut all = self.0.connected.lock().unwrap();
                        if let Some(at) = all.iter().position(|id| *id == self.1) {
                            all.remove(at);
                        }
                        drop(all);
                        self.0.host.changed();
                    }
                }
                let _gone = Gone(self, id.clone());
                log_line("a phone is connected");
                let since = Instant::now();
                let presses = AtomicU32::new(0);
                let (read, write) = tokio::io::split(link);
                let end = tokio::select! {
                    end = self.listen(read, from, &id, &presses) => end,
                    end = self.tell(write, to, &id) => end,
                };
                log_line(&format!(
                    "the phone is gone after {} s and {} commands{}",
                    since.elapsed().as_secs(),
                    presses.into_inner(),
                    match &end {
                        Err(e) if e == "silence" => ", it went silent",
                        _ => "",
                    }
                ));
                end
            }
        }
    }

    async fn listen<S: AsyncRead + Unpin>(
        &self,
        mut link: S,
        mut from: Seal,
        id: &str,
        presses: &AtomicU32,
    ) -> Res<()> {
        loop {
            let command = from.receive::<_, Command>(&mut link);
            let command = timeout(SILENCE, command).await.map_err(|_| "silence")??;
            if self.phone(id).is_none() {
                return Ok(());
            }
            if let Some(c) = command.checked().filter(|c| *c != Command::Here) {
                presses.fetch_add(1, Relaxed);
                self.host.command(c);
            }
        }
    }

    async fn tell<S: AsyncWrite + Unpin>(&self, mut link: S, mut to: Seal, id: &str) -> Res<()> {
        let mut state = self.state.subscribe();
        loop {
            let now = state.borrow_and_update().clone();
            to.send(&mut link, &now).await?;
            // Also now and then without a change, to see that it's still there.
            if let Ok(Err(_)) = timeout(PULSE, state.changed()).await {
                return Ok(());
            }
            if self.phone(id).is_none() {
                return Ok(());
            }
        }
    }

    async fn run(self: Arc<Self>, listener: TcpListener) {
        let mut links = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = links.join_next() => {}
                new = listener.accept() => {
                    let Ok((link, from)) = new else {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    };
                    if !is_home(from.ip()) || links.len() >= MOST_LINKS {
                        continue;
                    }
                    let _ = link.set_nodelay(true);
                    let this = self.clone();
                    links.spawn(async move { this.serve::<TcpStream>(link).await });
                }
            }
        }
    }
}

/// Tells the network "AnymePlayr is here" until it's dropped.
struct Announced(mdns_sd::ServiceDaemon, String);

impl Announced {
    fn new(name: &str, id: &str, port: u16) -> Result<Self, mdns_sd::Error> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        let host = format!("anymeplayr-{}.local.", &id[..8]);
        let notes = [("id", id)];
        let service = mdns_sd::ServiceInfo::new(
            "_anymeplayr._tcp.local.",
            name,
            &host,
            "",
            port,
            &notes[..],
        )?
        .enable_addr_auto();
        let full = service.get_fullname().to_string();
        daemon.register(service)?;
        Ok(Self(daemon, full))
    }
}

impl Drop for Announced {
    fn drop(&mut self) {
        if let Ok(done) = self.0.unregister(&self.1) {
            let _ = done.recv_timeout(Duration::from_millis(500));
        }
        let _ = self.0.shutdown();
    }
}

struct Running {
    task: tauri::async_runtime::JoinHandle<()>,
    port: u16,
    announced: Option<Announced>,
}

#[derive(Default)]
pub struct Server {
    shared: Mutex<Option<Arc<Shared>>>,
    running: tokio::sync::Mutex<Option<Running>>,
}

struct App<R: Runtime>(AppHandle<R>);

#[derive(Clone, Serialize)]
struct ShownCode<'a> {
    code: String,
    name: &'a str,
}

impl<R: Runtime> Host for App<R> {
    fn code(&self, code: Option<(Code, &str)>) {
        let shown = code.map(|(code, name)| ShownCode {
            code: code.map(|d| d.to_string()).concat(),
            name,
        });
        let _ = self.0.emit_to(SHELL, "remote-code", shown);
    }
    fn command(&self, command: Command) {
        let _ = self.0.emit_to(SHELL, "remote", command);
    }
    fn changed(&self) {
        let _ = self.0.emit_to(SHELL, "remote-phones", ());
    }
    fn save(&self, saved: &Saved) {
        let done = super::file(&self.0, "remote-phones.json").and_then(|f| super::store(&f, saved));
        if let Err(e) = done {
            crate::helplog::line(&format!("remote: phones not saved: {e}"));
        }
    }
}

/// What the computer is called in its network.
fn computer_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    let name = {
        unsafe extern "C" {
            fn gethostname(name: *mut std::ffi::c_char, size: usize) -> i32;
        }
        let mut name = [0u8; 256];
        // SAFETY: one byte less than there is, so it ends with a zero.
        unsafe { gethostname(name.as_mut_ptr().cast(), 255) };
        let name = std::ffi::CStr::from_bytes_until_nul(&name).unwrap_or_default();
        name.to_string_lossy()
            .trim_end_matches(".local")
            .to_string()
    };
    match clean_name(&name) {
        n if n.is_empty() => "Computer".into(),
        n => n,
    }
}

impl Server {
    fn shared<R: Runtime>(&self, app: &AppHandle<R>) -> Res<Arc<Shared>> {
        let mut shared = self.shared.lock().unwrap();
        if let Some(s) = &*shared {
            return Ok(s.clone());
        }
        let host = App(app.clone());
        let mut saved: Saved = super::load(&super::file(app, "remote-phones.json")?);
        if saved.id.len() != 24 || !saved.id.is_ascii() {
            saved.id = secure::phone_id(&random()?);
            host.save(&saved);
        }
        let new = Arc::new(Shared {
            host: Box::new(host),
            name: computer_name(),
            saved: Mutex::new(saved),
            state: watch::channel(None).0,
            connected: Mutex::default(),
            tries: Mutex::default(),
            pairing: tokio::sync::Mutex::default(),
        });
        *shared = Some(new.clone());
        Ok(new)
    }
}

#[tauri::command]
pub async fn remote_set<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, on: bool) -> Res<()> {
    super::from_shell(&webview)?;
    let server = app.state::<Server>();
    let mut running = server.running.lock().await;
    if running.is_some() == on {
        return Ok(());
    }
    if let Some(old) = running.take() {
        old.task.abort();
        // Says goodbye to the network, which takes a moment.
        let _ = tauri::async_runtime::spawn_blocking(move || drop(old.announced)).await;
        return Ok(());
    }
    let shared = server.shared(&app)?;
    let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
            .await
            .map_err(|e| format!("The remote couldn't start: {e}"))?,
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let id = shared.saved.lock().unwrap().id.clone();
    let announced = Announced::new(&shared.name, &id, port);
    if let Err(e) = &announced {
        crate::helplog::line(&format!("remote: not announced: {e}"));
    }
    crate::helplog::line("remote: on");
    *running = Some(Running {
        task: tauri::async_runtime::spawn(shared.run(listener)),
        port,
        announced: announced.ok(),
    });
    Ok(())
}

#[derive(Serialize)]
pub struct Status {
    on: bool,
    name: String,
    /// For typing it on the phone.
    address: Option<String>,
    phones: Vec<ShownPhone>,
}

#[derive(Serialize)]
struct ShownPhone {
    id: String,
    name: String,
    connected: bool,
}

/// This computer's address at home. Nothing is sent: the system only picks
/// the way it would take.
fn home_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if is_home(ip.into()) => Some(ip),
        _ => None,
    }
}

#[tauri::command]
pub async fn remote_status<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Res<Status> {
    super::from_shell(&webview)?;
    let server = app.state::<Server>();
    let port = server.running.lock().await.as_ref().map(|r| r.port);
    let shared = server.shared(&app)?;
    let connected: HashSet<String> = shared.connected.lock().unwrap().iter().cloned().collect();
    let saved = shared.saved.lock().unwrap();
    Ok(Status {
        on: port.is_some(),
        name: shared.name.clone(),
        address: port.and_then(|port| {
            let ip = home_address()?;
            Some(if port == PORT {
                ip.to_string()
            } else {
                format!("{ip}:{port}")
            })
        }),
        phones: saved
            .phones
            .iter()
            .map(|p| ShownPhone {
                id: p.id.clone(),
                name: p.name.clone(),
                connected: connected.contains(&p.id),
            })
            .collect(),
    })
}

/// Removes a phone. If it's connected, it's cut off.
#[tauri::command]
pub fn remote_forget<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, id: String) -> Res<()> {
    super::from_shell(&webview)?;
    let shared = app.state::<Server>().shared(&app)?;
    let mut saved = shared.saved.lock().unwrap();
    saved.phones.retain(|p| p.id != id);
    shared.host.save(&saved);
    drop(saved);
    shared.state.send_modify(|_| {});
    shared.host.changed();
    Ok(())
}

/// What the player shows now; nothing if it's closed.
#[tauri::command]
pub fn remote_state<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    state: Option<State>,
) -> Res<()> {
    super::from_shell(&webview)?;
    let shared = app.state::<Server>().shared(&app)?;
    shared.state.send_replace(state.map(State::checked));
    Ok(())
}

/// Parts that the phone's test needs.
#[cfg(all(test, target_os = "macos"))]
pub mod testing {
    use super::*;
    use std::sync::mpsc;

    pub enum Event {
        Code(Option<String>),
        Command(Command),
    }
    struct Fake(Mutex<mpsc::Sender<Event>>);
    impl Host for Fake {
        fn code(&self, code: Option<(Code, &str)>) {
            let code = code.map(|(c, _)| c.map(|d| d.to_string()).concat());
            let _ = self.0.lock().unwrap().send(Event::Code(code));
        }
        fn command(&self, command: Command) {
            let _ = self.0.lock().unwrap().send(Event::Command(command));
        }
        fn changed(&self) {}
        fn save(&self, _: &Saved) {}
    }

    pub struct Computer {
        shared: Arc<Shared>,
        pub port: u16,
        pub events: mpsc::Receiver<Event>,
        _announced: Announced,
    }
    impl Computer {
        pub async fn start(name: &str) -> Self {
            let (send, events) = mpsc::channel();
            let id = secure::phone_id(&random().unwrap());
            let shared = Arc::new(Shared {
                host: Box::new(Fake(Mutex::new(send))),
                name: name.into(),
                saved: Mutex::new(Saved {
                    id: id.clone(),
                    phones: vec![],
                }),
                state: watch::channel(None).0,
                connected: Mutex::default(),
                tries: Mutex::default(),
                pairing: tokio::sync::Mutex::default(),
            });
            let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(shared.clone().run(listener));
            Self {
                _announced: Announced::new(name, &id, port).unwrap(),
                shared,
                port,
                events,
            }
        }
        pub fn show(&self, state: Option<State>) {
            self.shared.state.send_replace(state);
        }
        pub fn forget_all(&self) {
            self.shared.saved.lock().unwrap().phones.clear();
            self.shared.state.send_modify(|_| {});
        }
    }
}
