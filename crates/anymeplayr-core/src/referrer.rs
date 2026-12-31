//! The Referer / Origin a browser would send for a request made by a page.
//!
//! Browsers default to the `strict-origin-when-cross-origin` policy: the
//! full address for requests to the same origin, only the origin for other
//! sites, and nothing when going from https to http. Video hosts often check
//! this and reject anything else (e.g. a full embed URL → 403).

use url::Url;

/// (Referer, Origin) for a request from `page` to `target`.
pub fn headers_for(page: &Url, target: &Url) -> (Option<String>, Option<String>) {
    let same_origin = page.origin() == target.origin();
    let downgrade = page.scheme() == "https" && target.scheme() == "http";
    let origin = page.origin().ascii_serialization();
    let referer = if same_origin {
        let mut full = page.clone();
        full.set_fragment(None);
        Some(full.to_string())
    } else if downgrade {
        None
    } else {
        Some(format!("{origin}/"))
    };
    // Players load streams with fetch/XHR, which send Origin cross-origin.
    (referer, (!same_origin).then_some(origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn cross_origin_sends_origin_only() {
        let (r, o) = headers_for(
            &u("https://player.example/stream/s-2/2143/sub?x=1"),
            &u("https://cdn.example/a.m3u8"),
        );
        assert_eq!(r.as_deref(), Some("https://player.example/"));
        assert_eq!(o.as_deref(), Some("https://player.example"));
    }

    #[test]
    fn same_origin_sends_full_url() {
        let (r, o) = headers_for(&u("https://ex.com/watch/1#t=3"), &u("https://ex.com/v.mp4"));
        assert_eq!(r.as_deref(), Some("https://ex.com/watch/1"));
        assert_eq!(o, None);
    }

    #[test]
    fn https_to_http_sends_no_referer() {
        let (r, _) = headers_for(&u("https://ex.com/watch"), &u("http://cdn.ex/v.mp4"));
        assert_eq!(r, None);
    }
}
