//! Continue watching and favourites on all of a person's devices, through one
//! encrypted file in a private GitHub repo of their own. Off until they set it
//! up. GitHub sees when the file changes and how big it is, not what's in it.
//!
//! The access key and the encryption key (never the password) stay on the
//! device, and the shell can't read them back.

use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anymeplayr_core::sync::{Lists, merge, repo};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::pbkdf2::{PBKDF2_HMAC_SHA256, derive};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, Webview};

use crate::views::SHELL;

type Res<T> = Result<T, String>;

const API: &str = "https://api.github.com";
/// Its name is part of the encryption: with another one, saved lists can't be
/// opened.
const FILE: &str = "anymeplayr-sync.json";
const VERSION: u32 = 1;
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
const MIN_PASSWORD: usize = 8;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const OFFLINE: &str = "Couldn't reach GitHub. AnymePlayr tries again later.";
const UNREADABLE: &str = "The file in the repo isn't one AnymePlayr can read.";

/// What a device keeps.
#[derive(Clone, Serialize, Deserialize)]
struct Setup {
    repo: String,
    token: String,
    salt: String,
    key: String,
}

/// The file in the repo.
#[derive(Serialize, Deserialize)]
struct Sealed {
    v: u32,
    salt: String,
    nonce: String,
    data: String,
}

/// One sync at a time.
#[derive(Default)]
pub struct Sync(tokio::sync::Mutex<()>);

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut out = [0; N];
    aws_lc_rs::rand::fill(&mut out).map_err(|_| "no random numbers")?;
    Ok(out)
}

/// Slow on purpose: a guess at the password costs this much too.
async fn key_from(password: String, salt: Vec<u8>) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut key = [0; 32];
        derive(
            PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            password.as_bytes(),
            &mut key,
        );
        B64.encode(key)
    })
    .await
    .map_err(|e| e.to_string())
}

fn cipher(key: &str) -> Res<LessSafeKey> {
    let key = B64.decode(key).map_err(|_| UNREADABLE)?;
    let key = UnboundKey::new(&AES_256_GCM, &key).map_err(|_| UNREADABLE)?;
    Ok(LessSafeKey::new(key))
}

fn seal(setup: &Setup, lists: &Lists) -> Res<Vec<u8>> {
    let nonce: [u8; NONCE_LEN] = random()?;
    let mut data = serde_json::to_vec(lists).map_err(|e| e.to_string())?;
    cipher(&setup.key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(FILE),
            &mut data,
        )
        .map_err(|_| "Couldn't encrypt the lists.")?;
    let sealed = Sealed {
        v: VERSION,
        salt: setup.salt.clone(),
        nonce: B64.encode(nonce),
        data: B64.encode(data),
    };
    serde_json::to_vec(&sealed).map_err(|e| e.to_string())
}

fn unseal(setup: &Setup, sealed: &Sealed) -> Res<Lists> {
    let nonce = B64.decode(&sealed.nonce).map_err(|_| UNREADABLE)?;
    let nonce = Nonce::try_assume_unique_for_key(&nonce).map_err(|_| UNREADABLE)?;
    let mut data = B64.decode(&sealed.data).map_err(|_| UNREADABLE)?;
    let plain = cipher(&setup.key)?
        .open_in_place(nonce, Aad::from(FILE), &mut data)
        .map_err(|_| {
            format!("The password isn't the one from your other device. Forgot it? Delete {FILE} in the repo and choose a new one.")
        })?;
    serde_json::from_slice(plain).map_err(|_| UNREADABLE.into())
}

struct GitHub {
    base: String,
    client: reqwest::Client,
}

struct Remote {
    sealed: Sealed,
    /// Which version of the file it is: GitHub refuses to replace another.
    sha: String,
}

enum Put {
    Done,
    /// Another device was faster.
    Changed,
}

