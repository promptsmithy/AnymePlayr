//! The phone's side: finds computers, pairs, and presses buttons.

use super::find::{self, Place};
use super::secure::{self, Half, Key, Res, Seal, Side, random};
use super::{Answer, Greeting, HANDSHAKE, Hello, PORT, PULSE, SILENCE, TYPING};
use anymeplayr_core::remote::{Command, State, clean_name, is_home};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime, Webview};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::views::SHELL;

const AWAY: &str = "Couldn't reach AnymePlayr on that computer. Is its remote turned on, and is it on the same Wi-Fi?";
const UNKNOWN: &str = "That computer no longer knows this phone. Pair again.";
const BUSY: &str = "That computer doesn't pair now. Wait a few minutes and try again.";

/// A computer this phone is paired with.
#[derive(Clone, Serialize, Deserialize)]
struct Paired {
    id: String,
    name: String,
    #[serde(with = "super::key_text")]
    key: Key,
    host: String,
    port: u16,
}

#[derive(Default)]
pub struct Phone {
    found: Mutex<Vec<Place>>,
    search: Mutex<Option<Arc<AtomicBool>>>,
    link: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    press: Mutex<Option<mpsc::Sender<Command>>>,
    code: Mutex<Option<oneshot::Sender<secure::Code>>>,
}

/// How the connection is, for the page.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "is", rename_all = "camelCase")]
enum Link {
    Connecting,
    /// The computer shows a code: ask for it.
    Code {
        name: String,
    },
    On {
        id: String,
        name: String,
        player: Option<Box<State>>,
    },
    Off {
        error: Option<String>,
        /// Connecting again may help.
        again: bool,
    },
}

/// What a connection needs from the app, so that it can be tested without one.
trait Host: Sync {
    fn paired(&self) -> Vec<Paired>;
    fn save(&self, all: &[Paired]);
    fn tell(&self, link: Link);
    fn ask_code(&self) -> oneshot::Receiver<secure::Code>;
}

struct Failed(String, bool);

impl From<String> for Failed {
    fn from(e: String) -> Self {
        Failed(e, true)
    }
}

async fn connect(host: &str, port: u16) -> Res<TcpStream> {
    let all = timeout(HANDSHAKE, tokio::net::lookup_host((host, port))).await;
    let all = all.map_err(|_| AWAY)?.map_err(|_| AWAY)?;
    // All its addresses at once: some lead nowhere.
    let mut tries = JoinSet::new();
    for at in all.filter(|a| is_home(a.ip())).take(8) {
        tries.spawn(timeout(Duration::from_secs(6), TcpStream::connect(at)));
    }
    while let Some(done) = tries.join_next().await {
        if let Ok(Ok(Ok(link))) = done {
            let _ = link.set_nodelay(true);
            return Ok(link);
        }
    }
    Err(AWAY.into())
}

async fn answer(link: &mut TcpStream, hello: &Hello) -> Result<Answer, Failed> {
    let hello = serde_json::to_vec(hello).map_err(|e| e.to_string())?;
    secure::write(link, &hello).await?;
    let text = timeout(HANDSHAKE, secure::read(link)).await;
    let text = text.map_err(|_| AWAY.to_string())??;
    match serde_json::from_slice(&text).map_err(|e| e.to_string())? {
        Answer::Unknown => Err(Failed(UNKNOWN.into(), false)),
        Answer::Busy => Err(Failed(BUSY.into(), false)),
        other => Ok(other),
    }
}

async fn greet(host: &str, port: u16) -> Result<(TcpStream, Greeting), Failed> {
    let mut link = connect(host, port).await?;
    let text = timeout(HANDSHAKE, secure::read(&mut link)).await;
    let text = text.map_err(|_| AWAY.to_string())??;
    let greeting: Greeting = serde_json::from_slice(&text).map_err(|_| AWAY.to_string())?;
    Ok((link, greeting))
}

async fn pair(app: &impl Host, host: &str, port: u16) -> Result<Paired, Failed> {
    let (mut link, greeting) = greet(host, port).await?;
    let half = Half::new()?;
    let hello = Hello::Pair {
        key: B64.encode(&half.public),
        name: if cfg!(target_os = "ios") {
            "iPhone"
        } else {
            "Mac"
        }
        .into(),
    };
    let Answer::Key(theirs) = answer(&mut link, &hello).await? else {
        return Err(AWAY.to_string().into());
    };
    let theirs = B64.decode(theirs).map_err(|e| e.to_string())?;
    let name = clean_name(&greeting.name);
    let code = app.ask_code();
    app.tell(Link::Code { name: name.clone() });
    let given_up = || Failed("No code was typed.".into(), false);
    let code = timeout(TYPING, code).await.map_err(|_| given_up())?;
    let code = code.map_err(|_| given_up())?;
    app.tell(Link::Connecting);
    let key = half.pair(&mut link, Side::Phone, &theirs, code);
    let key = timeout(HANDSHAKE, key)
        .await
        .map_err(|_| AWAY.to_string())?;
    let key = key.map_err(|e| Failed(e, false))?;
    let new = Paired {
        id: greeting.id,
        name,
        key,
        host: host.into(),
        port,
    };
    let mut all = app.paired();
    all.retain(|p| p.id != new.id);
    all.push(new.clone());
    app.save(&all);
    Ok(new)
}

