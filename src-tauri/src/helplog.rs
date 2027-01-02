//! A small log for when something doesn't work, and sending it to someone who
//! helps, only when the person presses Send log.
//!
//! It has versions, crashes and player errors, never websites, titles or
//! file paths: only lines written for it go in, and addresses are taken out.
//! The log leaves the device encrypted, through a public message relay that
//! forgets it after about 12 hours. Only the log code can open it.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::digest::{SHA256, digest};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use tauri::{AppHandle, Manager, Runtime, Webview};

use crate::views::SHELL;

type Res<T> = Result<T, String>;

const SERVER: &str = "https://ntfy.sh";
/// The relay takes at most 4096 bytes in a message.
const CHUNK: usize = 3800;
const MAX_CHUNKS: usize = 40;
/// Of the log, this much is kept and sent: the newest.
const KEEP: usize = 100 * 1024;
const MAX_LINE: usize = 800;
const TRIES: u64 = 4;
const UNSENT: &str = "Couldn't send the log. Check the internet connection, or copy it instead.";

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut out = [0; N];
    aws_lc_rs::rand::fill(&mut out).map_err(|_| "no random numbers")?;
    Ok(out)
}

/// The secret of this device and whoever helps. Not `Debug`, so that it can't
/// end up in a log.
#[derive(Clone, PartialEq)]
pub struct LogCode([u8; 16]);

impl LogCode {
    pub fn parse(text: &str) -> Option<Self> {
        let digits: String = text.trim().chars().filter(|c| *c != '-').collect();
        if digits.len() != 32 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut out = [0; 16];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self(out))
    }

    fn text(&self) -> String {
        self.0.chunks(4).map(hex).collect::<Vec<_>>().join("-")
    }

    /// The one of this device, made when it's first needed.
    fn of(path: &Path) -> Res<Self> {
        if let Some(code) = fs::read_to_string(path).ok().and_then(|t| Self::parse(&t)) {
            return Ok(code);
        }
        let code = Self(random()?);
        fs::write(path, code.text()).map_err(|e| format!("Couldn't save the log code: {e}"))?;
        Ok(code)
    }

    fn derive(&self, purpose: &str) -> [u8; 32] {
        let all = [purpose.as_bytes(), &self.0].concat();
        digest(&SHA256, &all).as_ref().try_into().unwrap()
    }

    fn topic(&self) -> String {
        hex(&self.derive("anymeplayr log topic v1")[..16])
    }

    fn cipher(&self) -> LessSafeKey {
        let key = UnboundKey::new(&AES_256_GCM, &self.derive("anymeplayr log key v1"));
        LessSafeKey::new(key.expect("32 bytes"))
    }
}

/// One line without addresses, paths or control characters.
fn clean(text: &str) -> String {
    let private = |w: &str| {
        w.contains("://") || w.contains('\\') || w.contains("www.") || w.matches('/').count() > 1
    };
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_LINE)
        .collect();
    text.split(' ')
        .map(|w| if private(w) { "(address)" } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The newest part of a log, from the start of a line.
fn newest(log: &str) -> &str {
    let mut from = log.len().saturating_sub(KEEP);
    if from > 0 {
        while !log.is_char_boundary(from) {
            from += 1;
        }
        from += log[from..].find('\n').map_or(0, |i| i + 1);
    }
    &log[from..]
}

pub fn line(text: &str) {
    let guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = &*guard else { return };
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let secs = now.map_or(0, |t| t.as_secs());
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    let entry = format!(
        "day {} {h:02}:{m:02}:{s:02} {}\n",
        secs / 86400,
        clean(text)
    );
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    if let Ok(mut f) = file {
        let _ = f.write_all(entry.as_bytes());
        if f.metadata().is_ok_and(|m| m.len() > 2 * KEEP as u64) {
            let _ = fs::write(path, newest(&read(path)));
        }
    }
}

fn read(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

fn text() -> String {
    let path = FILE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    path.map(|p| newest(&read(&p)).to_owned())
        .unwrap_or_default()
}

fn code_file() -> Res<PathBuf> {
    let path = FILE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(path
        .ok_or("There is no log.")?
        .with_file_name("log-code.txt"))
}

/// Starts the log, and records crashes in it.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let _ = fs::create_dir_all(&dir);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.join("anymeplayr-log.txt"));
    line(&format!(
        "---- AnymePlayr {} on {}, web view {} ----",
        app.package_info().version,
        std::env::consts::OS,
        tauri::webview_version().unwrap_or_else(|_| "unknown".into())
    ));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(|l| {
            let file = l.file().rsplit(['/', '\\']).next().unwrap_or("?");
            format!("{file}:{}", l.line())
        });
        let what = info.payload_as_str().unwrap_or("unknown");
        line(&format!("CRASH at {}: {what}", place.unwrap_or_default()));
        previous(info);
    }));
}

