//! The lists that sync between a person's devices, and how two copies become
//! one: for each show or favourite the newest change wins. Every device gets
//! the same result, whichever syncs first.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use url::Url;

/// As many as the shell keeps.
const MAX_WATCHING: usize = 40;
const MAX_FAVOURITES: usize = 500;
/// What was removed is remembered this long, so a device that was off for a
/// while doesn't bring it back.
const REMOVED_FOR: u64 = 180 * 24 * 3600 * 1000;
const MAX_REMOVED: usize = 500;
const MAX_TEXT: usize = 4096;
/// A device whose clock is ahead must not win forever.
const CLOCK: u64 = 3600 * 1000;

/// Continue watching: one per show and site.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watched {
    pub key: String,
    pub show: String,
    pub number: Option<f64>,
    pub name: Option<String>,
    pub page_url: String,
    pub position: f64,
    pub duration: f64,
    pub next_url: Option<String>,
    /// Milliseconds since 1970, like every time here.
    pub updated: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Favourite {
    /// The same for two addresses of one page.
    pub key: String,
    pub title: String,
    pub url: String,
    pub added: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lists {
    pub watching: Vec<Watched>,
    pub favourites: Vec<Favourite>,
    /// When something was removed: "w:" or "f:" and its key.
    pub removed: BTreeMap<String, u64>,
}

fn web(url: &str) -> bool {
    url.len() <= MAX_TEXT && Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// Two copies as one. `now` in milliseconds.
pub fn merge(a: &Lists, b: &Lists, now: u64) -> Lists {
    let time = |t: u64| if t > now + CLOCK { now } else { t };

    let mut removed: BTreeMap<String, u64> = BTreeMap::new();
    for (key, at) in a.removed.iter().chain(&b.removed) {
        let at = time(*at);
        if key.len() <= MAX_TEXT && at + REMOVED_FOR > now {
            let e = removed.entry(key.clone()).or_default();
            *e = at.max(*e);
        }
    }
    if removed.len() > MAX_REMOVED {
        let mut times: Vec<u64> = removed.values().copied().collect();
        times.sort_unstable_by(|x, y| y.cmp(x));
        let oldest = times[MAX_REMOVED - 1];
        removed.retain(|_, at| *at >= oldest);
    }
    let gone = |kind: &str, key: &str, at: u64| {
        removed
            .get(&format!("{kind}:{key}"))
            .is_some_and(|r| *r >= at)
    };

    let mut shows: HashMap<String, Watched> = HashMap::new();
    for w in a.watching.iter().chain(&b.watching) {
        let w = Watched {
            updated: time(w.updated),
            next_url: w.next_url.clone().filter(|u| web(u)),
            ..w.clone()
        };
        let short = |s: &str| s.len() <= MAX_TEXT;
        if !web(&w.page_url)
            || !(short(&w.key) && short(&w.show) && w.name.as_deref().is_none_or(short))
            || gone("w", &w.key, w.updated)
        {
            continue;
        }
        match shows.get(&w.key) {
            // At the same moment: the further one, on every device.
            Some(o) if (o.updated, o.position) >= (w.updated, w.position) => {}
            _ => {
                shows.insert(w.key.clone(), w);
            }
        }
    }
    let mut watching: Vec<Watched> = shows.into_values().collect();
    watching.sort_by(|x, y| y.updated.cmp(&x.updated).then_with(|| x.key.cmp(&y.key)));
    watching.truncate(MAX_WATCHING);

    let mut pages: BTreeMap<&str, Favourite> = BTreeMap::new();
    for f in a.favourites.iter().chain(&b.favourites) {
        let new = Favourite {
            added: time(f.added),
            ..f.clone()
        };
        if !web(&f.url)
            || f.key.len() > MAX_TEXT
            || f.title.len() > MAX_TEXT
            || gone("f", &f.key, new.added)
        {
            continue;
        }
        match pages.get(f.key.as_str()) {
            Some(o) if (o.added, &o.url, &o.title) >= (new.added, &new.url, &new.title) => {}
            _ => {
                pages.insert(&f.key, new);
            }
        }
    }
    // In the order they were added, as the shell shows them.
    let mut favourites: Vec<Favourite> = pages.into_values().collect();
    favourites.sort_by(|x, y| x.added.cmp(&y.added).then_with(|| x.key.cmp(&y.key)));
    favourites.truncate(MAX_FAVOURITES);

    Lists {
        watching,
        favourites,
        removed,
    }
}

/// "owner/name" from what the person typed: that, or the repo's address.
pub fn repo(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").unwrap_or(s);
    let s = s.strip_prefix("github.com/").unwrap_or(s);
    let s = s.strip_suffix(".git").unwrap_or(s);
    let (owner, name) = s.split_once('/')?;
    let ok = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && !p.chars().all(|c| c == '.')
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn show(key: &str, number: f64, position: f64, updated: u64) -> Watched {
        Watched {
            key: key.into(),
            show: key.into(),
            number: Some(number),
            name: None,
            page_url: format!("https://example.com/{key}/{number}"),
            position,
            duration: 1400.0,
            next_url: None,
            updated,
        }
    }
    fn favourite(key: &str, added: u64) -> Favourite {
        Favourite {
            key: key.into(),
            title: key.into(),
            url: format!("https://{key}/"),
            added,
        }
    }
    /// Both ways round, and again with the result: always the same.
    fn both(a: &Lists, b: &Lists) -> Lists {
        let m = merge(a, b, NOW);
        assert_eq!(m, merge(b, a, NOW));
        assert_eq!(m, merge(&m, a, NOW));
        assert_eq!(m, merge(b, &m, NOW + 1000));
        m
    }

    #[test]
    fn the_last_watched_wins() {
        let pc = Lists {
            watching: vec![
                show("a", 5.0, 750.0, NOW - 10),
                show("b", 1.0, 60.0, NOW - 900),
            ],
            ..Default::default()
        };
        let phone = Lists {
            watching: vec![
                show("a", 4.0, 1300.0, NOW - 500),
                show("c", 2.0, 90.0, NOW - 100),
            ],
            ..Default::default()
        };
        let m = both(&pc, &phone);
        let got: Vec<_> = m
            .watching
            .iter()
            .map(|w| (w.key.as_str(), w.number))
            .collect();
        assert_eq!(got, [("a", Some(5.0)), ("c", Some(2.0)), ("b", Some(1.0))]);
        assert_eq!(m.watching[0].position, 750.0);
    }

    #[test]
    fn removed_stays_removed_until_used_again() {
        let old = Lists {
            watching: vec![show("a", 5.0, 750.0, NOW - 1000)],
            favourites: vec![favourite("x.example", NOW - 1000)],
            ..Default::default()
        };
        let removed = Lists {
            removed: [("w:a".into(), NOW - 500), ("f:x.example".into(), NOW - 500)].into(),
            ..Default::default()
        };
        let m = both(&old, &removed);
        assert!(m.watching.is_empty() && m.favourites.is_empty());

        let again = Lists {
            watching: vec![show("a", 6.0, 30.0, NOW - 100)],
            favourites: vec![favourite("x.example", NOW - 100)],
            ..Default::default()
        };
        let m = both(&m, &again);
        assert_eq!((m.watching.len(), m.favourites.len()), (1, 1));
        // And in the end it's forgotten.
        assert!(merge(&removed, &old, NOW + REMOVED_FOR).removed.is_empty());
    }

    #[test]
    fn favourites_keep_their_order() {
        let a = Lists {
            favourites: vec![favourite("z.example", 1), favourite("a.example", 2)],
            ..Default::default()
        };
        let b = Lists {
            favourites: vec![favourite("m.example", NOW - 5), favourite("a.example", 2)],
            ..Default::default()
        };
        let keys: Vec<_> = both(&a, &b).favourites.into_iter().map(|f| f.key).collect();
        assert_eq!(keys, ["z.example", "a.example", "m.example"]);
    }

    #[test]
    fn a_wrong_clock_or_address_does_no_harm() {
        let mut bad = show("bad", 1.0, 1.0, NOW - 1);
        bad.page_url = "javascript:alert(1)".into();
        let a = Lists {
            watching: vec![show("a", 9.0, 5.0, NOW * 2), bad],
            ..Default::default()
        };
        let m = both(&a, &Lists::default());
        assert_eq!(m.watching.len(), 1);
        assert_eq!(m.watching[0].updated, NOW);
    }

    #[test]
    fn repo_names() {
        for s in [
            "me/anymeplayr-sync",
            " https://github.com/me/anymeplayr-sync/ ",
            "github.com/me/anymeplayr-sync.git",
        ] {
            assert_eq!(repo(s).as_deref(), Some("me/anymeplayr-sync"));
        }
        for s in [
            "me",
            "",
            "me/..",
            "me/a/b",
            "me/a?x=1",
            "https://example.com/me/a",
        ] {
            assert_eq!(repo(s), None, "{s}");
        }
    }
}