/// Connects, pairs if needed, and stays until the connection ends.
async fn run(
    app: &impl Host,
    host: &str,
    port: u16,
    presses: &mut mpsc::Receiver<Command>,
) -> Result<(), Failed> {
    let (mut link, greeting) = greet(host, port).await?;
    let known = app.paired().into_iter().find(|p| p.id == greeting.id);
    let mut paired = match known {
        Some(p) => p,
        None => {
            drop(link);
            let new = pair(app, host, port).await?;
            link = greet(host, port).await?.0;
            new
        }
    };
    let mine: [u8; 32] = random()?;
    let hello = Hello::Open {
        id: secure::phone_id(&paired.key),
        nonce: B64.encode(mine),
    };
    let theirs = match answer(&mut link, &hello).await {
        Ok(Answer::Nonce(n)) => B64.decode(n).map_err(|e| e.to_string())?,
        Ok(_) => return Err(AWAY.to_string().into()),
        Err(e) => {
            if e.0 == UNKNOWN {
                // Removed on the computer: the next try pairs again.
                let mut all = app.paired();
                all.retain(|p| p.id != paired.id);
                app.save(&all);
            }
            return Err(e);
        }
    };
    let mut to = Seal::new(&paired.key, Side::Phone, &mine, &theirs)?;
    let mut from = Seal::new(&paired.key, Side::Computer, &mine, &theirs)?;
    to.send(&mut link, &Command::Here).await?;
    if (paired.host.as_str(), paired.port) != (host, port) {
        (paired.host, paired.port) = (host.into(), port);
        let mut all = app.paired();
        all.retain(|p| p.id != paired.id);
        all.push(paired.clone());
        app.save(&all);
    }
    let (mut read, mut write) = link.into_split();
    let listen = async {
        loop {
            let state = from.receive::<_, Option<State>>(&mut read);
            let state = timeout(SILENCE, state).await;
            let state = state.map_err(|_| "The connection was lost.".to_string())??;
            app.tell(Link::On {
                id: paired.id.clone(),
                name: paired.name.clone(),
                player: state.map(|s| Box::new(s.checked())),
            });
        }
        #[allow(unreachable_code)]
        Res::Ok(())
    };
    let press = async {
        loop {
            let command = match timeout(PULSE, presses.recv()).await {
                Ok(Some(c)) => c,
                Ok(None) => return Res::Ok(()),
                Err(_) => Command::Here,
            };
            to.send(&mut write, &command).await?;
        }
    };
    tokio::select! {
        end = listen => end?,
        end = press => end?,
    }
    Ok(())
}

struct App<R: Runtime>(AppHandle<R>);

impl<R: Runtime> Host for App<R> {
    fn paired(&self) -> Vec<Paired> {
        super::file(&self.0, "remote-computers.json")
            .map(|f| super::load(&f))
            .unwrap_or_default()
    }
    fn save(&self, all: &[Paired]) {
        let file = super::file(&self.0, "remote-computers.json");
        if let Err(e) = file.and_then(|f| super::store(&f, &all)) {
            log::warn!("remote: {e}");
        }
    }
    fn tell(&self, link: Link) {
        let _ = self.0.emit_to(SHELL, "remote-link", link);
    }
    fn ask_code(&self) -> oneshot::Receiver<secure::Code> {
        let (send, receive) = oneshot::channel();
        *self.0.state::<Phone>().code.lock().unwrap() = Some(send);
        receive
    }
}

#[derive(Clone, Serialize)]
pub struct Computer {
    id: String,
    name: String,
    paired: bool,
}

fn computers<R: Runtime>(app: &AppHandle<R>) -> Vec<Computer> {
    let paired = App(app.clone()).paired();
    let found = app.state::<Phone>();
    let found = found.found.lock().unwrap();
    let show = |p: &Place| Computer {
        id: p.id.clone(),
        name: p.name.clone(),
        paired: paired.iter().any(|k| k.id == p.id),
    };
    found.iter().map(show).collect()
}

