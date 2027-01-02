//! Finding the previous / next episode from a page's links, and a short
//! title for the episode being watched.
//!
//! Generic heuristics only, no per-site rules. In order of trust:
//! 1. Links whose URL is the page URL with the episode number ±1
//!    (`/episode-999` → `/episode-1000`, `?ep=12` → `?ep=13`).
//! 2. An episode list of clickable items ("1. Title", "Episode 2", "EP 03")
//!    where one is the current episode: the items numbered ±1.
//! 3. `rel="next"` / `rel="prev"` links, then links or buttons labelled
//!    "Next episode" / "Previous".
//! 4. A guess: the page URL with the episode number ±1, when the number is
//!    clearly an episode (`episode-1`, `ep=1`), even without a link to it.
//!
//! Also finds groups of options on the page, such as servers or Sub/Dub:
//! a few short buttons side by side where one is selected.

use crate::filler::{self, Filler, Kind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use url::Url;

/// One `<a>` from the page, as collected by the shell's script.
#[derive(Debug, Clone, Deserialize)]
pub struct Link {
    /// Absolute href.
    pub href: String,
    /// Visible text, aria-label or title.
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub rel: String,
    /// First line of its visible text.
    #[serde(default)]
    pub line: String,
    /// The site's own mark: "filler", "mixed" or nothing.
    #[serde(default)]
    pub mark: String,
}

/// A clickable element that isn't a plain link (button, tab, list item…).
#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    /// Position in the list the page script keeps, to click it later.
    pub index: usize,
    #[serde(default)]
    pub label: String,
    /// First line of its visible text ("2. Episode name").
    #[serde(default)]
    pub line: String,
    /// Items with the same parent element share a group.
    pub group: usize,
    /// Marked as current: disabled, aria-current/selected/pressed, or a class
    /// such as "active".
    #[serde(default)]
    pub current: bool,
    /// Its class attribute: the selected item often differs only in that.
    #[serde(default)]
    pub class: String,
    /// The site's own mark: "filler", "mixed" or nothing.
    #[serde(default)]
    pub mark: String,
}

/// What the page script collected.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Page {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub items: Vec<Item>,
    /// A short label for each group (text just before it), by group number.
    #[serde(default)]
    pub groups: Vec<String>,
    /// Text of the page's h1–h3 headings.
    #[serde(default)]
    pub headings: Vec<String>,
    /// The page's visibility state ("visible" / "hidden"), for diagnostics.
    #[serde(default)]
    pub visibility: String,
    /// It holds a video or another frame, so it may be a player.
    #[serde(default)]
    pub player: bool,
    /// Random number of this document.
    #[serde(default)]
    pub doc: f64,
}

/// Items of embedded frames are numbered from here: frame × this + item.
const FRAME_STEP: usize = 10_000;

/// The frame (None: the page itself) and item an index stands for.
pub fn split_index(index: usize) -> (Option<usize>, usize) {
    let frame = index / FRAME_STEP;
    ((frame > 0).then_some(frame), index % FRAME_STEP)
}