impl GitHub {
    /// Dev builds can use a pretend GitHub (`ANYMEPLAYR_SYNC_API`), for tests.
    fn new() -> Res<Self> {
        let test = cfg!(debug_assertions).then(|| std::env::var("ANYMEPLAYR_SYNC_API").ok());
        Self::at(test.flatten().unwrap_or_else(|| API.into()))
    }

    fn at(base: String) -> Res<Self> {
        let client = reqwest::Client::builder()
            .user_agent("AnymePlayr")
            .https_only(base == API)
            // The access key goes to GitHub's API and nowhere else.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { base, client })
    }

    async fn ask(
        &self,
        setup: &Setup,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Res<(StatusCode, Vec<u8>)> {
        let url = format!("{}/repos/{}{path}", self.base, setup.repo);
        let mut req = self
            .client
            .request(method, url)
            .bearer_auth(&setup.token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(body) = body {
            req = req.body(body.to_string());
        }
        let offline = |e: reqwest::Error| {
            log::warn!("sync: {}", e.without_url());
            OFFLINE.to_string()
        };
        let mut res = req.send().await.map_err(offline)?;
        let status = res.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(offline)? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_BYTES {
                return Err(UNREADABLE.into());
            }
        }
        Ok((status, bytes))
    }

    /// In words a person can act on.
    fn refused(status: StatusCode) -> String {
        match status.as_u16() {
            401 => {
                "GitHub doesn't accept the access key. It may have expired or been deleted.".into()
            }
            403 => {
                "The access key may not change this repo. It needs Contents: Read and write.".into()
            }
            404 => "GitHub can't find that repo with this access key.".into(),
            301 | 302 | 307 | 308 => "The repo has a new name. Set up sync again with it.".into(),
            429 | 500.. => "GitHub is busy. AnymePlayr tries again later.".into(),
            s => format!("GitHub answered with error {s}."),
        }
    }

    /// The lists are encrypted, but a public repo would still show when the
    /// person watches something.
    async fn check_private(&self, setup: &Setup) -> Res<()> {
        let (status, body) = self.ask(setup, Method::GET, "", None).await?;
        if status != StatusCode::OK {
            return Err(Self::refused(status));
        }
        let repo: Value = serde_json::from_slice(&body).map_err(|_| OFFLINE)?;
        match repo["private"].as_bool() {
            Some(true) => Ok(()),
            _ => Err("That repo is public. Use a private one.".into()),
        }
    }

    async fn get(&self, setup: &Setup) -> Res<Option<Remote>> {
        let path = format!("/contents/{FILE}");
        let (status, body) = self.ask(setup, Method::GET, &path, None).await?;
        match status {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => return Ok(None),
            s => return Err(Self::refused(s)),
        }
        let file: Value = serde_json::from_slice(&body).map_err(|_| UNREADABLE)?;
        let (Some(content), Some(sha)) = (file["content"].as_str(), file["sha"].as_str()) else {
            return Err(UNREADABLE.into());
        };
        let content: String = content.split_whitespace().collect();
        let content = B64.decode(content).map_err(|_| UNREADABLE)?;
        let sealed: Sealed = serde_json::from_slice(&content).map_err(|_| UNREADABLE)?;
        if sealed.v != VERSION {
            return Err("The lists were saved by a newer AnymePlayr. Update this one.".into());
        }
        Ok(Some(Remote {
            sealed,
            sha: sha.into(),
        }))
    }

    async fn put(&self, setup: &Setup, lists: &Lists, sha: Option<&str>) -> Res<Put> {
        // AnymePlayr's own name, or GitHub signs with the person's. The address can't
        // exist (.invalid), so it's nobody's.
        let anymeplayr = json!({ "name": "AnymePlayr", "email": "sync@anymeplayr.invalid" });
        let mut body = json!({
            "message": "Sync",
            "content": B64.encode(seal(setup, lists)?),
            "author": anymeplayr,
            "committer": anymeplayr,
        });
        if let Some(sha) = sha {
            body["sha"] = sha.into();
        }
        let path = format!("/contents/{FILE}");
        let (status, _) = self.ask(setup, Method::PUT, &path, Some(body)).await?;
        match status {
            StatusCode::OK | StatusCode::CREATED => Ok(Put::Done),
            // 422: the file appeared since, so its sha is missing.
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY => Ok(Put::Changed),
            s => Err(Self::refused(s)),
        }
    }

    /// Bring this device and the repo together. The result is what both have.
    async fn sync(&self, setup: &Setup, mine: &Lists, now: u64) -> Res<Lists> {
        for attempt in 0..4u64 {
            tokio::time::sleep(Duration::from_millis(400 * attempt)).await;
            let remote = self.get(setup).await?;
            let (theirs, sha) = match remote {
                Some(r) if r.sealed.salt != setup.salt => {
                    return Err("The password was changed on another device. Turn sync off and on again with the new one.".into());
                }
                Some(r) => (Some(unseal(setup, &r.sealed)?), Some(r.sha)),
                None => (None, None),
            };
            let all = merge(mine, theirs.as_ref().unwrap_or(&Lists::default()), now);
            if theirs.as_ref() == Some(&all) {
                return Ok(all);
            }
            if let Put::Done = self.put(setup, &all, sha.as_deref()).await? {
                return Ok(all);
            }
        }
        Err("GitHub is busy. AnymePlayr tries again later.".into())
    }

    /// First time on this device: the password must open what's there.
    async fn join(&self, repo: String, token: String, password: String) -> Res<Setup> {
        let mut setup = Setup {
            repo,
            token,
            salt: String::new(),
            key: String::new(),
        };
        self.check_private(&setup).await?;
        let remote = self.get(&setup).await?;
        setup.salt = match &remote {
            Some(r) => r.sealed.salt.clone(),
            None => B64.encode(random::<16>()?),
        };
        let salt = B64.decode(&setup.salt).map_err(|_| UNREADABLE)?;
        setup.key = key_from(password, salt).await?;
        if let Some(r) = remote {
            unseal(&setup, &r.sealed)?;
        }
        Ok(setup)
    }
}

// ── On this device ──────────────────────────────────────────────────────────

fn file<R: Runtime>(app: &AppHandle<R>) -> Res<PathBuf> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("sync"))
}