/// The computers this phone is paired with.
#[tauri::command]
pub fn remote_paired<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Res<Vec<Computer>> {
    super::from_shell(&webview)?;
    let show = |p: Paired| Computer {
        id: p.id,
        name: p.name,
        paired: true,
    };
    Ok(App(app).paired().into_iter().map(show).collect())
}

/// Starts or stops the search. Results come as "remote-found".
#[tauri::command]
pub fn remote_find<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, on: bool) -> Res<()> {
    super::from_shell(&webview)?;
    let phone = app.state::<Phone>();
    let mut search = phone.search.lock().unwrap();
    if let Some(stop) = search.take() {
        stop.store(true, Relaxed);
    }
    if !on {
        return Ok(());
    }
    let stop = Arc::new(AtomicBool::new(false));
    *search = Some(stop.clone());
    phone.found.lock().unwrap().clear();
    let app = app.clone();
    std::thread::spawn(move || {
        let end = find::browse(&stop, |places| {
            if stop.load(Relaxed) {
                return; // another search has begun
            }
            let places = places.iter().filter(|p| !p.id.is_empty());
            *app.state::<Phone>().found.lock().unwrap() = places.cloned().collect();
            let _ = app.emit_to(SHELL, "remote-found", computers(&app));
        });
        if let Err(e) = end {
            let _ = app.emit_to(SHELL, "remote-find-failed", e);
        }
    });
    Ok(())
}

/// Connects to a computer that was found (its id), or one typed by hand.
#[tauri::command]
pub fn remote_connect<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, to: String) -> Res<()> {
    super::from_shell(&webview)?;
    let phone = app.state::<Phone>();
    let place = phone
        .found
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.id == to)
        .cloned();
    let host = App(app.clone());
    let (at, port) = match place {
        Some(p) => (p.host, p.port),
        None => match host.paired().into_iter().find(|p| p.id == to) {
            Some(p) => (p.host, p.port),
            None => {
                typed(&to).ok_or("Type the address shown on the computer, like 192.168.1.20.")?
            }
        },
    };
    let (press, mut presses) = mpsc::channel(32);
    *phone.press.lock().unwrap() = Some(press);
    let mut link = phone.link.lock().unwrap();
    if let Some(old) = link.take() {
        old.abort();
    }
    host.tell(Link::Connecting);
    *link = Some(tauri::async_runtime::spawn(async move {
        let end = run(&host, &at, port, &mut presses).await;
        let (error, again) = match end {
            Ok(()) => (None, false),
            Err(Failed(e, again)) => (Some(e), again),
        };
        host.tell(Link::Off { error, again });
    }));
    Ok(())
}

fn typed(text: &str) -> Option<(String, u16)> {
    let text = text.trim();
    let (ip, port) = match text.split_once(':') {
        Some((ip, port)) => (ip, port.parse().ok()?),
        None => (text, PORT),
    };
    let ip: std::net::Ipv4Addr = ip.parse().ok()?;
    is_home(ip.into()).then(|| (ip.to_string(), port))
}

#[tauri::command]
pub fn remote_code<R: Runtime>(webview: Webview<R>, app: AppHandle<R>, code: String) -> Res<()> {
    super::from_shell(&webview)?;
    let code = secure::parse_code(&code).ok_or("The code has 4 digits.")?;
    if let Some(ask) = app.state::<Phone>().code.lock().unwrap().take() {
        let _ = ask.send(code);
    }
    Ok(())
}

#[tauri::command]
pub fn remote_press<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    command: Command,
) -> Res<()> {
    super::from_shell(&webview)?;
    let phone = app.state::<Phone>();
    let press = phone.press.lock().unwrap();
    if let (Some(press), Some(command)) = (&*press, command.checked()) {
        let _ = press.try_send(command);
    }
    Ok(())
}