/// Encrypts a log into messages of the form `id.part.parts.data`.
fn seal(code: &LogCode, log: &str) -> Res<Vec<String>> {
    let mut packed = Vec::new();
    flate2::read::DeflateEncoder::new(log.as_bytes(), flate2::Compression::best())
        .read_to_end(&mut packed)
        .map_err(|e| e.to_string())?;
    let nonce: [u8; NONCE_LEN] = random()?;
    code.cipher()
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut packed,
        )
        .map_err(|_| "Couldn't encrypt the log.")?;
    let body = B64.encode([&nonce[..], &packed].concat());
    let parts: Vec<&[u8]> = body.as_bytes().chunks(CHUNK).collect();
    if parts.len() > MAX_CHUNKS {
        return Err("The log is too long.".into());
    }
    let id = hex(&random::<4>()?);
    let part = |(i, p): (usize, &&[u8])| {
        let data = std::str::from_utf8(p).unwrap();
        format!("{id}.{i}.{}.{data}", parts.len())
    };
    Ok(parts.iter().enumerate().map(part).collect())
}

/// Every complete log in these messages, oldest first. Others are ignored:
/// anyone could write there if they guessed the topic.
fn open(code: &LogCode, messages: &[String]) -> Vec<String> {
    let mut order = Vec::new();
    let mut logs: BTreeMap<&str, BTreeMap<usize, (usize, &str)>> = BTreeMap::new();
    for m in messages {
        let f: Vec<&str> = m.splitn(4, '.').collect();
        let &[id, i, n, body] = &f[..] else { continue };
        let (Ok(i), Ok(n)) = (i.parse::<usize>(), n.parse::<usize>()) else {
            continue;
        };
        if i < n && n <= MAX_CHUNKS {
            if !logs.contains_key(id) {
                order.push(id);
            }
            logs.entry(id).or_default().insert(i, (n, body));
        }
    }
    let read = |id: &str| {
        let parts = &logs[id];
        if parts.values().any(|(n, _)| *n != parts.len()) {
            return None;
        }
        let body: String = parts.values().map(|p| p.1).collect();
        let blob = B64.decode(body).ok()?;
        let (nonce, data) = blob.split_first_chunk::<NONCE_LEN>()?;
        let mut data = data.to_vec();
        let packed = code
            .cipher()
            .open_in_place(
                Nonce::assume_unique_for_key(*nonce),
                Aad::empty(),
                &mut data,
            )
            .ok()?;
        let mut log = String::new();
        flate2::read::DeflateDecoder::new(&*packed)
            .take(4 * KEEP as u64)
            .read_to_string(&mut log)
            .ok()?;
        Some(log)
    };
    order.into_iter().filter_map(read).collect()
}

fn client() -> Res<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .user_agent("log-sender")
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())
}

async fn send(code: &LogCode, log: &str) -> Res<()> {
    let client = client()?;
    let url = format!("{SERVER}/{}", code.topic());
    for part in seal(code, log)? {
        let mut tries = 1;
        loop {
            // "Firebase: no": don't pass it on to a phone push service.
            let sent = client
                .post(&url)
                .header("Firebase", "no")
                .body(part.clone());
            let status = match sent.send().await {
                Ok(r) if r.status().is_success() => break,
                Ok(r) => r.status().as_u16(),
                Err(_) => 0,
            };
            line(&format!("sending the log: try {tries} failed ({status})"));
            if status == 429 {
                return Err("Too many logs were sent. Try again in a few minutes.".into());
            }
            if tries == TRIES || (400..500).contains(&status) {
                return Err(UNSENT.into());
            }
            tokio::time::sleep(Duration::from_millis(400 * tries)).await;
            tries += 1;
        }
    }
    Ok(())
}

