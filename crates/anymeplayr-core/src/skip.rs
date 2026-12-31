//! Where an episode's intro and outro are, as the site told its own player.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkipKind {
    Intro,
    Outro,
}

/// Seconds from the start of the video.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Skip {
    pub kind: SkipKind,
    pub start: f64,
    pub end: f64,
}

/// No intro or outro is shorter or longer than this.
const LENGTH: std::ops::RangeInclusive<f64> = 5.0..=600.0;
const LONGEST_VIDEO: f64 = 6.0 * 3600.0;

/// The times that make sense: at most one intro and one outro, in order.
/// They come from the site, so anything can be in there.
pub fn clean(given: &[Skip]) -> Vec<Skip> {
    let sound =
        |s: &Skip| s.start >= 0.0 && s.end <= LONGEST_VIDEO && LENGTH.contains(&(s.end - s.start));
    let mut out: Vec<Skip> = Vec::new();
    for s in given.iter().take(20) {
        // Some sites count in milliseconds.
        let ms = Skip {
            start: s.start / 1000.0,
            end: s.end / 1000.0,
            ..*s
        };
        let Some(s) = [*s, ms].into_iter().find(sound) else {
            continue;
        };
        if out.iter().all(|o| o.kind != s.kind) {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    // An intro after the outro, or one inside the other: something is wrong.
    if out.len() == 2 && (out[0].kind == SkipKind::Outro || out[1].start < out[0].end) {
        out.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use SkipKind::*;

    fn s(kind: SkipKind, start: f64, end: f64) -> Skip {
        Skip { kind, start, end }
    }

    #[test]
    fn keeps_only_times_that_make_sense() {
        let (intro, outro) = (s(Intro, 31.0, 121.0), s(Outro, 1335.0, 1425.0));
        assert_eq!(clean(&[outro, intro]), [intro, outro]);
        // "None" is often written as 0–0.
        assert_eq!(clean(&[s(Intro, 0.0, 0.0), outro]), [outro]);
        assert_eq!(clean(&[s(Intro, 0.0, 90.0)]), [s(Intro, 0.0, 90.0)]);
        for bad in [
            s(Intro, 100.0, 10.0),
            s(Intro, -5.0, 60.0),
            s(Intro, 0.0, 1200.0),
            s(Intro, f64::NAN, 90.0),
            s(Intro, 0.0, f64::INFINITY),
            s(Outro, 1e9, 1e9 + 90.0),
        ] {
            assert_eq!(clean(&[bad]), []);
        }
        // The first of each kind counts.
        assert_eq!(clean(&[intro, s(Intro, 200.0, 290.0)]), [intro]);
        assert_eq!(clean(&[s(Intro, 1400.0, 1490.0), s(Outro, 0.0, 90.0)]), []);
    }

    #[test]
    fn milliseconds() {
        let given = [
            s(Intro, 31_000.0, 121_000.0),
            s(Outro, 1_335_000.0, 1_425_000.0),
        ];
        assert_eq!(
            clean(&given),
            [s(Intro, 31.0, 121.0), s(Outro, 1335.0, 1425.0)]
        );
    }
}
