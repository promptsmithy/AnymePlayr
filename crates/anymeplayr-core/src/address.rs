//! Turning what the user types in the address bar into a URL to load.

use url::Url;

/// Search engine used when the input is not a URL. `{}` is replaced by the
/// percent-encoded query.
pub const DEFAULT_SEARCH: &str = "https://duckduckgo.com/?q={}";

/// What the address bar should load for `input`.
///
/// * `example.com`, `example.com/path`, `localhost:8080` → `https://…`
///   (`http://` for localhost and IP addresses)
/// * full `http://` / `https://` URLs are kept as they are
/// * anything else (spaces, no dot, other schemes) becomes a search
pub fn resolve_input(input: &str, search_template: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }

    if let Ok(url) = Url::parse(input) {
        match url.scheme() {
            "http" | "https" if url.host().is_some() => return Some(url),
            // `localhost:8080` parses as scheme "localhost"; fall through.
            _ if !input.contains("://") => {}
            // javascript:, file:, data: … are never loaded from the bar.
            _ => return search(input, search_template),
        }
    }

    if looks_like_host(input) {
        let scheme = if is_local(input) { "http" } else { "https" };
        if let Ok(url) = Url::parse(&format!("{scheme}://{input}"))
            && url.host().is_some()
        {
            return Some(url);
        }
    }

    search(input, search_template)
}

fn looks_like_host(input: &str) -> bool {
    if input.contains(char::is_whitespace) {
        return false;
    }
    let host = host_part(input);
    host == "localhost" || (host.contains('.') && !host.starts_with('.') && !host.ends_with('.'))
}

fn host_part(input: &str) -> &str {
    let end = input.find(['/', '?', '#']).unwrap_or(input.len());
    let authority = &input[..end];
    // Strip a port, but leave IPv6 literals like [::1] alone.
    match authority.rfind(':') {
        Some(i) if !authority.starts_with('[') => &authority[..i],
        _ => authority,
    }
}

fn is_local(input: &str) -> bool {
    let host = host_part(input);
    host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with('[')
        || host.parse::<std::net::Ipv4Addr>().is_ok()
}

fn search(query: &str, template: &str) -> Option<Url> {
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    Url::parse(&template.replace("{}", &encoded)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(input: &str) -> String {
        resolve_input(input, DEFAULT_SEARCH)
            .map(|u| u.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn bare_domains_get_https() {
        assert_eq!(r("example.com"), "https://example.com/");
        assert_eq!(
            r("  example.com/watch?v=1 "),
            "https://example.com/watch?v=1"
        );
        assert_eq!(
            r("sub.example.co.uk:8443/a"),
            "https://sub.example.co.uk:8443/a"
        );
    }

    #[test]
    fn full_urls_are_kept() {
        assert_eq!(r("http://example.com/x"), "http://example.com/x");
        assert_eq!(r("https://example.com"), "https://example.com/");
    }

    #[test]
    fn local_hosts_get_http() {
        assert_eq!(r("localhost:5173"), "http://localhost:5173/");
        assert_eq!(r("127.0.0.1:8080/a"), "http://127.0.0.1:8080/a");
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(r("one piece"), "https://duckduckgo.com/?q=one+piece");
        assert_eq!(r("anime"), "https://duckduckgo.com/?q=anime");
        assert!(r("javascript:alert(1)").starts_with("https://duckduckgo.com/?q="));
        assert!(r("file:///etc/passwd").starts_with("https://duckduckgo.com/?q="));
    }

    #[test]
    fn empty_input_is_nothing() {
        assert_eq!(resolve_input("   ", DEFAULT_SEARCH), None);
    }
}