/// For the person who helps (examples/read_log.rs): the logs the relay has.
pub fn fetch(code: &LogCode) -> Res<Vec<String>> {
    tauri::async_runtime::block_on(async {
        let url = format!("{SERVER}/{}/json?poll=1&since=all", code.topic());
        let answer = client()?.get(url).send().await;
        let answer = answer.and_then(|r| r.error_for_status());
        let body = match answer {
            Ok(r) => r.text().await,
            Err(e) => Err(e),
        };
        let body = body.map_err(|e| e.without_url().to_string())?;
        let messages: Vec<String> = body
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| v.get("message")?.as_str().map(str::to_owned))
            .collect();
        Ok(open(code, &messages))
    })
}

fn only_shell<R: Runtime>(webview: &Webview<R>) -> Res<()> {
    (webview.label() == SHELL)
        .then_some(())
        .ok_or_else(|| "not allowed".into())
}

/// A line from AnymePlayr's own screens.
#[tauri::command]
pub fn log_line<R: Runtime>(webview: Webview<R>, text: String) {
    if only_shell(&webview).is_ok() {
        line(&text);
    }
}

#[tauri::command]
pub fn log_text<R: Runtime>(webview: Webview<R>) -> Res<String> {
    only_shell(&webview)?;
    Ok(text())
}

#[tauri::command]
pub fn log_code<R: Runtime>(webview: Webview<R>) -> Res<String> {
    only_shell(&webview)?;
    Ok(LogCode::of(&code_file()?)?.text())
}

#[tauri::command]
pub async fn log_send<R: Runtime>(webview: Webview<R>) -> Res<()> {
    only_shell(&webview)?;
    send(&LogCode::of(&code_file()?)?, &text()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_addresses_or_paths_in_the_log() {
        let line = clean("error at https://site.example/watch?v=1 in C:\\Users\\Me\\x.mp4\nnext");
        assert_eq!(line, "error at (address) in (address) next");
        assert_eq!(
            clean("file /Users/me/x.mp4 www.site.example"),
            "file (address) (address)"
        );
        assert_eq!(
            clean("1280x720 at 23.9 ms, 3/4"),
            "1280x720 at 23.9 ms, 3/4"
        );
    }

    #[test]
    fn the_code_is_kept() {
        let path = std::env::temp_dir().join(format!("log-code-{}", hex(&random::<8>().unwrap())));
        let code = LogCode::of(&path).unwrap();
        assert!(LogCode::of(&path).unwrap() == code);
        assert!(LogCode::parse(&format!(" {}\r\n", code.text())) == Some(code));
        assert!(LogCode::parse("12").is_none() && LogCode::parse(&"é".repeat(16)).is_none());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn only_the_code_opens_a_log() {
        let code = LogCode(random().unwrap());
        // Random, so that it doesn't get smaller and needs several messages.
        let long = B64.encode(random::<9000>().unwrap());
        let mut m = seal(&code, &long).unwrap();
        assert!(m.len() > 2 && m.iter().all(|p| p.len() < 4096));
        assert!(!m.concat().contains(&long[..40]));
        m.reverse();
        m.insert(1, "junk".into());
        m.push("aa.0.1.AAAA".into());
        m.extend(seal(&code, "second").unwrap());
        assert_eq!(open(&code, &m), [long, "second".into()]);
        assert!(open(&LogCode(random().unwrap()), &m).is_empty());
        m.remove(0);
        assert_eq!(open(&code, &m), ["second"]);
    }

    /// Uses the real relay: `cargo test -p anymeplayr relay -- --ignored`
    #[test]
    #[ignore]
    fn a_log_goes_through_the_relay() {
        let code = LogCode(random().unwrap());
        let log = format!("test {}", B64.encode(random::<6000>().unwrap()));
        tauri::async_runtime::block_on(send(&code, &log)).unwrap();
        std::thread::sleep(Duration::from_secs(2));
        assert!(fetch(&code).unwrap() == [log]);
    }

    #[test]
    fn only_the_newest_part_is_kept() {
        let log: String = (0..20_000).map(|i| format!("línea {i}\n")).collect();
        let kept = newest(&log);
        assert!(kept.len() <= KEEP && kept.starts_with("línea ") && kept.ends_with("19999\n"));
        assert_eq!(newest("short\n"), "short\n");
    }
}
