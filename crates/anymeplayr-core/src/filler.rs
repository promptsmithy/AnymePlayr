//! Which episodes of long shows are filler: not part of the original story.
//! The list is part of the app, so nothing is looked up or sent.

use crate::outside::words;
use serde::Serialize;

/// One show a line: the code of its name, its last known episode, its filler
/// episodes and its episodes with some filler. `= code code`: another name of
/// a show. Made by `examples/filler.rs`; names are kept only as codes.
const LIST: &str = include_str!("../data/filler.txt");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Story,
    /// Some of it is filler.
    Mixed,
    Filler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Filler {
    pub kind: Kind,
    /// The next episode, if the list goes that far.
    pub next: Option<Kind>,
    /// The next one that isn't filler.
    pub story: u32,
}

/// A show's name as a number (FNV-1a), however it's spelled.
pub fn code(name: &str) -> u64 {
    words(name)
        .join(" ")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

fn inside(ranges: &str, n: u32) -> bool {
    ranges.split(',').any(|r| {
        let (from, to) = r.split_once('-').unwrap_or((r, r));
        matches!((from.parse::<u32>(), to.parse::<u32>()), (Ok(a), Ok(b)) if (a..=b).contains(&n))
    })
}

/// What the built-in list has on one show.
pub struct List {
    last: u32,
    filler: &'static str,
    mixed: &'static str,
}

impl List {
    pub fn of(show: &str) -> Option<List> {
        Self::find(LIST, show)
    }

    fn find(list: &'static str, show: &str) -> Option<List> {
        let mut wanted = format!("{:016x}", code(show));
        let lines = || list.lines().map(|l| l.split(' ').collect::<Vec<_>>());
        if let Some(other) = lines().find(|l| l.len() == 3 && l[0] == "=" && l[1] == wanted) {
            wanted = other[2].into();
        }
        let show = lines().find(|l| l.len() == 4 && l[0] == wanted)?;
        Some(List {
            last: show[1].parse().ok()?,
            filler: show[2],
            mixed: show[3],
        })
    }

    pub fn kind(&self, n: u32) -> Option<Kind> {
        if !(1..=self.last).contains(&n) {
            None
        } else if inside(self.filler, n) {
            Some(Kind::Filler)
        } else if inside(self.mixed, n) {
            Some(Kind::Mixed)
        } else {
            Some(Kind::Story)
        }
    }
}

/// This episode and what comes after it; nothing if it's unknown.
pub fn around(number: u32, kind: impl Fn(u32) -> Option<Kind>) -> Option<Filler> {
    Some(Filler {
        kind: kind(number)?,
        next: kind(number.checked_add(1)?),
        story: (number + 1..).find(|n| kind(*n) != Some(Kind::Filler))?,
    })
}

/// What the built-in list says about this episode.
pub fn look(show: &str, number: u32) -> Option<Filler> {
    let list = List::of(show)?;
    around(number, |n| list.kind(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_filler_and_the_way_past_it() {
        let show = format!("{:016x} 30 5-7,9,29-30 8,12-13\n", code("Blue Kite"));
        let list = format!(
            "# A comment\n{show}= {:016x} {:016x}\n",
            code("Aoi Tako"),
            code("Blue Kite")
        );
        let list: &'static str = list.leak();
        let at = |show, n| {
            let l = List::find(list, show)?;
            around(n, |n| l.kind(n))
        };
        let is = |kind, next, story| Some(Filler { kind, next, story });
        assert_eq!(at("Blue Kite", 4), is(Kind::Story, Some(Kind::Filler), 8));
        assert_eq!(
            at("blue kite (Dub)", 6),
            is(Kind::Filler, Some(Kind::Filler), 8)
        );
        assert_eq!(at("Aoi Tako", 8), is(Kind::Mixed, Some(Kind::Filler), 10));
        // After the end of the list nothing is known.
        assert_eq!(at("Blue Kite", 28), is(Kind::Story, Some(Kind::Filler), 31));
        assert_eq!(at("Blue Kite", 30), is(Kind::Filler, None, 31));
        assert_eq!(at("Blue Kite", 31), None);
        assert_eq!(at("Blue Kite", 0), None);
        // Its later seasons count from 1 again.
        assert_eq!(at("Blue Kite Season 2", 5), None);
        assert_eq!(at("Red Kite", 5), None);
    }

    #[test]
    fn the_list_is_sound() {
        let mut codes = std::collections::HashSet::new();
        for line in LIST.lines().filter(|l| !l.starts_with('#')) {
            let p: Vec<&str> = line.split(' ').collect();
            if p[0] == "=" {
                assert!(p.len() == 3 && codes.insert(p[1]), "{line}");
                assert!(LIST.contains(&format!("\n{} ", p[2])), "{line}");
                continue;
            }
            assert!(p.len() == 4 && codes.insert(p[0]), "{line}");
            let last: u32 = p[1].parse().unwrap();
            let mut before = [0, 0];
            for (ranges, before) in p[2..].iter().zip(&mut before) {
                for r in ranges.split(',').filter(|r| *r != "-") {
                    let (a, b) = r.split_once('-').unwrap_or((r, r));
                    let (a, b): (u32, u32) = (a.parse().unwrap(), b.parse().unwrap());
                    assert!(*before < a && a <= b && b <= last, "{line}");
                    *before = b;
                }
            }
        }
        assert!(codes.len() > 40);
    }
}
