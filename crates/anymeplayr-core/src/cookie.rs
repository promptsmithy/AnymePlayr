//! Which of the site view's cookies go along with a request of the proxy.
//!
//! The same rule WebKit follows for pages: cookies only go to the site whose
//! page is open, never to a third party. Which stream belongs to which frame
//! is something the untrusted page says, so that can't be the test: `page` must
//! be the address the site view itself reports.

use url::Url;

#[derive(Clone)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// `.example.com` for a whole domain, `example.com` for only that host.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    /// Unix seconds; `None` lasts for the session.
    pub expires: Option<f64>,
}

/// Longest `Cookie` header sent; servers refuse much more.
const MAX_HEADER: usize = 8 * 1024;

fn within(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|rest| rest.ends_with('.'))
}

impl Cookie {
    fn applies(&self, page: &str, target: &Url, now: f64) -> bool {
        let Some(host) = target.host_str() else {
            return false;
        };
        let domain = self.domain.to_ascii_lowercase();
        let (whole, domain) = match domain.strip_prefix('.') {
            Some(d) => (true, d),
            None => (false, domain.as_str()),
        };
        let reaches = host == domain || (whole && within(host, domain));
        // Same site as the page: at or below its host, or the cookie itself
        // covers both. Browsers refuse cookies for a public suffix like
        // `co.uk`, so a shared one proves they belong together.
        let same_site = !domain.is_empty()
            && (within(host, page.strip_prefix("www.").unwrap_or(page))
                || (whole && within(page, domain)));
        reaches
            && same_site
            && (!self.secure || target.scheme() == "https")
            && self.expires.is_none_or(|e| e > now)
            && path_matches(target.path(), &self.path)
            && self.is_clean()
    }

    /// Nothing that could break out of the header.
    fn is_clean(&self) -> bool {
        let ok = |s: &str| s.chars().all(|c| !c.is_control() && c != ';');
        !self.name.is_empty() && ok(&self.name) && ok(&self.value)
    }
}

fn path_matches(path: &str, cookie: &str) -> bool {
    path == cookie
        || path
            .strip_prefix(cookie)
            .is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

/// The `Cookie` header for a request to `target` while `page` is open.
/// `now` is Unix seconds.
pub fn header(cookies: &[Cookie], page: &Url, target: &Url, now: f64) -> Option<String> {
    let page = page.host_str()?;
    let mut fit: Vec<&Cookie> = cookies
        .iter()
        .filter(|c| c.applies(page, target, now))
        .collect();
    // The most specific path first, as browsers send them.
    fit.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    let mut out = String::new();
    for c in fit {
        if out.len() + c.name.len() + c.value.len() + 3 > MAX_HEADER {
            break;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(&c.name);
        out.push('=');
        out.push_str(&c.value);
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str) -> Cookie {
        Cookie {
            name: "a".into(),
            value: "1".into(),
            domain: domain.into(),
            path: "/".into(),
            secure: false,
            expires: None,
        }
    }

    fn sent(c: Cookie, page: &str, target: &str) -> bool {
        let u = |s| Url::parse(s).unwrap();
        header(&[c], &u(page), &u(target), 100.0).is_some()
    }

    #[test]
    fn same_site_gets_them() {
        for (domain, page, target) in [
            (
                "site.com",
                "https://site.com/ep1",
                "https://site.com/v.m3u8",
            ),
            (
                ".site.com",
                "https://site.com/",
                "https://cdn.site.com/v.m3u8",
            ),
            (
                ".site.com",
                "https://watch.site.com/",
                "https://cdn.site.com/v",
            ),
            (
                "cdn.site.com",
                "https://www.site.com/",
                "https://cdn.site.com/v",
            ),
        ] {
            assert!(sent(cookie(domain), page, target), "{domain} {target}");
        }
    }

    #[test]
    fn other_sites_never_do() {
        for (domain, page, target) in [
            // A page that reports another site's address as its stream.
            (".bank.com", "https://evil.com/", "https://bank.com/pay.mp4"),
            ("bank.com", "https://evil.com/", "https://bank.com/pay.mp4"),
            // Looks alike, isn't.
            (".site.com", "https://evilsite.com/", "https://site.com/v"),
            (
                "site.com",
                "https://site.com.evil.com/",
                "https://site.com/v",
            ),
            // Only for one host.
            ("site.com", "https://site.com/", "https://cdn.site.com/v"),
            ("site.com", "https://site.com/", "https://cdn.com/v"),
        ] {
            assert!(!sent(cookie(domain), page, target), "{domain} {target}");
        }
    }

    #[test]
    fn limits_hold() {
        let (page, https) = ("https://site.com/", "https://site.com/video/1.ts");
        let with = |f: fn(&mut Cookie)| {
            let mut c = cookie("site.com");
            f(&mut c);
            c
        };
        assert!(!sent(with(|c| c.secure = true), page, "http://site.com/v"));
        assert!(sent(with(|c| c.secure = true), page, https));
        assert!(!sent(with(|c| c.expires = Some(99.0)), page, https));
        assert!(sent(with(|c| c.expires = Some(101.0)), page, https));
        assert!(sent(with(|c| c.path = "/video".into()), page, https));
        assert!(!sent(with(|c| c.path = "/vid".into()), page, https));
        assert!(!sent(
            with(|c| c.value = "x\r\nHost: b".into()),
            page,
            https
        ));
    }

    #[test]
    fn joins_the_most_specific_first() {
        let mut deep = cookie("site.com");
        (deep.name, deep.path) = ("b".into(), "/video".into());
        let u = |s| Url::parse(s).unwrap();
        let h = header(
            &[cookie("site.com"), deep],
            &u("https://site.com/"),
            &u("https://site.com/video/1"),
            0.0,
        );
        assert_eq!(h.as_deref(), Some("b=1; a=1"));
    }
}
