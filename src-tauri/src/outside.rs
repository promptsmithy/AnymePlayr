//! Asks AniSkip where an episode's intro and outro are. Only when the user
//! turned it on: the show's name goes to AniList, to find the show's number,
//! and that number and the episode's go to AniSkip.

use crate::{helplog, views::SHELL};
use anymeplayr_core::outside::{Candidate, Found, Rule, pick, place, search_name, times};
use anymeplayr_core::skip::Skip;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Runtime, Webview};

const SEARCH: &str = "https://graphql.anilist.co";
const QUERY: &str = "query($s:String){Page(perPage:15){media(search:$s,type:ANIME){\
    idMal title{romaji english native}synonyms format episodes}}}";
const TIMES: &str = "https://api.aniskip.com/v2";
const MAX_BYTES: usize = 1024 * 1024;
const KEPT: usize = 50;

/// A show, and where its later episodes are.
type Show = (Candidate, Vec<Rule>);

/// What was found, so that each show is looked up once.
#[derive(Default)]
pub struct Outside {
    shows: Mutex<HashMap<String, Option<Show>>>,
    /// A service asked to be left alone until then.
    rest: Mutex<Option<Instant>>,
}

#[derive(serde::Deserialize)]
struct Search {
    data: SearchData,
}
#[derive(serde::Deserialize)]
struct SearchData {
    #[serde(rename = "Page")]
    page: SearchPage,
}
#[derive(serde::Deserialize)]
struct SearchPage {
    media: Vec<Candidate>,
}
#[derive(serde::Deserialize)]
struct Rules {
    rules: Vec<Rule>,
}
#[derive(serde::Deserialize)]
struct Times {
    results: Vec<Found>,
}

impl Outside {
    /// The answer, or nothing if the service has none (404).
    async fn ask<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<Option<T>, String> {
        if self
            .rest
            .lock()
            .unwrap()
            .is_some_and(|t| Instant::now() < t)
        {
            return Err("too many requests, waiting".into());
        }
        let error = |e: reqwest::Error| e.without_url().to_string();
        let mut res = request
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(error)?;
        if res.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let wait = res.headers().get(reqwest::header::RETRY_AFTER);
            let wait = wait.and_then(|v| v.to_str().ok()?.parse().ok());
            let wait = Duration::from_secs(wait.unwrap_or(60u64).clamp(1, 3600));
            *self.rest.lock().unwrap() = Some(Instant::now() + wait);
            return Err("too many requests".into());
        }
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !res.status().is_success() {
            return Err(format!("status {}", res.status().as_u16()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(error)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BYTES {
                return Err("answer too large".into());
            }
        }
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|e| e.to_string())
    }

    async fn show(&self, name: &str) -> Result<Option<Show>, String> {
        if let Some(known) = self.shows.lock().unwrap().get(name) {
            return Ok(known.clone());
        }
        let http = crate::proxy::client();
        let question = serde_json::json!({ "query": QUERY, "variables": { "s": name } });
        let request = http
            .post(SEARCH)
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(question.to_string());
        let found = self.ask::<Search>(request).await?;
        let all = found.map(|f| f.data.page.media).unwrap_or_default();
        let show = match pick(name, &all) {
            Some(c) => {
                let id = c.id_mal.unwrap_or_default();
                let request = http.get(format!("{TIMES}/relation-rules/{id}"));
                let rules = self.ask::<Rules>(request).await?;
                Some((c.clone(), rules.map(|r| r.rules).unwrap_or_default()))
            }
            None => None,
        };
        let mut shows = self.shows.lock().unwrap();
        if shows.len() >= KEPT {
            shows.clear();
        }
        shows.insert(name.into(), show.clone());
        Ok(show)
    }

    async fn find(&self, show: &str, number: u32, duration: f64) -> Result<Vec<Skip>, String> {
        let Some(name) = search_name(show) else {
            return Ok(Vec::new());
        };
        let Some((show, rules)) = self.show(&name).await? else {
            helplog::line("intro times: show not recognised");
            return Ok(Vec::new());
        };
        let Some((id, number)) = place(&show, number, &rules) else {
            helplog::line("intro times: no such episode");
            return Ok(Vec::new());
        };
        let request = crate::proxy::client().get(format!(
            "{TIMES}/skip-times/{id}/{number}?types=op&types=ed&types=mixed-op&types=mixed-ed\
             &episodeLength={duration:.3}"
        ));
        let given = self.ask::<Times>(request).await?;
        let given = given.map(|t| t.results).unwrap_or_default();
        let out = times(&given, duration);
        helplog::line(&format!(
            "intro times: {} given, for this video: {:?}",
            given.len(),
            out.iter().map(|s| s.kind).collect::<Vec<_>>()
        ));
        Ok(out)
    }
}

/// The intro and outro of this episode as AniSkip has them; none if unknown.
#[tauri::command]
pub async fn outside_skips<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    show: String,
    number: u32,
    duration: f64,
) -> Result<Vec<Skip>, String> {
    if webview.label() != SHELL {
        return Err("not allowed".into());
    }
    if !(60.0..=6.0 * 3600.0).contains(&duration) {
        return Ok(Vec::new());
    }
    let found = app.state::<Outside>().find(&show, number, duration).await;
    found.inspect_err(|e| helplog::line(&format!("intro times: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the real services: `SHOW="name|1|1435" cargo test -p anymeplayr
    /// real_times -- --ignored --nocapture`, several separated by `;`.
    #[test]
    #[ignore]
    fn real_times() {
        let outside = Outside::default();
        for one in std::env::var("SHOW").unwrap().split(';') {
            let p: Vec<&str> = one.split('|').collect();
            let (number, duration) = (p[1].parse().unwrap(), p[2].parse().unwrap());
            let found = tauri::async_runtime::block_on(outside.find(p[0], number, duration));
            println!("{one}: {found:?}");
        }
    }
}
