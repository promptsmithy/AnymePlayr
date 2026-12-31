//! For systems where AnymePlayr checks each request itself (Windows).

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions, parse_filter};
use adblock::request::Request;
use std::collections::HashSet;
use url::Url;

/// Class and id names looked at in one go; a page can have any number.
const MAX_NAMES: usize = 20_000;

/// The filter lists, ready to answer for single requests and pages.
pub struct Blocker {
    engine: Engine,
    allowed: Vec<String>,
    rules: usize,
}

fn host(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https")
        .then(|| url.host_str().map(str::to_owned))
        .flatten()
}

impl Blocker {
    /// Sites in `allowed` keep their ads.
    pub fn new(lists: &[String], allowed: &[String]) -> Self {
        let mut set = FilterSet::new(false);
        let mut rules = 0;
        for list in lists {
            rules += list
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with(['!', '[']))
                .count();
            set.add_filter_list(list.clone(), ParseOptions::default());
        }
        Self {
            engine: Engine::new_with_filter_set(set),
            allowed: allowed.to_vec(),
            rules,
        }
    }

    pub fn rules(&self) -> usize {
        self.rules
    }

    fn is_allowed(&self, page: &str) -> bool {
        host(page).is_some_and(|h| {
            self.allowed
                .iter()
                .any(|a| h == *a || h.strip_suffix(a.as_str()).is_some_and(|r| r.ends_with('.')))
        })
    }

    /// Must this request be stopped? `page` is the page in the address bar,
    /// `from` the page or frame that asks, `kind` the filter lists' word for
    /// what it asks for ("script", "subdocument"…).
    pub fn blocks(&self, url: &str, page: &str, from: &str, kind: &str) -> bool {
        if host(url).is_none() || self.is_allowed(page) {
            return false;
        }
        Request::new(url, from, kind, "GET")
            .is_ok_and(|r| self.engine.check_network_request(&r).should_block())
    }

    /// Selectors of the ad boxes to hide in the frame `url`, which uses these
    /// class names and ids. All of it may be made up by the page.
    pub fn hides(&self, page: &str, url: &str, classes: &[String], ids: &[String]) -> Vec<String> {
        if host(url).is_none() || self.is_allowed(page) || self.is_allowed(url) {
            return Vec::new();
        }
        let found = self.engine.url_cosmetic_resources(url);
        let mut all: HashSet<String> = found.hide_selectors;
        if !found.generichide {
            all.extend(self.engine.hidden_class_id_selectors(
                classes.iter().take(MAX_NAMES),
                ids.iter().take(MAX_NAMES),
                &found.exceptions,
            ));
        }
        // They become CSS: nothing that could end the rule early.
        all.retain(|s| !s.contains(['{', '}', '@', ';']) && !s.contains("/*"));
        let mut all: Vec<String> = all.into_iter().collect();
        all.sort_unstable();
        all
    }
}

/// The lines of `normalized` that do nothing here: typing mistakes, and
/// scriptlets.
pub fn unusable_requests(normalized: &str) -> Vec<String> {
    normalized
        .lines()
        .filter(|l| {
            !l.starts_with(['!', '['])
                && (l.contains("#+js(") || parse_filter(l, false, ParseOptions::default()).is_err())
        })
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://shop.example/a";

    fn blocker(list: &str, allowed: &[&str]) -> Blocker {
        let allowed: Vec<String> = allowed.iter().map(|s| s.to_string()).collect();
        Blocker::new(&[list.to_owned()], &allowed)
    }

    #[test]
    fn blocks_requests() {
        let b = blocker(
            "! title\n||ads.example^$third-party\n@@||ads.example/ok.js\n||frame.example^$subdocument\n",
            &[],
        );
        assert_eq!(b.rules(), 3);
        assert!(b.blocks("https://ads.example/x.js", PAGE, PAGE, "script"));
        assert!(!b.blocks("https://ads.example/ok.js", PAGE, PAGE, "script"));
        assert!(b.blocks("https://frame.example/", PAGE, PAGE, "subdocument"));
        assert!(!b.blocks("https://frame.example/x.png", PAGE, PAGE, "image"));
        // Its own site.
        let own = "https://ads.example/";
        assert!(!b.blocks("https://ads.example/x.js", own, own, "script"));
        assert!(!b.blocks("data:text/plain,x", PAGE, PAGE, "script"));
    }

    #[test]
    fn allowed_sites_keep_their_ads() {
        let b = blocker("||ads.example^\n##.ad\n", &["shop.example"]);
        let ad = "https://ads.example/x.js";
        for page in [PAGE, "https://www.shop.example/"] {
            // Also what their embedded frames ask for.
            assert!(!b.blocks(ad, page, "https://frame.example/", "script"));
            assert!(b.hides(page, page, &["ad".into()], &[]).is_empty());
        }
        let other = "https://notshop.example/";
        assert!(b.blocks(ad, other, other, "script"));
    }

    #[test]
    fn hides_boxes() {
        let list = "##.ad\n###banner\nshop.example##.promo > div\nfree.example#@#.ad\n\
                    @@||plain.example^$generichide\n";
        let b = blocker(list, &[]);
        let (classes, ids) = (vec!["ad".into(), "text".into()], vec!["banner".into()]);
        let on = |url: &str| b.hides(url, url, &classes, &ids);
        assert_eq!(on(PAGE), ["#banner", ".ad", ".promo > div"]);
        assert_eq!(on("https://free.example/"), ["#banner"]);
        assert!(on("https://plain.example/").is_empty());
        assert!(on("about:blank").is_empty());
    }

    #[test]
    fn own_lines_that_do_nothing() {
        let bad = unusable_requests("! note\n||ads.example^\nshop.example##+js(x)\n##.ad\n");
        assert_eq!(bad, ["shop.example##+js(x)"]);
    }
}
