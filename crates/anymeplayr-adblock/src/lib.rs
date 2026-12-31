//! AnymePlayr's ad blocker, without platform code: which filter lists to use, and
//! how to turn them into WebKit content rule lists (JSON). WebKit then blocks
//! the requests and hides the ad boxes itself, in the site view only. Where
//! there is no WebKit, `requests` answers for each request instead.

mod requests;
pub use requests::{Blocker, unusable_requests};

use adblock::content_blocking::{
    CbAction, CbRule, CbTrigger, CbType, ignore_previous_fp_documents,
};
use adblock::lists::{FilterSet, ParseOptions};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A filter list AnymePlayr downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterList {
    /// Also the name of its cache file.
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
}

/// The lists used by default: the same base set as uBlock Origin.
pub const DEFAULT_LISTS: &[FilterList] = &[
    FilterList {
        id: "easylist",
        name: "EasyList",
        url: "https://easylist.to/easylist/easylist.txt",
    },
    FilterList {
        id: "easyprivacy",
        name: "EasyPrivacy",
        url: "https://easylist.to/easylist/easyprivacy.txt",
    },
    FilterList {
        id: "ublock-filters",
        name: "uBlock filters",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.min.txt",
    },
    FilterList {
        id: "ublock-badware",
        name: "uBlock filters – Badware risks",
        url: "https://ublockorigin.github.io/uAssets/filters/badware.min.txt",
    },
    FilterList {
        id: "ublock-privacy",
        name: "uBlock filters – Privacy",
        url: "https://ublockorigin.github.io/uAssets/filters/privacy.min.txt",
    },
    FilterList {
        id: "ublock-unbreak",
        name: "uBlock filters – Unbreak",
        url: "https://ublockorigin.github.io/uAssets/filters/unbreak.min.txt",
    },
    FilterList {
        id: "peter-lowe",
        name: "Peter Lowe's ad and tracking servers",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&mimetype=plaintext",
    },
];

/// Most rules in one compiled list. WebKit refuses lists over 150,000 rules;
/// smaller ones also need less memory to compile on a phone.
pub const MAX_RULES: usize = 50_000;

/// Changes whenever the conversion below changes, so that rules compiled by an
/// older version of AnymePlayr are not reused.
const FORMAT: u32 = 2;

/// Does `text` look like a filter list, not an error page or a cut download?
pub fn looks_like_list(text: &str) -> bool {
    let head = text.trim_start().get(..1).unwrap_or("");
    let rules = text
        .lines()
        .filter(|l| l.starts_with("||") || l.contains("##"))
        .take(20)
        .count();
    head != "<" && rules == 20
}

/// The cache name for a list the user added, from its address.
pub fn custom_id(url: &str) -> String {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    format!("custom-{:016x}", h.finish())
}

/// The name a list gives itself (`! Title: …`).
pub fn list_title(text: &str) -> Option<String> {
    let title = text.lines().take(50).find_map(|l| {
        let l = l.trim().strip_prefix(['!', '#'])?.trim();
        let (name, value) = l.split_once(':')?;
        name.eq_ignore_ascii_case("title").then(|| value.trim())
    })?;
    (!title.is_empty()).then(|| title.chars().take(80).collect())
}

fn is_host(s: &str) -> bool {
    clean_host(s).is_some() && s.parse::<std::net::IpAddr>().is_err()
}

