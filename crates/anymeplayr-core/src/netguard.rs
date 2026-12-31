//! Refusing to proxy requests to the user's own machine or network.
//!
//! Stream URLs come from untrusted pages. Without this check a page could
//! report `http://127.0.0.1:…` or a router address and have AnymePlayr fetch it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

/// True if `url` is http(s) and points at a public host.
pub fn is_public_http(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            !(d == "localhost"
                || d.ends_with(".localhost")
                || d.ends_with(".local")
                || !d.contains('.'))
        }
        Some(Host::Ipv4(ip)) => is_public_ip(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_public_ip(IpAddr::V6(ip)),
        None => false,
    }
}

/// The same for an address a host name turned out to have.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.octets()[0] == 0 // "this machine"
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64) // CGNAT
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || (seg & 0xfe00) == 0xfc00 // unique local
                || (seg & 0xffc0) == 0xfe80) // link local
                && embedded_v4(v6).is_none_or(|v4| is_public_ip(IpAddr::V4(v4)))
        }
    }
}

/// The IPv4 address inside a mapped (`::ffff:`) or NAT64 (`64:ff9b::`) one.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    match v6.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, a, b] => {
            Some(Ipv4Addr::from((u32::from(a) << 16) | u32::from(b)))
        }
        _ => v6.to_ipv4_mapped(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> bool {
        is_public_http(&Url::parse(s).unwrap())
    }

    #[test]
    fn public_hosts_pass() {
        assert!(ok("https://cdn.example.com/a.m3u8"));
        assert!(ok("http://8.8.8.8/x"));
        assert!(ok("http://[64:ff9b::808:808]/x"));
    }

    #[test]
    fn local_hosts_are_refused() {
        for u in [
            "http://localhost:8080/",
            "http://127.0.0.1/",
            "http://192.168.1.1/",
            "http://10.0.0.5/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[64:ff9b::c0a8:101]/",
            "http://0.1.2.3/",
            "http://printer.local/",
            "http://intranet/",
            "file:///etc/passwd",
        ] {
            assert!(!ok(u), "{u} should be refused");
        }
    }
}