#[tauri::command]
pub fn remote_leave<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Res<()> {
    super::from_shell(&webview)?;
    let phone = app.state::<Phone>();
    phone.press.lock().unwrap().take();
    phone.code.lock().unwrap().take();
    if let Some(old) = phone.link.lock().unwrap().take() {
        old.abort();
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::super::server::testing::{Computer, Event};
    use super::*;

    #[derive(Default)]
    struct Fake {
        paired: Mutex<Vec<Paired>>,
        code: Mutex<Option<oneshot::Sender<secure::Code>>>,
        links: Mutex<Vec<Link>>,
    }
    impl Host for Arc<Fake> {
        fn paired(&self) -> Vec<Paired> {
            self.paired.lock().unwrap().clone()
        }
        fn save(&self, all: &[Paired]) {
            *self.paired.lock().unwrap() = all.to_vec();
        }
        fn tell(&self, link: Link) {
            self.links.lock().unwrap().push(link);
        }
        fn ask_code(&self) -> oneshot::Receiver<secure::Code> {
            let (send, receive) = oneshot::channel();
            *self.code.lock().unwrap() = Some(send);
            receive
        }
    }

    async fn event(computer: &Computer) -> Event {
        for _ in 0..200 {
            if let Ok(e) = computer.events.try_recv() {
                return e;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nothing came");
    }

    fn start(
        app: &Arc<Fake>,
        port: u16,
    ) -> (
        mpsc::Sender<Command>,
        tokio::task::JoinHandle<Option<String>>,
    ) {
        let (press, mut presses) = mpsc::channel(8);
        let app = app.clone();
        let task = tokio::spawn(async move {
            let end = run(&app, "127.0.0.1", port, &mut presses).await;
            end.err().map(|e| e.0)
        });
        (press, task)
    }

    #[test]
    fn pairs_and_presses() {
        tauri::async_runtime::block_on(async {
            let computer = Computer::start("AnymePlayr test").await;
            let app = Arc::new(Fake::default());
            let code = |app: &Arc<Fake>, text: &str| {
                let ask = app.code.lock().unwrap().take().unwrap();
                ask.send(secure::parse_code(text).unwrap()).unwrap();
            };

            // A wrong code first.
            let (_press, task) = start(&app, computer.port);
            let Event::Code(Some(real)) = event(&computer).await else {
                panic!("no code")
            };
            tokio::time::sleep(Duration::from_millis(100)).await;
            code(&app, if real == "1111" { "2222" } else { "1111" });
            assert_eq!(task.await.unwrap().as_deref(), Some(secure::WRONG_CODE));
            assert!(app.paired().is_empty());
            assert!(matches!(event(&computer).await, Event::Code(None)));

            // The right one, and a button.
            let (press, task) = start(&app, computer.port);
            let Event::Code(Some(real)) = event(&computer).await else {
                panic!("no code")
            };
            tokio::time::sleep(Duration::from_millis(100)).await;
            code(&app, &real);
            assert!(matches!(event(&computer).await, Event::Code(None)));
            press.send(Command::SeekBy { by: 10.0 }).await.unwrap();
            let Event::Command(c) = event(&computer).await else {
                panic!("no command")
            };
            assert_eq!(c, Command::SeekBy { by: 10.0 });
            computer.show(Some(State {
                title: "Episode 3".into(),
                ..Default::default()
            }));
            tokio::time::sleep(Duration::from_millis(200)).await;
            let last = app.links.lock().unwrap().last().cloned();
            assert!(
                matches!(&last, Some(Link::On { player: Some(p), .. }) if p.title == "Episode 3"),
                "{last:?}"
            );
            drop(press);
            assert_eq!(task.await.unwrap(), None);

            // Again, without a code. Then the computer forgets the phone.
            let (press, task) = start(&app, computer.port);
            press.send(Command::PlayPause).await.unwrap();
            assert!(matches!(
                event(&computer).await,
                Event::Command(Command::PlayPause)
            ));
            computer.forget_all();
            assert!(task.await.unwrap().is_some());
            let (_press, task) = start(&app, computer.port);
            assert_eq!(task.await.unwrap().as_deref(), Some(UNKNOWN));
            assert!(app.paired().is_empty());
        });
    }

    /// Through the real network of this Mac: announced, found, gone again.
    #[test]
    #[ignore]
    fn found_in_the_network() {
        tauri::async_runtime::block_on(async {
            let computer = Computer::start("AnymePlayr test").await;
            let port = computer.port;
            let stop = Arc::new(AtomicBool::new(false));
            let (send, found) = std::sync::mpsc::channel();
            let halt = stop.clone();
            let thread =
                std::thread::spawn(move || find::browse(&halt, |p| send.send(p.to_vec()).unwrap()));
            let next = || found.recv_timeout(Duration::from_secs(8)).unwrap();
            // Others that don't answer can be in the network's memory.
            let place = loop {
                if let Some(p) = next().into_iter().find(|p| p.port == port) {
                    break p;
                }
            };
            println!("{place:?}");
            assert_eq!(
                (place.name.as_str(), place.id.len()),
                ("AnymePlayr test", 24)
            );
            greet(&place.host, place.port).await.ok().unwrap();
            drop(computer);
            while next().iter().any(|p| p.port == port) {}
            stop.store(true, Relaxed);
            thread.join().unwrap().unwrap();
        });
    }
}