/// Only this user of the computer can read it.
fn store(path: &Path, setup: &Setup) -> Res<()> {
    let bytes = serde_json::to_vec(setup).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let bytes = crate::platform::windows::protect(&bytes)?;
    let tmp = path.with_extension("new");
    let write = || {
        use std::io::Write;
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&tmp)?.write_all(&bytes)?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e: std::io::Error| format!("Couldn't save the settings: {e}"))
}

fn load(path: &Path) -> Option<Setup> {
    let bytes = fs::read(path).ok()?;
    #[cfg(windows)]
    let bytes = crate::platform::windows::unprotect(&bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn now() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH);
    t.map_or(0, |t| t.as_millis() as u64)
}

fn only_shell<R: Runtime>(webview: &Webview<R>) -> Res<()> {
    (webview.label() == SHELL)
        .then_some(())
        .ok_or_else(|| "not allowed".into())
}

/// The repo it syncs with, or nothing if sync is off.
#[tauri::command]
pub fn sync_repo<R: Runtime>(app: AppHandle<R>, webview: Webview<R>) -> Res<Option<String>> {
    only_shell(&webview)?;
    Ok(load(&file(&app)?).map(|s| s.repo))
}

/// Turn sync on. Nothing is kept unless the first sync works.
#[tauri::command]
pub async fn sync_start<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    address: String,
    token: String,
    password: String,
    lists: Lists,
) -> Res<Lists> {
    only_shell(&webview)?;
    let repo =
        repo(&address).ok_or("Write the repo as name/repo, for example me/anymeplayr-sync.")?;
    let token = token.trim().to_string();
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Paste the access key from GitHub.".into());
    }
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!(
            "The password needs at least {MIN_PASSWORD} characters."
        ));
    }
    let state = app.state::<Sync>();
    let _one = state.0.lock().await;
    let github = GitHub::new()?;
    let setup = github.join(repo, token, password).await?;
    let all = github.sync(&setup, &lists, now()).await?;
    store(&file(&app)?, &setup)?;
    log::info!("sync: on");
    Ok(all)
}

