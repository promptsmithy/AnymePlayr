//! A phone as remote control for AnymePlayr on a computer in the same network.
//!
//! The computer (`server.rs`) listens only while its user has the remote
//! turned on. The phone (`phone.rs`) finds it, pairs once with a code shown on
//! the computer, and can then press the player's buttons, nothing else.

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod find;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod phone;
mod secure;
#[cfg(not(target_os = "ios"))]
pub mod server;

use secure::Res;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime, Webview};

const PORT: u16 = 47830;
/// Both sides send something at least this often…
const PULSE: Duration = Duration::from_secs(4);
/// …and hang up after this long without a word.
const SILENCE: Duration = Duration::from_secs(13);
const HANDSHAKE: Duration = Duration::from_secs(10);
/// For reading the code and typing it.
const TYPING: Duration = Duration::from_secs(120);

/// The computer speaks first.
#[derive(Serialize, Deserialize)]
struct Greeting {
    anymeplayr: u32,
    id: String,
    name: String,
}

/// What the phone wants.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Hello {
    Pair { key: String, name: String },
    Open { id: String, nonce: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Answer {
    Key(String),
    Nonce(String),
    /// Not paired (anymore).
    Unknown,
    /// Too many tries, or another phone is pairing.
    Busy,
}

fn file<R: Runtime>(app: &AppHandle<R>, name: &str) -> Res<PathBuf> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(name))
}

fn load<T: DeserializeOwned + Default>(path: &std::path::Path) -> T {
    let text = std::fs::read(path).ok();
    text.and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default()
}

/// Holds keys: only this user may read it.
fn store(path: &std::path::Path, what: &impl Serialize) -> Res<()> {
    let text = serde_json::to_vec(what).map_err(|e| e.to_string())?;
    let new = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, &text).map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(&new, path).map_err(|e| e.to_string())
}

fn from_shell<R: Runtime>(webview: &Webview<R>) -> Res<()> {
    (webview.label() == crate::views::SHELL)
        .then_some(())
        .ok_or("not allowed".into())
}

mod key_text {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(key: &super::secure::Key, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&B64.encode(key))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<super::secure::Key, D::Error> {
        let bytes = B64.decode(String::deserialize(d)?);
        let bytes = bytes.map_err(D::Error::custom)?;
        bytes.try_into().map_err(|_| D::Error::custom("not a key"))
    }
}