/// How to get to another episode.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    /// Open this address. `guessed`: no link to it was found on the page.
    Url { url: String, guessed: bool },
    /// Click the page item with this index.
    Click { index: usize },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EpisodeInfo {
    /// Short title for the player, e.g. "One Piece · Episode 1000".
    pub title: String,
    /// The show, from the page title ("Watch One Piece Episode 2 …" → "One Piece").
    pub show: String,
    pub number: Option<u32>,
    /// The episode's own name, when the page shows one next to its number.
    pub name: Option<String>,
    pub prev: Option<Target>,
    pub next: Option<Target>,
    pub filler: Option<Filler>,
    /// If the next one is filler: the one after the filler.
    pub story: Option<Story>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Story {
    pub number: u32,
    pub target: Target,
}

/// A group of options on the page (servers, Sub/Dub, languages…).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OptionGroup {
    pub label: String,
    pub items: Vec<OptionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OptionItem {
    pub index: usize,
    pub label: String,
    pub current: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PageInfo {
    pub episode: EpisodeInfo,
    pub options: Vec<OptionGroup>,
}

/// Everything AnymePlayr can offer for the page: episodes and option groups.
/// `frames` are the page's embedded players, by number (from 1).
pub fn analyze(page: &Page, frames: &[(usize, Page)]) -> PageInfo {
    let mut episode = find_episodes(page);
    // The page's own links come first; a frame's buttons beat a guess.
    let sure = |t: &Option<Target>| t.as_ref().is_some_and(|t| !t.is_guess());
    if !sure(&episode.prev) && !sure(&episode.next) {
        for (id, frame) in frames {
            if use_frame(&mut episode, &page.title, *id, frame) {
                break;
            }
        }
    }
    mark_filler(&mut episode, page, frames);
    PageInfo {
        episode,
        options: page_options(page),
    }
}

/// What the site says about its episodes, if it marks filler at all.
fn site_marks(page: &Page, frames: &[(usize, Page)], now: u32) -> HashMap<u32, Kind> {
    let mut all: HashMap<u32, Kind> = HashMap::new();
    let mut add = |n: Option<u32>, mark: &str| {
        let kind = match mark {
            "filler" => Kind::Filler,
            "mixed" => Kind::Mixed,
            _ => Kind::Story,
        };
        if let Some(n) = n {
            let known = all.entry(n).or_insert(kind);
            if *known == Kind::Story {
                *known = kind;
            }
        }
    };
    for p in std::iter::once(page).chain(frames.iter().map(|(_, p)| p)) {
        for group in groups_of(&p.items).iter().filter(|g| g.len() > 2) {
            for i in group {
                add(item_number(&i.label), &i.mark);
            }
        }
    }
    // Other numbered links (pages, dates) say nothing about episodes.
    let here = normalize(&page.url).unwrap_or_default();
    let path = |u: &str| u.split('?').next().unwrap_or_default().to_string();
    let spots: Vec<NumberSpot> = number_spots(&here)
        .into_iter()
        .filter(|s| s.value == now)
        .collect();
    for l in &page.links {
        let Some(href) = normalize(&l.href) else {
            continue;
        };
        let Some(n) = item_number(&l.label).or_else(|| item_number(&l.line)) else {
            continue;
        };
        let episode = spots.iter().any(|s| with_number(&here, *s, n) == href);
        if episode || !l.mark.is_empty() || path(&href) == path(&here) {
            add(Some(n), &l.mark);
        }
    }
    // None marked, or all of them: that's no information.
    let story = all.values().filter(|k| **k == Kind::Story).count();
    if story == 0 || story == all.len() {
        all.clear();
    }
    all
}

/// Is this episode filler, and is the next? The site's marks come first, then
/// the built-in list.
fn mark_filler(info: &mut EpisodeInfo, page: &Page, frames: &[(usize, Page)]) {
    let Some(now) = info.number else { return };
    let marks = site_marks(page, frames, now);
    let list = filler::List::of(&info.show);
    let kind = |n: u32| {
        let listed = || list.as_ref().and_then(|l| l.kind(n));
        marks.get(&n).copied().or_else(listed)
    };
    info.filler = filler::around(now, kind);
    info.story = info
        .filler
        .filter(|f| f.next == Some(Kind::Filler) && info.next.is_some())
        .and_then(|f| {
            Some(Story {
                number: f.story,
                target: find_number(page, frames, now, f.story)?,
            })
        });
}

/// The way from episode `now` to episode `number`: a link, an item in a list,
/// or the page's address with the other number.
fn find_number(page: &Page, frames: &[(usize, Page)], now: u32, number: u32) -> Option<Target> {
    let here = normalize(&page.url)?;
    let mut spots = number_spots(&here);
    spots.retain(|s| s.value == now);
    spots.sort_by_key(|s| -s.score);
    let links: Vec<String> = page
        .links
        .iter()
        .filter_map(|l| normalize(&l.href))
        .collect();
    let linked = spots
        .iter()
        .map(|s| with_number(&here, *s, number))
        .find(|u| links.contains(u));
    if let Some(url) = linked {
        return Some(Target::Url {
            url,
            guessed: false,
        });
    }
    let pages = std::iter::once((0, page)).chain(frames.iter().map(|(id, p)| (*id, p)));
    for (id, p) in pages {
        for group in groups_of(&p.items) {
            let at = |n| group.iter().find(|i| item_number(&i.label) == Some(n));
            if let (true, Some(_), Some(item)) = (group.len() > 2, at(now), at(number)) {
                return Some(Target::Click {
                    index: id * FRAME_STEP + item.index,
                });
            }
        }
    }
    let spot = spots.iter().find(|s| s.score >= 10)?;
    Some(Target::Url {
        url: with_number(&here, *spot, number),
        guessed: true,
    })
}

impl Target {
    fn is_guess(&self) -> bool {
        matches!(self, Target::Url { guessed: true, .. })
    }
}

/// Take the episodes from an embedded player: its episode list, else its
/// Next / Previous buttons. False if it has neither.
fn use_frame(info: &mut EpisodeInfo, title: &str, id: usize, frame: &Page) -> bool {
    let click = |i: usize| Target::Click {
        index: id * FRAME_STEP + i,
    };
    if let Some((current, prev, next)) = episode_list(&frame.items, info.number) {
        if info.number != Some(current) {
            // The player went on to another episode than the page's address
            // says, so guesses from that address are wrong.
            let show = match info.number {
                Some(n) => show_name(title, n),
                None => clean_title(title),
            };
            info.title = format!("{show} · Episode {current}");
            info.show = show;
            info.number = Some(current);
            info.name = None;
            info.prev = None;
            info.next = None;
        }
        info.name = info.name.take().or_else(|| episode_name(frame, current));
        // At the end of a list there's nothing to guess.
        info.prev = prev.map(click);
        info.next = next.map(click);
        return true;
    }
    // "Next" alone could be the next ad or clip, unless this is an episode.
    let known = info.number.is_some();
    let button = |words: &[&str]| {
        let mut items = frame.items.iter().filter(|i| !i.current);
        let found = items.find(|i| {
            label_says(&i.label, words) && (known || i.label.to_lowercase().contains("ep"))
        });
        found.map(|i| click(i.index))
    };
    let (prev, next) = (button(PREV_WORDS), button(NEXT_WORDS));
    if prev.is_none() && next.is_none() {
        return false;
    }
    info.prev = prev.or(info.prev.take());
    info.next = next.or(info.next.take());
    true
}

/// A number in the URL that looks like the episode number: where it is and
/// how much the "episode-ness" of its surroundings suggests it is one.
#[derive(Debug, Clone, Copy)]
struct NumberSpot {
    start: usize,
    end: usize,
    value: u32,
    score: i32,
}

fn number_spots(s: &str) -> Vec<NumberSpot> {
    let bytes = s.as_bytes();
    let lower = s.to_ascii_lowercase();
    let mut spots = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let end = i;
        // Too long to be an episode (ids, timestamps, hashes).
        if end - start > 5 {
            continue;
        }
        // Part of a word such as "s01e05"/"x264"/"h264" or a hex id.
        let prev = start.checked_sub(1).map(|p| bytes[p]);
        let next = bytes.get(end).copied();
        if next.is_some_and(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        let Ok(value) = s[start..end].parse() else {
            continue;
        };
        let before = &lower[start.saturating_sub(10)..start];
        let mut score = 0;
        if ["episode", "ep-", "ep=", "ep/", "ep_", "/ep", "-ep", "e="]
            .iter()
            .any(|k| before.ends_with(k) || before.contains(k))
        {
            score += 10;
        }
        if prev.is_some_and(|c| c.is_ascii_alphabetic())
            && !before.ends_with('e')
            && !before.ends_with("ep")
        {
            score -= 5;
        }
        if before.contains("season") || before.ends_with('s') {
            score -= 5;
        }
        // Later in the URL is more likely the episode (/anime/12/episode/3).
        score += (start * 3 / s.len().max(1)) as i32;
        spots.push(NumberSpot {
            start,
            end,
            value,
            score,
        });
    }
    spots
}

/// `url` with the number at `spot` replaced by `value`.
fn with_number(url: &str, spot: NumberSpot, value: u32) -> String {
    // Keep zero padding only if the URL had it (ep01 → ep02, but 1000 → 999).
    let padded = url.as_bytes()[spot.start] == b'0';
    let width = if padded { spot.end - spot.start } else { 0 };
    let digits = format!("{value:0width$}");
    format!("{}{}{}", &url[..spot.start], digits, &url[spot.end..])
}

fn normalize(u: &str) -> Option<String> {
    let mut url = Url::parse(u).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    let mut s = url.to_string();
    if s.ends_with('/') {
        s.pop();
    }
    Some(s)
}

fn label_says(label: &str, words: &[&str]) -> bool {
    let l = label.trim().to_lowercase();
    if l.is_empty() || l.len() > 40 {
        return false;
    }
    words
        .iter()
        .any(|w| l == *w || l.starts_with(&format!("{w} ")) || l.ends_with(&format!(" {w}")))
}

const NEXT_WORDS: &[&str] = &[
    "next",
    "next episode",
    "next ep",
    "»",
    "›",
    "→",
    "next »",
    "next ›",
    "next →",
    ">>",
];
const PREV_WORDS: &[&str] = &[
    "prev",
    "previous",
    "previous episode",
    "prev episode",
    "prev ep",
    "«",
    "‹",
    "←",
    "« prev",
    "‹ prev",
    "<<",
];

/// Find the previous and next episode on `page`.
pub fn find_episodes(page: &Page) -> EpisodeInfo {
    let mut info = EpisodeInfo {
        title: clean_title(&page.title),
        ..Default::default()
    };
    let Some(here) = normalize(&page.url) else {
        return info;
    };
    let links: Vec<(String, &Link)> = page
        .links
        .iter()
        .filter_map(|l| normalize(&l.href).map(|h| (h, l)))
        .filter(|(h, _)| *h != here)
        .collect();
    let url = |u: String| Target::Url {
        url: u,
        guessed: false,
    };

    // 1. Page URL with the episode number ±1, best-scoring number first.
    let mut spots = number_spots(&here);
    spots.sort_by_key(|s| -s.score);
    for spot in &spots {
        let next = with_number(&here, *spot, spot.value + 1);
        let prev = spot
            .value
            .checked_sub(1)
            .map(|v| with_number(&here, *spot, v));
        let has_next = links.iter().any(|(h, _)| *h == next);
        let has_prev = prev
            .as_ref()
            .is_some_and(|p| links.iter().any(|(h, _)| h == p));
        if has_next || has_prev {
            info.number = Some(spot.value);
            info.next = has_next.then(|| url(next));
            info.prev = if has_prev { prev.map(url) } else { None };
            break;
        }
    }

    // 2. A list of numbered episode items.
    let url_number = spots.iter().find(|s| s.score >= 10).map(|s| s.value);
    let known = info
        .number
        .or(url_number)
        .or_else(|| episode_in_title(&page.title));
    if let Some((current, prev, next)) = episode_list(&page.items, known) {
        info.number.get_or_insert(current);
        if info.next.is_none() {
            info.next = next.map(|index| Target::Click { index });
        }
        if info.prev.is_none() {
            info.prev = prev.map(|index| Target::Click { index });
        }
    }

    // 3. rel=next/prev, then labelled links, then labelled buttons.
    let pick = |rel: &str, words: &[&str]| {
        links
            .iter()
            .find(|(_, l)| {
                l.rel
                    .split_whitespace()
                    .any(|r| r.eq_ignore_ascii_case(rel))
            })
            .or_else(|| links.iter().find(|(_, l)| label_says(&l.label, words)))
            .map(|(h, _)| url(h.clone()))
            .or_else(|| {
                page.items
                    .iter()
                    .find(|i| label_says(&i.label, words) && !i.current)
                    .map(|i| Target::Click { index: i.index })
            })
    };
    if info.next.is_none() {
        info.next = pick("next", NEXT_WORDS);
    }
    if info.prev.is_none() {
        info.prev = pick("prev", PREV_WORDS);
    }

    // 4. Guess from the URL when the number is clearly the episode.
    if let Some(spot) = spots.iter().find(|s| s.score >= 10) {
        info.number.get_or_insert(spot.value);
        if info.number == Some(spot.value) {
            if info.next.is_none() {
                info.next = Some(Target::Url {
                    url: with_number(&here, *spot, spot.value + 1),
                    guessed: true,
                });
            }
            if info.prev.is_none() && spot.value > 1 {
                info.prev = Some(Target::Url {
                    url: with_number(&here, *spot, spot.value - 1),
                    guessed: true,
                });
            }
        }
    }

    if info.number.is_none() {
        info.number = episode_in_title(&page.title);
    }
    if let Some(n) = info.number {
        info.show = show_name(&page.title, n);
        info.name = episode_name(page, n);
    }
    if let Some(n) = info.number
        && !info.title.to_lowercase().contains("episode")
        && !info.title.to_lowercase().contains(&format!("ep {n}"))
    {
        info.title = if info.title.is_empty() {
            format!("Episode {n}")
        } else {
            format!("{} · Episode {n}", info.title)
        };
    }
    info
}

/// "Episode 2: Name", "2. Name", "EP 02 - Name" → (2, "Name").
fn number_and_name(text: &str) -> Option<(u32, String)> {
    let n = item_number(text)?;
    let lower = text.trim().to_lowercase();
    let start = lower
        .find(&n.to_string())
        .or_else(|| lower.find(&format!("{n:02}")))?;
    let digits_end = start
        + lower[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count();
    let name = text.trim()[digits_end..]
        .trim_start_matches([' ', '.', ':', ')', '-', '–', '—', '|'])
        .trim();
    let lname = name.to_lowercase();
    // Not a name: empty, or labels such as "English Sub", "SUB | DUB".
    let not_name = ["sub", "dub", "english", "online", "free", "hd", "raw"];
    if name.chars().count() < 2
        || lname
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .all(|w| not_name.contains(&w))
    {
        return None;
    }
    Some((n, name.chars().take(150).collect()))
}

/// The current episode's name: from a heading, else the current item of the
/// episode list, else any link or item numbered `n`.
fn episode_name(page: &Page, n: u32) -> Option<String> {
    let found = |t: &str| {
        number_and_name(t)
            .filter(|(m, _)| *m == n)
            .map(|(_, name)| name)
    };
    let current_items = page
        .items
        .iter()
        .filter(|i| i.current)
        .map(|i| i.line.as_str());
    page.headings
        .iter()
        .map(String::as_str)
        .chain(current_items)
        .chain(page.items.iter().map(|i| i.line.as_str()))
        .chain(page.links.iter().map(|l| l.line.as_str()))
        .find_map(found)
}

/// The show's name from the page title: the part before "Episode N",
/// without "Watch" and the site name.
fn show_name(title: &str, n: u32) -> String {
    let clean = clean_title(title);
    let lower = clean.to_lowercase();
    let mut cut = clean.len();
    for key in ["episode", "ep.", "ep "] {
        if let Some(pos) = lower.find(key)
            && lower[pos + key.len()..]
                .trim_start_matches([' ', '-', '#', ':', '.'])
                .starts_with(&n.to_string())
        {
            cut = cut.min(pos);
        }
    }
    let show = clean[..cut]
        .trim()
        .trim_end_matches([' ', '-', '–', '|', ':', '·'])
        .trim();
    let show = show
        .strip_prefix("Watch ")
        .or_else(|| show.strip_prefix("watch "))
        .unwrap_or(show)
        .trim();
    if show.is_empty() {
        clean
    } else {
        show.to_string()
    }
}

/// The episode number an item's label starts with: "12", "12. Title",
/// "Episode 12", "EP 12 - Title", "#12". Not "12 comments" (word after).
fn item_number(label: &str) -> Option<u32> {
    let l = label.trim().to_lowercase();
    let rest = ["episode", "ep.", "ep", "#"]
        .iter()
        .find_map(|k| l.strip_prefix(k))
        .unwrap_or(&l)
        .trim_start_matches([' ', ':', '-', '.']);
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let after = rest[digits.len()..].chars().next();
    match after {
        None => {}
        Some('.' | ':' | ')' | '-' | '–' | '|') => {}
        // "12 Title" is fine for "Episode 12 Title", not for a bare "12 views".
        Some(' ') if rest.len() != l.len() => {}
        _ => return None,
    }
    digits.parse().ok()
}

/// Items of `group` that stand out as selected: flagged current, or the one
/// whose class differs from all the (identical) others.
fn selected_in(items: &[&Item]) -> Option<usize> {
    let flagged: Vec<_> = items.iter().filter(|i| i.current).collect();
    if flagged.len() == 1 {
        return Some(flagged[0].index);
    }
    if items.len() >= 2 {
        for (n, cand) in items.iter().enumerate() {
            let others: Vec<_> = items
                .iter()
                .enumerate()
                .filter(|(m, _)| *m != n)
                .map(|(_, i)| &i.class)
                .collect();
            if others.iter().all(|c| **c == *others[0]) && cand.class != *others[0] {
                return Some(cand.index);
            }
        }
    }
    None
}

fn groups_of(items: &[Item]) -> Vec<Vec<&Item>> {
    let mut order: Vec<usize> = Vec::new();
    let mut by: std::collections::HashMap<usize, Vec<&Item>> = std::collections::HashMap::new();
    for i in items {
        if !by.contains_key(&i.group) {
            order.push(i.group);
        }
        by.entry(i.group).or_default().push(i);
    }
    order.into_iter().filter_map(|g| by.remove(&g)).collect()
}

/// (current episode, prev item, next item) from a list of numbered items.
fn episode_list(items: &[Item], known: Option<u32>) -> Option<(u32, Option<usize>, Option<usize>)> {
    for group in groups_of(items) {
        let numbered: Vec<(u32, &Item)> = group
            .iter()
            .filter_map(|i| item_number(&i.label).map(|n| (n, *i)))
            .collect();
        // A real list: several items, mostly numbered, numbers all different.
        let mut nums: Vec<u32> = numbered.iter().map(|(n, _)| *n).collect();
        nums.sort();
        nums.dedup();
        if numbered.len() < 3 || numbered.len() * 2 < group.len() || nums.len() != numbered.len() {
            continue;
        }
        let items_only: Vec<&Item> = numbered.iter().map(|(_, i)| *i).collect();
        let current = selected_in(&items_only)
            .and_then(|idx| {
                numbered
                    .iter()
                    .find(|(_, i)| i.index == idx)
                    .map(|(n, _)| *n)
            })
            .or(known.filter(|k| nums.contains(k)));
        let Some(current) = current else { continue };
        let find = |n: u32| numbered.iter().find(|(m, _)| *m == n).map(|(_, i)| i.index);
        return Some((
            current,
            current.checked_sub(1).and_then(find),
            find(current + 1),
        ));
    }
    None
}

/// Words on buttons that are page controls, not choices of video source.
const CHROME_WORDS: &[&str] = &[
    "share",
    "download",
    "report",
    "login",
    "log in",
    "sign",
    "menu",
    "search",
    "home",
    "like",
    "repl",
    "comment",
    "follow",
    "subscribe",
    "more",
    "close",
    "settings",
    "notification",
    "discord",
    // Page filters rather than video sources: "English titles", "Dubbed episodes".
    "titles",
    "episodes",
    "newest",
    "oldest",
    "next",
    "prev",
    "cancel",
    "ok",
];

/// Groups of 2–12 short options where exactly one is selected, such as
/// servers or Sub/Dub. Episode lists and page controls are left out.
pub fn page_options(page: &Page) -> Vec<OptionGroup> {
    let mut out = Vec::new();
    for group in groups_of(&page.items) {
        if !(2..=12).contains(&group.len()) {
            continue;
        }
        let labels_ok = group.iter().all(|i| {
            let l = i.label.trim().to_lowercase();
            // "@name": people (comments), not options.
            !l.is_empty()
                && l != "all"
                && !l.starts_with('@')
                && l.chars().count() <= 20
                && !CHROME_WORDS.iter().any(|w| l.contains(w))
        });
        let numbered = group
            .iter()
            .filter(|i| item_number(&i.label).is_some())
            .count();
        if !labels_ok || numbered * 2 >= group.len() {
            continue;
        }
        let Some(selected) = selected_in(&group) else {
            continue;
        };
        let g = group[0].group;
        out.push(OptionGroup {
            label: page
                .groups
                .get(g)
                .map(|s| s.trim().chars().take(30).collect())
                .unwrap_or_default(),
            items: group
                .iter()
                .map(|i| OptionItem {
                    index: i.index,
                    label: i.label.trim().to_string(),
                    current: i.index == selected,
                })
                .collect(),
        });
        if out.len() == 4 {
            break;
        }
    }
    // The text before a group is only a useful label if it isn't just other
    // options ("Sub Dub" before the servers) and is short ("Servers").
    let all: Vec<String> = out
        .iter()
        .flat_map(|g| g.items.iter().map(|i| i.label.to_lowercase()))
        .collect();
    for g in &mut out {
        let l = g.label.to_lowercase();
        if l.chars().count() > 24 || all.iter().any(|a| l.contains(a.as_str())) {
            g.label.clear();
        }
    }
    out
}

/// "Episode 12" / "Ep 12" / "EP12" in a title.
fn episode_in_title(title: &str) -> Option<u32> {
    let lower = title.to_lowercase();
    for key in ["episode", "ep.", "ep"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(key) {
            let at = from + pos;
            let word_start = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphabetic();
            let rest = lower[at + key.len()..].trim_start_matches([' ', '-', '#', ':', '.']);
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if word_start && !digits.is_empty() && digits.len() <= 5 {
                return digits.parse().ok();
            }
            from = at + key.len();
        }
    }
    None
}

/// Page title without the site name: "X - Watch online free | SiteName" → "X".
pub fn clean_title(title: &str) -> String {
    let t = title.trim();
    for sep in [" | ", " – ", " — ", " - "] {
        if let Some(pos) = t.rfind(sep) {
            let (head, tail) = (&t[..pos], &t[pos + sep.len()..]);
            // Only drop a short trailing part (a site name), never the episode.
            if !head.trim().is_empty()
                && tail.len() <= 30
                && !tail.to_lowercase().contains("episode")
            {
                return clean_title(head);
            }
        }
    }
    t.chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(href: &str, label: &str) -> Link {
        Link {
            href: href.into(),
            label: label.into(),
            rel: String::new(),
            line: label.into(),
            mark: String::new(),
        }
    }
    fn page(url: &str, title: &str, links: Vec<Link>) -> Page {
        Page {
            url: url.into(),
            title: title.into(),
            links,
            ..Default::default()
        }
    }
    fn item(index: usize, group: usize, label: &str, class: &str, current: bool) -> Item {
        Item {
            index,
            label: label.into(),
            line: label.into(),
            group,
            current,
            class: class.into(),
            mark: String::new(),
        }
    }
    fn u(s: &str) -> Option<Target> {
        Some(Target::Url {
            url: s.into(),
            guessed: false,
        })
    }
    fn guess(s: &str) -> Option<Target> {
        Some(Target::Url {
            url: s.into(),
            guessed: true,
        })
    }
    fn click(i: usize) -> Option<Target> {
        Some(Target::Click { index: i })
    }

    #[test]
    fn number_in_path() {
        let links = vec![
            link("https://ex.com/watch/one-piece-episode-999", "999"),
            link("https://ex.com/watch/one-piece-episode-1001", "1001"),
            link("https://ex.com/watch/one-piece-episode-2", "2"),
        ];
        let i = find_episodes(&page(
            "https://ex.com/watch/one-piece-episode-1000",
            "One Piece Episode 1000 - Ex",
            links,
        ));
        assert_eq!(i.number, Some(1000));
        assert_eq!(i.prev, u("https://ex.com/watch/one-piece-episode-999"));
        assert_eq!(i.next, u("https://ex.com/watch/one-piece-episode-1001"));
        assert_eq!(i.title, "One Piece Episode 1000");
    }

    #[test]
    fn number_in_query_and_ignores_ids() {
        let links = vec![
            link("https://ex.com/watch/frieren-18542?ep=107258", "x"),
            link("https://ex.com/w/123456789?ep=13", "13"),
            link("https://ex.com/w/123456789?ep=11", "11"),
        ];
        let i = find_episodes(&page("https://ex.com/w/123456789?ep=12", "Frieren", links));
        assert_eq!(i.number, Some(12));
        assert_eq!(i.next, u("https://ex.com/w/123456789?ep=13"));
        assert_eq!(i.prev, u("https://ex.com/w/123456789?ep=11"));
        assert_eq!(i.title, "Frieren · Episode 12");
    }

    #[test]
    fn zero_padded_and_first_episode() {
        let i = find_episodes(&page(
            "https://ex.com/show/ep01",
            "",
            vec![link("https://ex.com/show/ep02", "2")],
        ));
        assert_eq!(i.next, u("https://ex.com/show/ep02"));
        assert_eq!(i.prev, None);
        assert_eq!(i.title, "Episode 1");
    }

    #[test]
    fn rel_and_labels() {
        let links = vec![
            Link {
                href: "https://ex.com/a".into(),
                label: "".into(),
                rel: "next".into(),
                line: String::new(),
                mark: String::new(),
            },
            link("https://ex.com/b", "« Prev"),
            link("https://ex.com/c", "Next"),
        ];
        let i = find_episodes(&page("https://ex.com/watch?v=abc", "Show", links));
        assert_eq!(i.next, u("https://ex.com/a"));
        assert_eq!(i.prev, u("https://ex.com/b"));
    }

    fn frame_item(index: usize, label: &str, current: bool) -> Item {
        Item {
            index,
            label: label.into(),
            line: label.into(),
            group: 0,
            current,
            class: String::new(),
            mark: String::new(),
        }
    }

    fn frame(items: Vec<Item>) -> Vec<(usize, Page)> {
        let page = Page {
            items,
            ..Default::default()
        };
        vec![(2, page)]
    }

    #[test]
    fn episode_list_in_an_embedded_player() {
        let top = page("https://a.example/watch/show", "Watch Show | Site", vec![]);
        let list = frame(vec![
            frame_item(4, "Episode 1", false),
            frame_item(5, "Episode 2: Rain", true),
            frame_item(6, "Episode 3", false),
        ]);
        let e = analyze(&top, &list).episode;
        assert_eq!(e.number, Some(2));
        assert_eq!(e.name.as_deref(), Some("Rain"));
        assert_eq!(e.prev, click(20_004));
        assert_eq!(e.next, click(20_006));
        assert_eq!(split_index(20_006), (Some(2), 6));
        assert_eq!(split_index(6), (None, 6));
    }

    #[test]
    fn player_that_went_on_beats_a_guess_from_the_address() {
        let top = page("https://a.example/show/episode-1", "Show Episode 1", vec![]);
        let list = frame(vec![
            frame_item(0, "1", false),
            frame_item(1, "2", false),
            frame_item(2, "3", true),
        ]);
        let e = analyze(&top, &list).episode;
        assert_eq!((e.number, e.title.as_str()), (Some(3), "Show · Episode 3"));
        assert_eq!((e.prev, e.next), (click(20_001), None));
    }

    #[test]
    fn next_button_in_an_embedded_player() {
        let next = || frame(vec![frame_item(9, "Next", false)]);
        // Only a guess from the address: the button wins, the other guess stays.
        let top = page("https://a.example/show/episode-5", "Show", vec![]);
        let e = analyze(&top, &next()).episode;
        assert_eq!(e.next, click(20_009));
        assert!(e.prev.is_some_and(|t| t.is_guess()));
        // The page has its own link: that one is used.
        let link = link("https://a.example/show/episode-6", "6");
        let top = page("https://a.example/show/episode-5", "Show", vec![link]);
        let e = analyze(&top, &next()).episode;
        assert!(matches!(e.next, Some(Target::Url { guessed: false, .. })));
        // Not an episode page: "Next" could be anything, "Next episode" not.
        let top = page("https://a.example/clip", "Clip", vec![]);
        assert_eq!(analyze(&top, &next()).episode.next, None);
        let named = frame(vec![frame_item(9, "Next episode", false)]);
        assert_eq!(analyze(&top, &named).episode.next, click(20_009));
    }

    #[test]
    fn no_episode_links() {
        let links = vec![
            link("https://ex.com/about", "About"),
            link("javascript:void(0)", "Next"),
        ];
        let i = find_episodes(&page("https://ex.com/video/5", "A video | Ex", links));
        assert_eq!(
            i,
            EpisodeInfo {
                title: "A video".into(),
                ..Default::default()
            }
        );
    }

    /// Episode buttons without addresses; the current one is disabled.
    #[test]
    fn episode_list_of_buttons() {
        let mut p = page(
            "https://ex.com/watch/one-piece-21-episode-2",
            "ONE PIECE Episode 2 English Sub/Dub - Ex",
            vec![],
        );
        p.items = vec![
            item(0, 0, "Sub", "on", false),
            item(1, 0, "Dub", "off", false),
            item(2, 1, "1. I'm Luffy!", "ep", false),
            item(3, 1, "2. Enter the Great Swordsman!", "ep ring", true),
            item(4, 1, "3. Morgan vs. Luffy!", "ep", false),
            item(5, 1, "4. Luffy's Past!", "ep", false),
        ];
        let i = find_episodes(&p);
        assert_eq!(i.number, Some(2));
        assert_eq!(i.prev, click(2));
        assert_eq!(i.next, click(4));
        assert_eq!(i.title, "ONE PIECE Episode 2 English Sub/Dub");
    }

    /// List where nothing is marked: the URL's episode number picks the item.
    #[test]
    fn episode_list_current_from_url() {
        let mut p = page("https://ex.com/play?episode=3", "Show", vec![]);
        p.items = (1..=5)
            .map(|n| item(n, 7, &format!("Episode {n}"), "e", false))
            .collect();
        let i = find_episodes(&p);
        assert_eq!((i.prev, i.next), (click(2), click(4)));
    }

    #[test]
    fn guess_from_url() {
        let i = find_episodes(&page("https://ex.com/watch/show-episode-5", "Show", vec![]));
        assert_eq!(i.next, guess("https://ex.com/watch/show-episode-6"));
        assert_eq!(i.prev, guess("https://ex.com/watch/show-episode-4"));
        // A number that isn't clearly an episode is never guessed.
        let i = find_episodes(&page("https://ex.com/video/5", "Video", vec![]));
        assert_eq!((i.prev, i.next), (None, None));
    }

    #[test]
    fn next_button() {
        let mut p = page("https://ex.com/v/abc", "Show", vec![]);
        p.items = vec![
            item(0, 0, "Next Episode", "", false),
            item(1, 1, "Share", "", false),
        ];
        assert_eq!(find_episodes(&p).next, click(0));
    }

    #[test]
    fn options_groups() {
        let mut p = page("https://ex.com/watch/x-episode-1", "X", vec![]);
        p.groups = vec!["".into(), "Servers".into(), "".into(), "".into()];
        p.items = vec![
            item(0, 0, "Sub", "bg-white", false),
            item(1, 0, "Dub", "bg-dim", false),
            item(2, 1, "NOVA", "sel", false),
            item(3, 1, "SKY", "plain", false),
            item(4, 1, "LUNA", "plain", false),
            item(5, 2, "Report", "a", false),
            item(6, 2, "Download", "b", false),
            item(7, 3, "1. Ep", "e", true),
            item(8, 3, "2. Ep", "e", false),
            item(9, 3, "3. Ep", "e", false),
        ];
        p.items.extend([
            item(10, 4, "English titles", "on", false),
            item(11, 4, "Japanese titles", "off", false),
            item(12, 5, "All", "on", false),
            item(13, 5, "Subtitled episodes", "off", false),
            item(14, 5, "Dubbed episodes", "off", false),
        ]);
        p.groups.extend(["".into(), "".into()]);
        let groups = page_options(&p);
        assert_eq!(groups.len(), 2, "{groups:?}");
        assert_eq!(groups[1].label, "Servers");
        assert_eq!(
            groups[1]
                .items
                .iter()
                .filter(|i| i.current)
                .map(|i| i.label.as_str())
                .collect::<Vec<_>>(),
            ["NOVA"]
        );
        // Sub/Dub: two different classes, neither flagged → ambiguous unless flagged.
        assert_eq!(groups[0].items.len(), 2);
    }

    #[test]
    fn names() {
        assert_eq!(
            number_and_name("2. Enter the Great Swordsman!"),
            Some((2, "Enter the Great Swordsman!".into()))
        );
        assert_eq!(
            number_and_name("Episode 12: The Return"),
            Some((12, "The Return".into()))
        );
        assert_eq!(number_and_name("EP 03 - Dawn"), Some((3, "Dawn".into())));
        assert_eq!(number_and_name("Episode 2"), None);
        assert_eq!(number_and_name("2. SUB | DUB"), None);
        assert_eq!(
            show_name("Watch One Piece Episode 2 Online Free in HD | Example", 2),
            "One Piece"
        );
        assert_eq!(
            show_name("ONE PIECE Episode 1 English Sub/Dub - Example", 1),
            "ONE PIECE"
        );
        assert_eq!(show_name("Frieren", 3), "Frieren");
    }

    /// Numbered buttons with the name in a tooltip ("12" + title "The Return"
    /// arrives as the line "12. The Return"); the current one is flagged.
    #[test]
    fn name_from_numbered_buttons() {
        let mut p = page("https://ex.com/watch/show-123?ep=9981", "Show - Ex", vec![]);
        p.items = (1..=4)
            .map(|n| {
                let mut it = item(
                    n,
                    2,
                    &n.to_string(),
                    if n == 3 { "ep-item active" } else { "ep-item" },
                    false,
                );
                it.line = format!("{n}. Name {n}");
                it
            })
            .collect();
        p.groups = vec!["".into(), "".into(), "".into()];
        let i = find_episodes(&p);
        assert_eq!(i.number, Some(3));
        assert_eq!(i.name.as_deref(), Some("Name 3"));
        assert_eq!(i.next, Some(Target::Click { index: 4 }));
    }

    /// The name comes from the current link in an episode list of links.
    #[test]
    fn name_from_episode_links() {
        let mut l1 = link("https://ex.com/watch/show/1", "1. A");
        l1.line = "1. I'm Luffy!".into();
        let mut l2 = link("https://ex.com/watch/show/2", "2. B");
        l2.line = "2. Enter the Great Swordsman!".into();
        let mut l3 = link("https://ex.com/watch/show/3", "3. C");
        l3.line = "3. Morgan versus Luffy!".into();
        let mut p = page(
            "https://ex.com/watch/show/2",
            "Watch Show Episode 2 Online Free in HD | Ex",
            vec![l1, l2, l3],
        );
        p.headings = vec!["You’re watching Episode 2".into()];
        let i = find_episodes(&p);
        assert_eq!(i.number, Some(2));
        assert_eq!(i.show, "Show");
        assert_eq!(i.name.as_deref(), Some("Enter the Great Swordsman!"));
    }

    #[test]
    fn item_numbers() {
        assert_eq!(item_number("12. Title"), Some(12));
        assert_eq!(item_number("Episode 3 The return"), Some(3));
        assert_eq!(item_number("EP 07"), Some(7));
        assert_eq!(item_number("#4"), Some(4));
        assert_eq!(item_number("12 comments"), None);
        assert_eq!(item_number("1080p"), None);
        assert_eq!(item_number("SKY"), None);
    }

    #[test]
    fn titles() {
        assert_eq!(
            clean_title("Naruto Episode 5 English Sub | AnimeSite"),
            "Naruto Episode 5 English Sub"
        );
        assert_eq!(
            clean_title("Watch Bleach - Episode 3"),
            "Watch Bleach - Episode 3"
        );
        assert_eq!(episode_in_title("Bleach EP 12 HD"), Some(12));
        assert_eq!(episode_in_title("Deep sleep 4"), None);
    }

    #[test]
    fn the_sites_filler_marks() {
        let mut links: Vec<Link> = (1..=9)
            .map(|n| link(&format!("https://ex.com/show/ep-{n}"), &n.to_string()))
            .collect();
        let plain = page(
            "https://ex.com/show/ep-4",
            "Blue Kite Episode 4",
            links.clone(),
        );
        // No marks, and a show the list doesn't have.
        let i = analyze(&plain, &[]).episode;
        assert_eq!((i.filler, i.story), (None, None));

        for n in [5, 6] {
            links[n - 1].mark = "filler".into();
        }
        links[7].mark = "mixed".into();
        // Another page of the list isn't an episode.
        links.push(link("https://ex.com/show/list/30", "30"));
        let at = |n: u32| {
            let url = format!("https://ex.com/show/ep-{n}");
            let title = format!("Blue Kite Episode {n}");
            analyze(&page(&url, &title, links.clone()), &[]).episode
        };
        let i = at(4);
        assert_eq!(i.filler.unwrap().kind, Kind::Story);
        assert_eq!(i.filler.unwrap().next, Some(Kind::Filler));
        let story = i.story.unwrap();
        assert_eq!(story.number, 7);
        assert_eq!(
            story.target,
            Target::Url {
                url: "https://ex.com/show/ep-7".into(),
                guessed: false
            }
        );
        assert_eq!(at(6).filler.unwrap().kind, Kind::Filler);
        assert_eq!(at(6).story, None);
        assert_eq!(at(8).filler.unwrap().kind, Kind::Mixed);
    }

    #[test]
    fn filler_in_a_players_list() {
        let mut items: Vec<Item> = (1..=8)
            .map(|n| item(n, 0, &n.to_string(), "ep", n == 2))
            .collect();
        for n in [3, 4] {
            items[n - 1].mark = "filler".into();
        }
        let frame = Page {
            items,
            player: true,
            ..Default::default()
        };
        let top = page("https://ex.com/watch/abc", "Blue Kite Episode 2", vec![]);
        let i = analyze(&top, &[(1, frame)]).episode;
        let story = i.story.unwrap();
        assert_eq!(story.number, 5);
        assert_eq!(
            story.target,
            Target::Click {
                index: FRAME_STEP + 5
            }
        );
    }
}