/// Filters from the user, in the lists' own format: also understands plain
/// site names (`ads.example`) and hosts files (`0.0.0.0 ads.example`).
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line == "#" || line.starts_with("# ") {
            continue;
        }
        let mut words = line.split_whitespace();
        let first = words.next().unwrap_or("");
        if first.parse::<std::net::IpAddr>().is_ok() {
            for host in words.take_while(|w| !w.starts_with('#')) {
                if is_host(host) && host != "localhost.localdomain" {
                    out.push_str(&format!("||{}^\n", host.to_ascii_lowercase()));
                }
            }
        } else if is_host(line) {
            out.push_str(&format!("||{}^\n", line.to_ascii_lowercase()));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Has at least one rule, and isn't a web page. For lists the user added,
/// which may be short.
pub fn has_rules(normalized: &str) -> bool {
    !normalized.trim_start().starts_with('<')
        && normalized
            .lines()
            .any(|l| !l.starts_with(['!', '[']) && (l.contains("##") || !l.contains(' ')))
}

/// The lines of `normalized` that do nothing here: typing mistakes, and kinds
/// of rules WebKit has no equivalent for (scriptlets).
pub fn unusable_lines(normalized: &str) -> Vec<String> {
    normalized
        .lines()
        .filter(|l| {
            let exception = l.starts_with("@@") || l.contains("#@#");
            !l.starts_with(['!', '[']) && !exception && content_rules(&[l], &[], 100).is_empty()
        })
        .map(str::to_owned)
        .collect()
}

/// Names the rules built from `lists` and `allowed`: same input, same name.
pub fn fingerprint<S: AsRef<str>>(lists: &[S], allowed: &[String]) -> String {
    let mut h = DefaultHasher::new();
    FORMAT.hash(&mut h);
    for l in lists {
        l.as_ref().hash(&mut h);
    }
    allowed.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// A site name as typed or taken from an address: lower case, no `www.`.
/// `None` if it can't be a host name.
pub fn clean_host(host: &str) -> Option<String> {
    let host = host.trim().to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let ok = host.contains('.')
        && host.len() <= 253
        && host
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    ok.then(|| host.to_owned())
}

/// Undoes every earlier rule of its list while one of `hosts` (or a subdomain)
/// is open.
fn except_on(hosts: impl IntoIterator<Item = String>) -> Option<CbRule> {
    let mut domains: Vec<String> = hosts.into_iter().map(|h| format!("*{h}")).collect();
    domains.sort_unstable();
    domains.dedup();
    (!domains.is_empty()).then(|| CbRule {
        trigger: CbTrigger {
            url_filter: ".*".into(),
            if_domain: Some(domains),
            ..CbTrigger::default()
        },
        action: CbAction {
            typ: CbType::IgnorePreviousRules,
            selector: None,
        },
    })
}

/// The lists' exceptions from hiding. The `adblock` crate gets these wrong
/// for WebKit: it turns `site#@#x` ("don't hide x on site") into "hide x
/// everywhere but on site", and drops `$generichide`. So they are taken out of
/// the lists first and applied to the finished rules here.
///
/// Exceptions for `name.*` (any top-level domain) can't be written as WebKit
/// domains and are left out.
#[derive(Default)]
struct HideExceptions {
    /// Selector → sites where it must not hide anything.
    on_sites: HashMap<String, Vec<String>>,
    /// Selectors that must not be used at all.
    everywhere: HashSet<String>,
    /// Sites without the rules meant for all sites.
    no_generic: Vec<String>,
    /// Sites without any hiding.
    no_hiding: Vec<String>,
}

impl HideExceptions {
    /// Take the exceptions out of `list` and return what's left.
    fn take(&mut self, list: &str) -> String {
        let mut rest = String::with_capacity(list.len());
        for line in list.lines() {
            if !self.take_line(line.trim()) {
                rest.push_str(line);
                rest.push('\n');
            }
        }
        rest
    }

    fn take_line(&mut self, line: &str) -> bool {
        if line.starts_with('!') {
            return false;
        }
        if let Some((sites, selector)) = line.split_once("#@#") {
            if sites.is_empty() {
                self.everywhere.insert(selector.to_owned());
            } else {
                let hosts = sites.split(',').filter_map(clean_host);
                self.on_sites
                    .entry(selector.to_owned())
                    .or_default()
                    .extend(hosts);
            }
            return true;
        }
        // `~a.example,name.*##x`: the crate drops `name.*`, which would leave
        // "everywhere but on a.example".
        if let Some((sites, _)) = line.split_once("##") {
            let (not, on): (Vec<&str>, Vec<&str>) = sites
                .split(',')
                .filter(|d| !d.is_empty())
                .partition(|d| d.starts_with('~'));
            return !not.is_empty() && !on.is_empty() && on.iter().all(|d| d.ends_with(".*"));
        }
        let Some((pattern, options)) = line.strip_prefix("@@").and_then(|l| l.rsplit_once('$'))
        else {
            return false;
        };
        let has = |names: &[&str]| options.split(',').any(|o| names.contains(&o));
        let generic = has(&["generichide", "ghide"]);
        let all = has(&["elemhide", "ehide", "document", "doc"]);
        if !generic && !all {
            return false;
        }
        let hosts: Vec<String> = match pattern {
            "" | "*" => options
                .split(',')
                .find_map(|o| o.strip_prefix("domain=").or(o.strip_prefix("from=")))
                .into_iter()
                .flat_map(|d| d.split('|').filter_map(clean_host))
                .collect(),
            // Only whole sites: rules for part of a site stay out.
            _ => pattern
                .strip_prefix("||")
                .and_then(|h| clean_host(h.trim_end_matches('^')))
                .into_iter()
                .collect(),
        };
        if all {
            self.no_hiding.extend(hosts);
        } else {
            self.no_generic.extend(hosts);
        }
        // `$document` also turns off blocking there: leave it for the crate.
        !has(&["document", "doc"])
    }

    /// Apply the `#@#` exceptions to a hiding rule. False: drop the rule.
    fn apply(&self, rule: &mut CbRule) -> bool {
        let Some(selector) = &rule.action.selector else {
            return false;
        };
        if self.everywhere.contains(selector) {
            return false;
        }
        let Some(sites) = self.on_sites.get(selector) else {
            return true;
        };
        if let Some(on) = &mut rule.trigger.if_domain {
            on.retain(|d| {
                let d = d.trim_start_matches('*');
                !sites
                    .iter()
                    .any(|s| d == s || d.strip_suffix(s.as_str()).is_some_and(|r| r.ends_with('.')))
            });
            return !on.is_empty();
        }
        if !sites.is_empty() {
            let not_on = rule.trigger.unless_domain.get_or_insert_default();
            not_on.extend(sites.iter().map(|s| format!("*{s}")));
            not_on.sort_unstable();
            not_on.dedup();
        }
        true
    }
}

/// Split `rules` over lists of at most `max`, each ending with `exceptions`.
fn pack(rules: &[CbRule], exceptions: &[CbRule], max: usize, out: &mut Vec<String>) {
    let room = max.saturating_sub(exceptions.len()).max(1);
    for chunk in rules.chunks(room) {
        let list: Vec<&CbRule> = chunk.iter().chain(exceptions).collect();
        if let Ok(json) = serde_json::to_string(&list) {
            out.push(json);
        }
    }
}

/// Convert filter lists to WebKit content rule lists, as JSON, each with at
/// most `max` rules. Sites in `allowed` keep their ads.
///
/// An exception undoes the rules before it in its own list only. So blocking,
/// hiding on all sites and hiding on some sites go in separate lists, each
/// with the exceptions that belong to it at the end.
pub fn content_rules<S: AsRef<str>>(lists: &[S], allowed: &[String], max: usize) -> Vec<String> {
    let mut set = FilterSet::new(true); // the conversion needs debug mode
    let mut hide = HideExceptions::default();
    for l in lists {
        set.add_filter_list(hide.take(l.as_ref()), ParseOptions::default());
    }
    let Ok((rules, _)) = set.into_content_blocking() else {
        return Vec::new();
    };
    let (mut exceptions, mut blocks) = (Vec::new(), Vec::new());
    let (mut generic, mut specific) = (Vec::new(), Vec::new());
    for mut rule in rules {
        match rule.action.typ {
            CbType::IgnorePreviousRules => exceptions.push(rule),
            CbType::CssDisplayNone => {
                if hide.apply(&mut rule) {
                    if rule.trigger.if_domain.is_some() {
                        specific.push(rule)
                    } else {
                        generic.push(rule)
                    }
                }
            }
            _ => blocks.push(rule),
        }
    }
    // Never block the page the user opened itself.
    if !exceptions.contains(&ignore_previous_fp_documents()) {
        exceptions.push(ignore_previous_fp_documents());
    }
    let allowed: Vec<String> = allowed.iter().filter_map(|h| clean_host(h)).collect();
    exceptions.extend(except_on(allowed.clone()));
    let no_hiding = || hide.no_hiding.iter().chain(&allowed).cloned();

    let mut out = Vec::new();
    pack(&blocks, &exceptions, max, &mut out);
    let not_generic = except_on(no_hiding().chain(hide.no_generic.iter().cloned()));
    pack(&generic, not_generic.as_slice(), max, &mut out);
    pack(&specific, except_on(no_hiding()).as_slice(), max, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn rules(list: &str, max: usize) -> Vec<Vec<Value>> {
        content_rules(&[list], &[], max)
            .iter()
            .map(|j| serde_json::from_str(j).unwrap())
            .collect()
    }
    fn action(r: &Value) -> &str {
        r["action"]["type"].as_str().unwrap()
    }

    #[test]
    fn blocks_hides_and_excepts() {
        let out = rules(
            "||ads.example^$third-party\nshop.example##.banner\n@@||ads.example/ok.js\n",
            100,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(action(&out[1][0]), "css-display-none");
        let kinds: Vec<_> = out[0].iter().map(action).collect();
        assert!(kinds.contains(&"block"));
        // Exceptions come after everything they undo.
        let first = kinds
            .iter()
            .position(|k| *k == "ignore-previous-rules")
            .unwrap();
        assert!(kinds[first..].iter().all(|k| *k == "ignore-previous-rules"));
    }

    /// The hiding rules as (selector, only on, not on).
    fn hides(list: &str) -> Vec<(String, Value, Value)> {
        let mut v: Vec<_> = rules(list, 1000)
            .into_iter()
            .flatten()
            .filter(|r| action(r) == "css-display-none")
            .map(|r| {
                (
                    r["action"]["selector"].as_str().unwrap().to_owned(),
                    r["trigger"]["if-domain"].clone(),
                    r["trigger"]["unless-domain"].clone(),
                )
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    #[test]
    fn hide_exceptions_never_hide() {
        // Alone, an exception does nothing.
        assert!(hides("video.example#@#svg\n").is_empty());
        assert!(hides("~a.example,name.*##.box\n").is_empty());
        let on = |h: &str| serde_json::json!([format!("*{h}")]);
        assert_eq!(
            hides(
                "##.ad\nnews.example#@#.ad\n\
                 a.example,m.b.example##.box\nb.example#@#.box\n\
                 ##.gone\n#@#.gone\nc.example##.x\nc.example#@#.x\n"
            ),
            vec![
                (".ad".into(), Value::Null, on("news.example")),
                (".box".into(), on("a.example"), Value::Null),
            ]
        );
    }

    #[test]
    fn sites_without_hiding() {
        let out = rules(
            "##.ad\na.example##.box\n@@||g.example^$ghide\n@@||e.example^$elemhide\n",
            100,
        );
        let last = |i: usize| out[i].last().unwrap()["trigger"]["if-domain"].clone();
        assert_eq!(out.len(), 2);
        assert_eq!(last(0), serde_json::json!(["*e.example", "*g.example"]));
        assert_eq!(last(1), serde_json::json!(["*e.example"]));
    }

    #[test]
    fn splits_and_repeats_exceptions() {
        let mut list = String::from("@@||ok.example^\n");
        for i in 0..10 {
            list += &format!("||ads{i}.example^\n");
        }
        let out = rules(&list, 6);
        assert!(out.len() > 1);
        let mut blocks = 0;
        for part in &out {
            assert!(part.len() <= 6);
            assert!(part.iter().any(|r| action(r) == "ignore-previous-rules"
                && r["trigger"]["url-filter"].as_str().unwrap().contains("ok")));
            blocks += part.iter().filter(|r| action(r) == "block").count();
        }
        assert_eq!(blocks, 10);
    }

    #[test]
    fn empty_lists_make_no_rules() {
        assert!(rules("! only a comment\n", 100).is_empty());
    }

    #[test]
    fn spots_error_pages() {
        let list: String = (0..30).map(|i| format!("||a{i}.example^\n")).collect();
        assert!(looks_like_list(&list));
        assert!(!looks_like_list("<!DOCTYPE html><p>Not found"));
        assert!(!looks_like_list(""));
    }

    #[test]
    fn filters_as_people_type_them() {
        let text = "! Title: Mine\n# note\nads.example\n0.0.0.0 WWW.Track.example b.example # x\n\
                    127.0.0.1 localhost\n0.0.0.0 0.0.0.0\nsite.example##.ad\n##.box\n||c.example^\n";
        assert_eq!(
            normalize(text),
            "! Title: Mine\n||ads.example^\n||www.track.example^\n||b.example^\n\
             site.example##.ad\n##.box\n||c.example^\n"
        );
        assert_eq!(list_title(text).as_deref(), Some("Mine"));
        assert_eq!(list_title("||a.example^"), None);
    }

    #[test]
    fn short_lists_count_but_pages_do_not() {
        assert!(has_rules("! x\n||a.example^\n"));
        assert!(has_rules("site.example##.ad > div\n"));
        assert!(!has_rules("! only a comment\n"));
        assert!(!has_rules("<!DOCTYPE html>\n<p>||a^</p>"));
        assert!(!has_rules("this is a sentence\n"));
    }

    #[test]
    fn says_which_lines_do_nothing() {
        let text = "||a.example^\nsite.example##.ad\n@@||b.example^\nc.example#@#.x\n! note\n\
                    site.example##+js(nowebrtc)\n";
        assert_eq!(unusable_lines(text), ["site.example##+js(nowebrtc)"]);
    }

    #[test]
    fn own_exceptions_undo_the_lists() {
        let out = rules("||ads.example^\n@@||ads.example^\n", 100);
        assert_eq!(action(&out[0][0]), "block");
        assert_eq!(action(&out[0][1]), "ignore-previous-rules");
    }

    #[test]
    fn fingerprint_follows_the_content() {
        let none: &[String] = &[];
        let base = fingerprint(&["a", "b"], none);
        assert_eq!(base, fingerprint(&["a", "b"], none));
        assert_ne!(base, fingerprint(&["a", "c"], none));
        assert_ne!(base, fingerprint(&["a", "b"], &["x.example".into()]));
    }

    #[test]
    fn allowed_sites_come_last() {
        let out = content_rules(
            &["||ads.example^\n"],
            &["www.Shop.example".into(), "not a host".into()],
            100,
        );
        let list: Vec<Value> = serde_json::from_str(&out[0]).unwrap();
        let last = list.last().unwrap();
        assert_eq!(action(last), "ignore-previous-rules");
        assert_eq!(
            last["trigger"]["if-domain"],
            serde_json::json!(["*shop.example"])
        );
    }

    #[test]
    fn hosts() {
        assert_eq!(clean_host(" WWW.Site.One "), Some("site.one".into()));
        for bad in ["", "localhost", "a..b", "a b.com", "x.com/path", "*.com"] {
            assert_eq!(clean_host(bad), None, "{bad}");
        }
    }
}
