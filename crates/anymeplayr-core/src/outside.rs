//! Intro and outro times from a public database, for an episode known only by
//! the show's name and its number on the site.

use crate::skip::{Skip, SkipKind, clean};
use serde::Deserialize;

/// A show that a search by name gave.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Candidate {
    /// Its number in the database of times.
    pub id_mal: Option<u32>,
    pub title: Titles,
    pub synonyms: Vec<String>,
    pub format: Option<String>,
    pub episodes: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Titles {
    pub romaji: Option<String>,
    pub english: Option<String>,
    pub native: Option<String>,
}

/// Words sites add to a show's name.
const EXTRA: [&str; 10] = [
    "sub",
    "subbed",
    "dub",
    "dubbed",
    "subtitles",
    "online",
    "free",
    "hd",
    "uncensored",
    "tv",
];

/// The words of a name that count. "Show: 2nd Season (Dub)" → show, season, 2.
pub(crate) fn words(name: &str) -> Vec<String> {
    let name = name
        .to_lowercase()
        .replace('×', "x")
        .replace(['\'', '’'], "");
    let all: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let (word, next) = (all[i], all.get(i + 1).copied().unwrap_or(""));
        let ordinal = ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|end| word.strip_suffix(end))
            .filter(|n| n.parse::<u32>().is_ok());
        let short = word.strip_prefix('s').filter(|n| n.parse::<u32>().is_ok());
        if let (Some(n), "season") = (ordinal, next) {
            out.extend(["season".into(), n.into()]);
            i += 1;
        } else if let (Some(n), true) = (short, i > 0) {
            out.extend(["season".into(), n.into()]);
        } else if word == "english" && EXTRA.contains(&next) {
            i += 1;
        } else if i == 0 || !(word == "the" || EXTRA.contains(&word)) {
            out.push(word.into());
        }
        i += 1;
    }
    // The first season is rarely called that.
    if out.len() > 2 && out.ends_with(&["season".into(), "1".into()]) {
        out.truncate(out.len() - 2);
    }
    out
}

/// What to search for: the name without what sites add to it. Otherwise as
/// written, since the search needs the apostrophes.
pub fn search_name(show: &str) -> Option<String> {
    let kept = words(show);
    let first_season = !kept.contains(&"season".to_string());
    let extra = |part: &str| {
        let part = part
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        part == "english" || part.split('/').all(|w| EXTRA.contains(&w))
    };
    let mut name: Vec<&str> = show.split_whitespace().collect();
    if first_season && let Some(at) = name.iter().position(|w| w.eq_ignore_ascii_case("season")) {
        name.truncate(at);
    }
    let first = name.first().copied();
    name.retain(|w| Some(*w) == first || !extra(w));
    let name = name.join(" ");
    (kept.concat().chars().count() >= 2 && name.len() <= 200).then_some(name)
}

/// The show with exactly this name. None if there's no such show, or more
/// than one: wrong times are worse than none.
pub fn pick<'a>(show: &str, all: &'a [Candidate]) -> Option<&'a Candidate> {
    let wanted = words(show);
    let same = |name: &String| words(name) == wanted;
    let titled = |c: &&Candidate| {
        let t = &c.title;
        [&t.romaji, &t.english, &t.native]
            .into_iter()
            .flatten()
            .any(same)
    };
    let usable = || all.iter().filter(|c| c.id_mal.is_some());
    let mut found: Vec<&Candidate> = usable().filter(titled).collect();
    if found.is_empty() {
        found = usable().filter(|c| c.synonyms.iter().any(same)).collect();
    }
    if found.is_empty() {
        // "Show" for "Show: Its Subtitle", but not for its later seasons.
        let short = |t: &String| {
            let later = ["season", "part", "movie", "film", "special", "ova"];
            let full = words(t);
            t.split_once(':').is_some_and(|(s, _)| words(s) == wanted)
                && !full.iter().any(|w| later.contains(&w.as_str()))
        };
        found = usable()
            .filter(|c| {
                [&c.title.romaji, &c.title.english]
                    .into_iter()
                    .flatten()
                    .any(short)
            })
            .collect();
    }
    if found.len() > 1 {
        // A series and its film often share the name.
        found.retain(|c| c.format.as_deref().is_some_and(|f| f.starts_with("TV")));
    }
    (found.len() == 1).then(|| found[0])
}

