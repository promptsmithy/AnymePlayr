//! Ad blocker: keeps the filter lists up to date and the site view's rules in
//! step with them and with the settings. The conversion is in `anymeplayr-adblock`,
//! the WebKit part in `platform::webkit_rules`. Windows has no such rules:
//! `platform::windows` asks `anymeplayr_adblock::Blocker` about each request.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tokio::sync::Notify;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    /// Sites where nothing is blocked.
    pub allowed: Vec<String>,
    /// Ids of the built-in lists that are turned off.
    #[serde(default)]
    pub off: Vec<String>,
    /// Addresses of lists the user added.
    #[serde(default)]
    pub lists: Vec<String>,
    /// The user's own filters, one per line.
    #[serde(default)]
    pub rules: String,
}

const MAX_CUSTOM_LISTS: usize = 20;
const MAX_OWN_RULES: usize = 200_000;

/// The address of a filter list as typed: https only, and not on the user's
/// own network.
pub fn list_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let full = match typed.contains("://") {
        true => typed.to_owned(),
        false => format!("https://{typed}"),
    };
    url::Url::parse(&full)
        .ok()
        .filter(|u| u.scheme() == "https" && anymeplayr_core::netguard::is_public_http(u))
        .map(String::from)
}

#[derive(Debug, Clone, Serialize)]
pub struct ListStatus {
    pub id: String,
    pub name: String,
    pub url: String,
    pub custom: bool,
    pub on: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    /// This system has an ad blocker.
    pub supported: bool,
    /// Rules in use now (0: none).
    pub rules: usize,
    /// When the lists were last downloaded (Unix time, seconds).
    pub updated: Option<u64>,
    /// Lists are being downloaded or rules compiled.
    pub working: bool,
    pub lists: Vec<ListStatus>,
    /// Lines of the user's own filters that can't be used.
    pub ignored: Vec<String>,
}

#[derive(Default)]
pub struct Adblock {
    settings: Mutex<Settings>,
    status: Mutex<Status>,
    changed: Notify,
}

