//! Is there a newer AnymePlayr? Reads the version list SideStore uses, or on a
//! computer the list of releases: not each of them has an app for it.

use serde::{Deserialize, Serialize};

/// The parts of a SideStore source that matter here.
#[derive(Deserialize)]
pub struct Source {
    apps: Vec<App>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct App {
    bundle_identifier: String,
    versions: Vec<Version>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    version: String,
    #[serde(default)]
    localized_description: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Update {
    pub version: String,
    /// What's new, as plain text.
    pub notes: String,
}

/// The parts of a GitHub release that matter here.
#[derive(Deserialize)]
pub struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

/// "1.2.3" or the test version "1.2.3-beta.4" → its numbers, which sort as the
/// versions do: 1.2.3 is newer than its tests. Anything else isn't a version
/// of AnymePlayr.
fn numbers(version: &str) -> Option<[u32; 4]> {
    let (version, test) = match version.split_once("-beta.") {
        Some((version, n)) => (version, n.parse().ok().filter(|n| *n < FINISHED)?),
        None => (version, FINISHED),
    };
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??, test];
    parts.next().is_none().then_some(all)
}

/// In place of the number of a test version.
const FINISHED: u32 = u32::MAX;

/// The newest version of the app in the list, if it's newer than `current`.
pub fn newer(source: &Source, bundle_id: &str, current: &str) -> Option<Update> {
    let versions = source
        .apps
        .iter()
        .filter(|a| a.bundle_identifier == bundle_id)
        .flat_map(|a| &a.versions)
        .map(|v| (v.version.as_str(), v.localized_description.as_str()));
    newest(versions, current)
}

/// How the names of the downloads end.
pub const WINDOWS_APP: &str = "_x64.exe";
pub const MAC_APP: &str = "_mac.dmg";

/// The same for a computer: the newest release with an `app` for it. Test
/// versions (pre-releases) count only with `tests`.
pub fn newer_release(
    releases: &[Release],
    app: &str,
    current: &str,
    tests: bool,
) -> Option<Update> {
    let versions = releases
        .iter()
        .filter(|r| !r.draft && (tests || !r.prerelease))
        .filter(|r| r.assets.iter().any(|a| a.name.ends_with(app)))
        // The notes are for every device, so they may not fit this one.
        .filter_map(|r| Some((r.tag_name.strip_prefix('v')?, "")));
    newest(versions, current)
}

/// The page to download a version from. Nothing if it isn't a version.
pub fn page(repo: &str, version: &str) -> Option<String> {
    let [a, b, c, test] = numbers(version)?;
    let test = match test {
        FINISHED => String::new(),
        n => format!("-beta.{n}"),
    };
    Some(format!("{repo}/releases/tag/v{a}.{b}.{c}{test}"))
}

fn newest<'a>(versions: impl Iterator<Item = (&'a str, &'a str)>, current: &str) -> Option<Update> {
    let current = numbers(current)?;
    versions
        .filter_map(|(v, notes)| Some((numbers(v)?, v, notes)))
        .max_by_key(|(n, ..)| *n)
        .filter(|(n, ..)| *n > current)
        .map(|(_, version, notes)| Update {
            version: version.into(),
            notes: notes
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(300)
                .collect::<String>()
                .trim()
                .to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(versions: &[&str], current: &str) -> Option<String> {
        let versions: Vec<_> = versions
            .iter()
            .map(|v| serde_json::json!({ "version": v, "localizedDescription": "New\nthings", "size": 1 }))
            .collect();
        let json = serde_json::json!({ "name": "AnymePlayr", "apps": [
            { "bundleIdentifier": "other", "versions": [{ "version": "9.0.0" }] },
            { "bundleIdentifier": "anymeplayr", "versions": versions },
        ]});
        let source: Source = serde_json::from_value(json).unwrap();
        newer(&source, "anymeplayr", current).map(|u| {
            assert_eq!(u.notes, "New things");
            u.version
        })
    }

    #[test]
    fn finds_only_newer_versions() {
        assert_eq!(
            check(&["0.4.3", "0.4.2"], "0.4.2").as_deref(),
            Some("0.4.3")
        );
        // By number, not by text or by place in the list.
        assert_eq!(
            check(&["0.9.0", "0.10.0"], "0.9.0").as_deref(),
            Some("0.10.0")
        );
        assert_eq!(check(&["0.4.2"], "0.4.2"), None);
        assert_eq!(check(&["0.4.2"], "0.5.0"), None);
        assert_eq!(check(&[], "0.4.2"), None);
        assert_eq!(check(&["latest", "1.0", "1.0.0.1"], "0.4.2"), None);
    }

    #[test]
    fn finds_only_releases_with_an_app_for_this_computer() {
        let release = |tag: &str, file: &str, pre: bool| {
            serde_json::json!({ "tag_name": tag, "draft": false, "prerelease": pre,
                "assets": [{ "name": "AnymePlayr.ipa" }, { "name": file }] })
        };
        let list = serde_json::json!([
            release("v0.6.0", "AnymePlayr_0.6.0_x64.exe", true),
            release("v0.5.1", "notes.txt", false),
            release("v0.5.0", "AnymePlayr_0.5.0_x64.exe", false),
            release("v0.4.8", "AnymePlayr_0.4.8_x64.exe", false),
        ]);
        let list: Vec<Release> = serde_json::from_value(list).unwrap();
        let found = |current| newer_release(&list, WINDOWS_APP, current, false).map(|u| u.version);
        assert_eq!(found("0.4.8").as_deref(), Some("0.5.0"));
        assert_eq!(found("0.5.0"), None);
        // From a test version on to the finished one.
        assert_eq!(found("0.5.0-beta.2").as_deref(), Some("0.5.0"));
        // None of these is for a Mac.
        assert_eq!(newer_release(&list, MAC_APP, "0.4.8", false), None);
    }

    #[test]
    fn finds_test_versions_only_when_asked() {
        let release = |tag: &str, pre: bool| {
            serde_json::json!({ "tag_name": tag, "prerelease": pre,
                "assets": [{ "name": format!("AnymePlayr_{}_x64.exe", &tag[1..]) }] })
        };
        let list = serde_json::json!([
            release("v1.1.0-beta.2", true),
            release("v1.1.0-beta.10", true),
            release("v1.0.0", false),
        ]);
        let mut list: Vec<Release> = serde_json::from_value(list).unwrap();
        let found = |list: &[Release], current, tests| {
            newer_release(list, WINDOWS_APP, current, tests).map(|u| u.version)
        };
        assert_eq!(found(&list, "1.0.0", false), None);
        assert_eq!(
            found(&list, "1.0.0", true).as_deref(),
            Some("1.1.0-beta.10")
        );
        assert_eq!(found(&list, "1.1.0-beta.10", true), None);
        list.push(serde_json::from_value(release("v1.1.0", false)).unwrap());
        for tests in [false, true] {
            assert_eq!(
                found(&list, "1.1.0-beta.10", tests).as_deref(),
                Some("1.1.0")
            );
            assert_eq!(found(&list, "1.1.0", tests), None);
        }
    }

    #[test]
    fn a_page_only_for_a_version() {
        assert_eq!(
            page("https://example.com/anymeplayr", "0.5.0").as_deref(),
            Some("https://example.com/anymeplayr/releases/tag/v0.5.0")
        );
        assert_eq!(
            page("https://example.com/anymeplayr", "0.5.0-beta.3").as_deref(),
            Some("https://example.com/anymeplayr/releases/tag/v0.5.0-beta.3")
        );
        for no in [
            "../x",
            "0.5.0-beta.",
            "0.5.0-beta.1/../x",
            "0.5.0-rc.1",
            "0.5.0-beta.4294967295",
        ] {
            assert_eq!(page("https://example.com/anymeplayr", no), None);
        }
        assert_eq!(page("https://example.com/anymeplayr", "0.5.0&calc"), None);
    }
}