/// The lists of all devices, this one's included. Nothing if sync is off.
#[tauri::command]
pub async fn sync_now<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    lists: Lists,
) -> Res<Option<Lists>> {
    only_shell(&webview)?;
    let state = app.state::<Sync>();
    let _one = state.0.lock().await;
    let Some(setup) = load(&file(&app)?) else {
        return Ok(None);
    };
    GitHub::new()?.sync(&setup, &lists, now()).await.map(Some)
}

/// Forget the keys. The lists stay, here and in the repo.
#[tauri::command]
pub async fn sync_stop<R: Runtime>(app: AppHandle<R>, webview: Webview<R>) -> Res<()> {
    only_shell(&webview)?;
    let state = app.state::<Sync>();
    let _one = state.0.lock().await;
    match fs::remove_file(file(&app)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anymeplayr_core::sync::Watched;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const T: u64 = 1_800_000_000_000;

    /// A pretend GitHub with one repo: (its file, how often it was saved).
    struct Pretend {
        base: String,
        file: Arc<Mutex<(Option<String>, u32)>>,
    }

    fn pretend(private: bool) -> Pretend {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let file = Arc::new(Mutex::new((None::<String>, 0)));
        let state = file.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut length) = (Vec::new(), 0);
                loop {
                    let mut line = String::new();
                    lines.read_line(&mut line).unwrap();
                    let line = line.trim().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    head.push(line);
                }
                let mut body = vec![0; length];
                lines.read_exact(&mut body).unwrap();
                let mut f = state.lock().unwrap();
                let first = head[0].clone();
                let (status, answer) = if !head.contains(&"authorization: bearer good".into()) {
                    (401, json!({}))
                } else if first.starts_with("get /repos/me/lists http") {
                    (200, json!({ "private": private }))
                } else if first.starts_with("get /repos/me/lists/contents/anymeplayr-sync.json ") {
                    match &f.0 {
                        // In lines, like the real one.
                        Some(c) => (
                            200,
                            json!({ "content": format!("{}\n{}\n", &c[..60], &c[60..]), "sha": f.1.to_string() }),
                        ),
                        None => (404, json!({})),
                    }
                } else if first.starts_with("put /repos/me/lists/contents/anymeplayr-sync.json ") {
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(body["author"]["name"], "AnymePlayr");
                    assert_eq!(body["committer"]["name"], "AnymePlayr");
                    let sha = f.0.is_some().then(|| f.1.to_string());
                    if body["sha"].as_str() == sha.as_deref() {
                        *f = (body["content"].as_str().map(Into::into), f.1 + 1);
                        (200, json!({}))
                    } else {
                        (409, json!({}))
                    }
                } else {
                    (404, json!({}))
                };
                let answer = answer.to_string();
                write!(stream, "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        Pretend { base, file }
    }

    fn at(minute: f64, updated: u64) -> Lists {
        Lists {
            watching: vec![Watched {
                key: "example.com|a secret show".into(),
                show: "A Secret Show".into(),
                number: Some(5.0),
                name: None,
                page_url: "https://example.com/show/5".into(),
                position: minute * 60.0,
                duration: 1400.0,
                next_url: None,
                updated,
            }],
            ..Default::default()
        }
    }

    fn run<T>(f: impl Future<Output = T>) -> T {
        tauri::async_runtime::block_on(f)
    }

    #[test]
    fn two_devices_share_their_lists() {
        run(async {
            let p = pretend(true);
            let g = GitHub::at(p.base.clone()).unwrap();
            let join = |password: &str| g.join("me/lists".into(), "good".into(), password.into());

            let pc = join("a long password").await.unwrap();
            g.sync(&pc, &at(12.5, T), T).await.unwrap();
            let phone = join("a long password").await.unwrap();
            assert_eq!(pc.key, phone.key);
            let got = g.sync(&phone, &Lists::default(), T).await.unwrap();
            assert_eq!(got.watching[0].position, 750.0);

            // The phone goes on; the PC gets it.
            g.sync(&phone, &at(20.0, T + 5), T + 5).await.unwrap();
            let got = g.sync(&pc, &at(12.5, T), T + 9).await.unwrap();
            assert_eq!(got.watching[0].position, 1200.0);
            // Nothing new: nothing is saved.
            let saves = p.file.lock().unwrap().1;
            g.sync(&pc, &got, T + 9).await.unwrap();
            assert_eq!(p.file.lock().unwrap().1, saves);

            // GitHub can't read it.
            let stored = B64
                .decode(p.file.lock().unwrap().0.clone().unwrap())
                .unwrap();
            let stored = String::from_utf8(stored).unwrap();
            for word in ["Secret", "example.com", "good", "password"] {
                assert!(!stored.contains(word), "{word}");
            }

            let wrong = join("another password").await.err().unwrap();
            assert!(wrong.contains("password"), "{wrong}");
        });
    }

    #[test]
    fn a_faster_device_loses_nothing() {
        run(async {
            let p = pretend(true);
            let g = GitHub::at(p.base.clone()).unwrap();
            let s = g.join("me/lists".into(), "good".into(), "a long password".into());
            let s = s.await.unwrap();
            g.sync(&s, &at(1.0, T), T).await.unwrap();
            let old = g.get(&s).await.unwrap().unwrap().sha;
            g.sync(&s, &at(2.0, T + 1), T + 1).await.unwrap();
            // An old version can't replace the newer one.
            let put = g.put(&s, &at(1.0, T), Some(&old)).await.unwrap();
            assert!(matches!(put, Put::Changed));
            let put = g.put(&s, &at(1.0, T), None).await.unwrap();
            assert!(matches!(put, Put::Changed));
            // The file was deleted: it comes back.
            p.file.lock().unwrap().0 = None;
            g.sync(&s, &at(2.0, T + 1), T + 1).await.unwrap();
            assert!(p.file.lock().unwrap().0.is_some());
        });
    }

    #[test]
    fn says_what_is_wrong() {
        run(async {
            let join = |private: bool, repo: &str, token: &str| {
                let g = GitHub::at(pretend(private).base).unwrap();
                let (repo, token) = (repo.to_string(), token.to_string());
                async move {
                    g.join(repo, token, "a long password".into())
                        .await
                        .err()
                        .unwrap()
                }
            };
            assert!(join(false, "me/lists", "good").await.contains("public"));
            assert!(join(true, "me/lists", "bad").await.contains("access key"));
            assert!(
                join(true, "me/other", "good")
                    .await
                    .contains("find that repo")
            );
        });
    }

    #[test]
    fn the_setup_is_kept_for_this_user_only() {
        let path = std::env::temp_dir().join(format!("anymeplayr-sync-{}", std::process::id()));
        let setup = Setup {
            repo: "me/lists".into(),
            token: "good".into(),
            salt: "s".into(),
            key: "k".into(),
        };
        store(&path, &setup).unwrap();
        store(&path, &setup).unwrap(); // again, over the old one
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        #[cfg(windows)]
        assert!(!String::from_utf8_lossy(&fs::read(&path).unwrap()).contains("good"));
        assert_eq!(load(&path).unwrap().token, "good");
        fs::remove_file(&path).unwrap();
        assert!(load(&path).is_none());
    }
}