impl Adblock {
    /// Called by the shell at startup and on every change.
    pub fn set(&self, mut settings: Settings) {
        settings.allowed = settings
            .allowed
            .iter()
            .take(500)
            .filter_map(|h| anymeplayr_adblock::clean_host(h))
            .collect();
        settings.lists = settings
            .lists
            .iter()
            .take(MAX_CUSTOM_LISTS)
            .filter_map(|u| list_address(u))
            .collect();
        if settings.rules.len() > MAX_OWN_RULES {
            let mut end = MAX_OWN_RULES;
            while !settings.rules.is_char_boundary(end) {
                end -= 1;
            }
            settings.rules.truncate(end);
        }
        *self.settings.lock().unwrap() = settings;
        self.changed.notify_one();
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub use worker::start;

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod worker {
    use super::{Adblock, ListStatus, Settings};
    #[cfg(not(windows))]
    use crate::platform::webkit_rules;
    use anymeplayr_adblock::DEFAULT_LISTS;
    #[cfg(not(windows))]
    use anymeplayr_adblock::MAX_RULES;
    #[cfg(not(windows))]
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tauri::{AppHandle, Manager, Runtime};

    const REFRESH: Duration = Duration::from_secs(24 * 3600);
    const RETRY: Duration = Duration::from_secs(10 * 60);
    const CHECK: Duration = Duration::from_secs(3600);
    const MAX_LIST_BYTES: usize = 20_000_000;
    /// Own filters tried one by one if WebKit refuses them together.
    #[cfg(not(windows))]
    const MAX_SINGLE_CHECKS: usize = 300;

    /// EasyList as of `BUNDLED_DATE` (Unix seconds), so that ads are blocked
    /// on the very first start and offline (scripts/easylist.sh).
    const BUNDLED: (&str, &[u8]) = ("easylist", include_bytes!("../lists/easylist.txt.gz"));
    const BUNDLED_DATE: &str = include_str!("../lists/easylist.date");

    /// Put the bundled list in the cache if nothing was downloaded yet. It
    /// keeps its own date, so `refresh` replaces it as soon as it can.
    fn seed(dir: &Path) -> std::io::Result<()> {
        let file = cache_file(dir, BUNDLED.0);
        if file.exists() {
            return Ok(());
        }
        let part = file.with_extension("part");
        let mut out = fs::File::create(&part)?;
        std::io::copy(&mut flate2::read::GzDecoder::new(BUNDLED.1), &mut out)?;
        let date = BUNDLED_DATE.trim().parse().unwrap_or(0);
        out.set_modified(UNIX_EPOCH + Duration::from_secs(date))?;
        drop(out);
        fs::rename(&part, &file)
    }

    /// Start the worker. It waits for the shell to send the settings first.
    pub fn start<R: Runtime>(app: &AppHandle<R>) {
        let Ok(dir) = app.path().app_data_dir().map(|d| d.join("adblock")) else {
            log::error!("adblock: no data folder");
            return;
        };
        if let Err(e) = fs::create_dir_all(&dir) {
            log::error!("adblock: {}: {e}", dir.display());
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<Adblock>();
            state.status.lock().unwrap().supported = true;
            let folder = dir.clone();
            let seeded = tauri::async_runtime::spawn_blocking(move || seed(&folder)).await;
            if let Ok(Err(e)) = seeded {
                log::warn!("adblock: bundled list: {e}");
            }
            state.changed.notified().await;
            // Why a list couldn't be downloaded.
            let mut errors: HashMap<String, String> = HashMap::new();
            loop {
                let settings = state.settings.lock().unwrap().clone();
                let sources = sources(&settings);
                errors.retain(|id, _| sources.iter().any(|s| s.id == *id));
                show_lists(&state, &settings, &dir, &errors);
                let mut wait = CHECK;
                if settings.enabled {
                    state.status.lock().unwrap().working = true;
                    // Use what's there at once, then look for newer lists.
                    let mut bad = apply(&app, &dir, &settings, &sources).await;
                    if refresh(&dir, &sources, &mut errors).await {
                        bad = apply(&app, &dir, &settings, &sources).await;
                    }
                    if !errors.is_empty() {
                        wait = RETRY;
                    }
                    let mut shown = errors.clone();
                    for id in bad {
                        shown.insert(id, "WebKit can't use this list.".into());
                    }
                    show_lists(&state, &settings, &dir, &shown);
                    state.status.lock().unwrap().working = false;
                } else {
                    #[cfg(not(windows))]
                    webkit_rules::activate(&app, Vec::new());
                    #[cfg(windows)]
                    crate::platform::windows::set_blocker(None);
                    state.status.lock().unwrap().rules = 0;
                }
                // Until the settings change, or it's time to look for new lists.
                let _ = tokio::time::timeout(wait, state.changed.notified()).await;
            }
        });
    }

    /// A list in use.
    struct Source {
        id: String,
        url: String,
        custom: bool,
    }

    fn sources(settings: &Settings) -> Vec<Source> {
        let built_in = DEFAULT_LISTS
            .iter()
            .filter(|l| !settings.off.iter().any(|o| o == l.id))
            .map(|l| Source {
                id: l.id.into(),
                url: l.url.into(),
                custom: false,
            });
        let custom = settings.lists.iter().map(|url| Source {
            id: anymeplayr_adblock::custom_id(url),
            url: url.clone(),
            custom: true,
        });
        built_in.chain(custom).collect()
    }

    fn show_lists(
        state: &Adblock,
        settings: &Settings,
        dir: &Path,
        errors: &HashMap<String, String>,
    ) {
        let built_in = DEFAULT_LISTS.iter().map(|l| ListStatus {
            id: l.id.into(),
            name: l.name.into(),
            url: l.url.into(),
            custom: false,
            on: !settings.off.iter().any(|o| o == l.id),
            error: errors.get(l.id).cloned(),
        });
        let custom = settings.lists.iter().map(|url| {
            let id = anymeplayr_adblock::custom_id(url);
            let title = fs::read_to_string(cache_file(dir, &id))
                .ok()
                .and_then(|t| anymeplayr_adblock::list_title(&t));
            ListStatus {
                name: title.unwrap_or_else(|| {
                    let rest = url.trim_start_matches("https://");
                    rest.trim_end_matches('/').to_owned()
                }),
                url: url.clone(),
                custom: true,
                on: true,
                error: errors.get(&id).cloned(),
                id,
            }
        });
        let lists = built_in.chain(custom).collect();
        state.status.lock().unwrap().lists = lists;
    }

    fn cache_file(dir: &Path, id: &str) -> PathBuf {
        dir.join(format!("{id}.txt"))
    }

    fn age(file: &Path) -> Option<Duration> {
        fs::metadata(file).ok()?.modified().ok()?.elapsed().ok()
    }

    /// Download the lists that are missing or a day old. A failed download
    /// keeps the old file. True if something changed.
    async fn refresh(dir: &Path, sources: &[Source], errors: &mut HashMap<String, String>) -> bool {
        // Lists the user removed.
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("custom-")
                && !sources.iter().any(|s| name.starts_with(s.id.as_str()))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        let client = crate::proxy::client();
        let mut new = false;
        for s in sources {
            let file = cache_file(dir, &s.id);
            if age(&file).is_some_and(|a| a < REFRESH) {
                errors.remove(&s.id);
                continue;
            }
            let result = download(&client, s).await.and_then(|text| {
                let changed = fs::read_to_string(&file).ok().as_deref() != Some(&text);
                // Through a second file, so a crash can't leave half a list.
                let part = file.with_extension("part");
                fs::write(&part, text)
                    .and_then(|()| fs::rename(&part, &file))
                    .map_err(|e| format!("Couldn't be saved: {e}"))?;
                Ok(changed)
            });
            match result {
                Ok(changed) => {
                    new |= changed;
                    errors.remove(&s.id);
                }
                Err(e) => {
                    log::warn!("adblock: {}: {e}", s.id);
                    errors.insert(s.id.clone(), e);
                }
            }
        }
        new
    }

    async fn download(client: &reqwest::Client, source: &Source) -> Result<String, String> {
        let offline = |e: reqwest::Error| {
            log::warn!("adblock: {}: {e}", source.id);
            "Couldn't be downloaded. Check the address and your connection.".to_string()
        };
        let mut res = client
            .get(&source.url)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(offline)?;
        if !res.status().is_success() {
            return Err(format!(
                "The server answered with an error ({}).",
                res.status().as_u16()
            ));
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(offline)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_LIST_BYTES {
                return Err("This list is too large.".into());
            }
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        let good = if source.custom {
            anymeplayr_adblock::has_rules(&anymeplayr_adblock::normalize(&text))
        } else {
            anymeplayr_adblock::looks_like_list(&text)
        };
        good.then_some(text)
            .ok_or_else(|| "This address isn't a filter list.".into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bundled_list_is_used_until_a_newer_one_is_there() {
            let dir = std::env::temp_dir().join(format!("anymeplayr-seed-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let file = cache_file(&dir, BUNDLED.0);
            seed(&dir).unwrap();
            let text = fs::read_to_string(&file).unwrap();
            assert!(anymeplayr_adblock::looks_like_list(&text));
            let date = fs::metadata(&file).unwrap().modified().unwrap();
            let secs = date.duration_since(UNIX_EPOCH).unwrap().as_secs();
            assert_eq!(secs.to_string(), BUNDLED_DATE.trim());
            // A downloaded one stays.
            fs::write(&file, "newer").unwrap();
            seed(&dir).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), "newer");
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The last complete compile.
    #[cfg(not(windows))]
    #[derive(Serialize, Deserialize)]
    struct Compiled {
        name: String,
        parts: usize,
        rules: usize,
        /// Lists WebKit refused.
        bad: Vec<String>,
        /// Own filters that can't be used.
        ignored: Vec<String>,
    }

    /// Can WebKit compile these filters by themselves? One bad rule would make
    /// it refuse everything it's compiled with.
    #[cfg(not(windows))]
    async fn compiles<R: Runtime>(app: &AppHandle<R>, text: &str) -> bool {
        let text = text.to_owned();
        let Ok(parts) = tauri::async_runtime::spawn_blocking(move || {
            anymeplayr_adblock::content_rules(&[text], &[], MAX_RULES)
        })
        .await
        else {
            return false;
        };
        for json in parts {
            if !webkit_rules::load(app, "anymeplayr-check".into(), Some(json)).await {
                return false;
            }
        }
        true
    }

    /// The own filters that work, and the lines that don't.
    #[cfg(not(windows))]
    async fn check_own<R: Runtime>(app: &AppHandle<R>, text: &str) -> (String, Vec<String>) {
        let mut ignored = anymeplayr_adblock::unusable_lines(text);
        let mut lines: Vec<&str> = text
            .lines()
            .filter(|l| !ignored.iter().any(|i| i == l))
            .collect();
        if !compiles(app, &lines.join("\n")).await {
            let mut good = Vec::new();
            for (n, l) in lines.into_iter().enumerate() {
                if n < MAX_SINGLE_CHECKS && compiles(app, l).await {
                    good.push(l);
                } else {
                    ignored.push(l.to_owned());
                }
            }
            lines = good;
        }
        (lines.join("\n"), ignored)
    }

    /// The cached lists as text, and when the newest was downloaded.
    fn read_lists<'a>(
        dir: &Path,
        sources: &'a [Source],
    ) -> (Vec<(&'a Source, String)>, Option<u64>) {
        let mut updated = None;
        let mut lists = Vec::new();
        for s in sources {
            let file = cache_file(dir, &s.id);
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let time = fs::metadata(&file).and_then(|m| m.modified()).ok();
            updated = updated.max(time);
            let text = match s.custom {
                true => anymeplayr_adblock::normalize(&text),
                false => text,
            };
            lists.push((s, text));
        }
        let updated = updated
            .and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        (lists, updated)
    }

    /// Check the site view's requests against the cached lists and current
    /// settings from now on. No list is refused as a whole here.
    #[cfg(windows)]
    async fn apply<R: Runtime>(
        app: &AppHandle<R>,
        dir: &Path,
        settings: &Settings,
        sources: &[Source],
    ) -> Vec<String> {
        let started = std::time::Instant::now();
        let (lists, updated) = read_lists(dir, sources);
        let own = anymeplayr_adblock::normalize(&settings.rules);
        let ignored = anymeplayr_adblock::unusable_requests(&own);
        let mut texts: Vec<String> = lists.into_iter().map(|(_, t)| t).collect();
        texts.push(own);
        let allowed = settings.allowed.clone();
        let made = tauri::async_runtime::spawn_blocking(move || {
            anymeplayr_adblock::Blocker::new(&texts, &allowed)
        });
        let Ok(blocker) = made.await else {
            return Vec::new(); // keep the rules in use
        };
        let rules = blocker.rules();
        log::info!("adblock: {rules} rules in {:?}", started.elapsed());
        crate::platform::windows::set_blocker(Some(blocker));
        let state = app.state::<Adblock>();
        let mut s = state.status.lock().unwrap();
        (s.rules, s.updated, s.ignored) = (rules, updated, ignored);
        Vec::new()
    }

    /// Put the rules for the cached lists and current settings in the site
    /// view: the ones WebKit compiled earlier if they still fit, else new
    /// ones. Returns the lists it couldn't use.
    #[cfg(not(windows))]
    async fn apply<R: Runtime>(
        app: &AppHandle<R>,
        dir: &Path,
        settings: &Settings,
        sources: &[Source],
    ) -> Vec<String> {
        let state = app.state::<Adblock>();
        let allowed = settings.allowed.clone();
        let (lists, updated) = read_lists(dir, sources);
        let own = anymeplayr_adblock::normalize(&settings.rules);
        let name = {
            let mut all: Vec<&str> = lists.iter().map(|(_, t)| t.as_str()).collect();
            all.push(&own);
            anymeplayr_adblock::fingerprint(&all, &allowed)
        };
        let show = |c: &Compiled| {
            let mut s = state.status.lock().unwrap();
            (s.rules, s.updated) = (c.rules, updated);
            s.ignored = c.ignored.clone();
        };
        let ids = |n: usize| -> Vec<String> {
            (0..n).map(|i| format!("anymeplayr-{name}-{i}")).collect()
        };
        let started = std::time::Instant::now();

        let note = dir.join("compiled");
        let saved = fs::read(&note)
            .ok()
            .and_then(|b| serde_json::from_slice::<Compiled>(&b).ok())
            .filter(|c| c.name == name);
        if let Some(saved) = saved {
            let mut all = true;
            for id in ids(saved.parts) {
                all &= webkit_rules::load(app, id, None).await;
            }
            if all {
                webkit_rules::activate(app, ids(saved.parts));
                log::info!(
                    "adblock: {} saved rules in {:?}",
                    saved.rules,
                    started.elapsed()
                );
                show(&saved);
                return saved.bad;
            }
        }

        let mut bad = Vec::new();
        let mut texts = Vec::new();
        for (s, text) in lists {
            if s.custom && !compiles(app, &text).await {
                log::warn!("adblock: WebKit refuses {}", s.url);
                bad.push(s.id.clone());
            } else {
                texts.push(text);
            }
        }
        let (own, ignored) = check_own(app, &own).await;
        texts.push(own);

        let Ok((parts, rules)) = tauri::async_runtime::spawn_blocking(move || {
            let parts = anymeplayr_adblock::content_rules(&texts, &allowed, MAX_RULES);
            let rules = parts
                .iter()
                .map(|p| p.matches("\"trigger\"").count())
                .sum::<usize>();
            (parts, rules)
        })
        .await
        else {
            return bad;
        };
        // One at a time: compiling needs a lot of memory for a phone.
        let ids = ids(parts.len());
        let mut good = Vec::new();
        for (id, json) in ids.iter().zip(parts) {
            if webkit_rules::load(app, id.clone(), Some(json)).await {
                good.push(id.clone());
            }
        }
        if good.is_empty() && !ids.is_empty() {
            return bad; // keep the rules in use
        }
        log::info!(
            "adblock: compiled {rules} rules ({}/{} lists) in {:?}",
            good.len(),
            ids.len(),
            started.elapsed()
        );
        let compiled = Compiled {
            name: name.clone(),
            parts: ids.len(),
            rules,
            bad,
            ignored,
        };
        if good.len() == ids.len()
            && let Ok(json) = serde_json::to_vec(&compiled)
        {
            let _ = fs::write(&note, json);
        }
        webkit_rules::activate(app, good);
        show(&compiled);
        compiled.bad
    }
}

#[cfg(test)]
mod tests {
    use super::list_address;

    #[test]
    fn list_addresses() {
        let ok = |s| list_address(s);
        assert_eq!(
            ok(" lists.example/a.txt ").as_deref(),
            Some("https://lists.example/a.txt")
        );
        for bad in [
            "",
            "http://lists.example/a.txt",
            "https://192.168.1.1/a",
            "file:///etc/hosts",
            "two words",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
    }
}