/// Sites that count on through the seasons: episodes `from` of one show are
/// episodes `to` of another.
#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub from: Span,
    pub to: To,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Span {
    pub start: u32,
    /// Missing or "?" while the show still runs.
    #[serde(default)]
    pub end: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct To {
    pub mal_id: u32,
    pub start: u32,
}

/// The show and number the database uses for this episode.
pub fn place(show: &Candidate, number: u32, rules: &[Rule]) -> Option<(u32, u32)> {
    let id = show.id_mal?;
    let inside = |r: &&Rule| {
        let end = r.from.end.as_ref().and_then(|e| e.as_u64());
        number >= r.from.start && end.is_none_or(|e| u64::from(number) <= e)
    };
    if let Some(r) = rules.iter().find(inside) {
        return Some((r.to.mal_id, r.to.start.checked_add(number - r.from.start)?));
    }
    show.episodes
        .is_none_or(|last| number <= last)
        .then_some((id, number))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub interval: Interval,
    pub skip_type: String,
    pub episode_length: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interval {
    pub start_time: f64,
    pub end_time: f64,
}

/// Another length means another cut, where the times are somewhere else.
const SAME_LENGTH: f64 = 5.0;

/// The times that were made for a video as long as this one.
pub fn times(found: &[Found], duration: f64) -> Vec<Skip> {
    let fits = |f: &&Found| {
        (f.episode_length - duration).abs() <= SAME_LENGTH && f.interval.end_time <= duration + 2.0
    };
    let given: Vec<Skip> = found
        .iter()
        .filter(fits)
        .filter_map(|f| {
            let kind = match f.skip_type.as_str() {
                "op" | "mixed-op" => SkipKind::Intro,
                "ed" | "mixed-ed" => SkipKind::Outro,
                _ => return None,
            };
            Some(Skip {
                kind,
                start: f.interval.start_time,
                end: f.interval.end_time.min(duration),
            })
        })
        .collect();
    clean(&given)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(id: u32, romaji: &str, english: &str, format: &str, episodes: u32) -> Candidate {
        Candidate {
            id_mal: Some(id),
            title: Titles {
                romaji: Some(romaji.into()),
                english: Some(english.into()),
                native: None,
            },
            synonyms: vec![format!("{english} Alias")],
            format: Some(format.into()),
            episodes: Some(episodes),
        }
    }

    #[test]
    fn names() {
        assert_eq!(
            words("Blue Kite: 2nd Season (Dub)"),
            ["blue", "kite", "season", "2"]
        );
        assert_eq!(
            words("Blue Kite S2 English Sub"),
            ["blue", "kite", "season", "2"]
        );
        assert_eq!(words("Blue Kite Season 1"), ["blue", "kite"]);
        assert_eq!(words("Kite’s Day"), words("Kites Day"));
        assert_eq!(
            words("Blue Kite: The Last Wind"),
            words("Blue Kite Last Wind")
        );
        assert_ne!(words("The Blue Kite"), words("Blue Kite"));
        let search = |s| search_name(s).unwrap();
        assert_eq!(search("Blue Kite (TV) English Sub"), "Blue Kite");
        assert_eq!(search("Kite's Day Sub/Dub"), "Kite's Day");
        assert_eq!(search("Blue Kite Season 1"), "Blue Kite");
        assert_eq!(search("Blue Kite Season 2 (Dub)"), "Blue Kite Season 2");
        assert_eq!(search_name(" - "), None);
    }

    #[test]
    fn only_the_very_same_show() {
        let all = [
            show(1, "Aoi Tako", "Blue Kite", "TV", 12),
            show(2, "Aoi Tako 2nd Season", "Blue Kite Season 2", "TV", 12),
            show(3, "Aoi Tako", "Blue Kite", "MOVIE", 1),
            show(4, "Red Kite", "Red Kite", "TV", 12),
            show(5, "Red Kite", "Red Kite", "TV", 24),
            show(6, "Midori", "Green: The Long Way", "TV", 12),
            show(
                7,
                "Midori 2nd Season",
                "Green: The Long Way Season 2",
                "TV",
                12,
            ),
        ];
        let id = |name| pick(name, &all).and_then(|c| c.id_mal);
        assert_eq!(id("Blue Kite"), Some(1));
        assert_eq!(id("aoi tako"), Some(1));
        assert_eq!(id("Blue Kite Season 2 (Dub)"), Some(2));
        assert_eq!(id("Blue Kite Season 2 Alias"), Some(2));
        assert_eq!(id("Blue Kite Season 3"), None);
        assert_eq!(id("Blue"), None);
        assert_eq!(id("Green"), Some(6));
        assert_eq!(id("Green Season 2"), None);
        // Two of that name.
        assert_eq!(id("Red Kite"), None);
    }

    #[test]
    fn numbers_that_go_on_through_the_seasons() {
        let rules: Vec<Rule> = serde_json::from_str(
            r#"[{"from":{"start":13,"end":24},"to":{"malId":2,"start":1,"end":12}},
                {"from":{"start":25,"end":"?"},"to":{"malId":3,"start":1,"end":"?"}}]"#,
        )
        .unwrap();
        let first = show(1, "Aoi Tako", "Blue Kite", "TV", 12);
        assert_eq!(place(&first, 12, &rules), Some((1, 12)));
        assert_eq!(place(&first, 14, &rules), Some((2, 2)));
        assert_eq!(place(&first, 30, &rules), Some((3, 6)));
        assert_eq!(place(&first, 13, &[]), None);
    }

    #[test]
    fn times_for_this_cut_only() {
        let found: Vec<Found> = serde_json::from_str(
            r#"[{"interval":{"startTime":60,"endTime":150},"skipType":"op","episodeLength":1420},
                {"interval":{"startTime":0,"endTime":40},"skipType":"recap","episodeLength":1420},
                {"interval":{"startTime":1300,"endTime":1390},"skipType":"ed","episodeLength":1435}]"#,
        )
        .unwrap();
        let kinds = |d| times(&found, d).iter().map(|s| s.kind).collect::<Vec<_>>();
        assert_eq!(kinds(1421.5), [SkipKind::Intro]);
        assert_eq!(kinds(1434.0), [SkipKind::Outro]);
        assert_eq!(kinds(1427.5), []);
    }
}
