//! Finding the real client IP when we sit behind a reverse proxy (Caddy).
//!
//! Behind Caddy, every connection comes from Caddy's own address, so the
//! socket's IP is useless for per-IP limits. Caddy writes the real address in
//! the `X-Forwarded-For` header instead. Anyone can send that header, though,
//! so we only believe it when told we're behind a trusted proxy
//! (`TRUST_PROXY=1`) and nothing but the proxy can reach us.

use axum::http::HeaderMap;
use std::net::IpAddr;

/// Whether the `TRUST_PROXY` env var is set to `1` or `true`.
pub fn trust_proxy_from_env() -> bool {
    matches!(
        std::env::var("TRUST_PROXY").as_deref(),
        Ok("1") | Ok("true")
    )
}

/// The client's IP: from `X-Forwarded-For` if we trust the proxy, otherwise
/// the address of whoever opened the connection (`peer`).
///
/// The header is a comma-separated list; each proxy on the way appends the
/// address it saw. The **last** entry is the one our own proxy added, so it's
/// the only one we can trust (earlier ones could be made up by the client).
/// Anything missing or unreadable falls back to `peer`.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if !trust_proxy {
        return peer;
    }
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|list| list.rsplit(',').next())
        .and_then(|last| last.trim().parse().ok())
        .unwrap_or(peer)
}

/// Whether a WebSocket request comes from a page on our own site.
///
/// Browsers send `Origin` (the site the page came from) on every WebSocket,
/// and a page can't fake it. Without this check, any website could open
/// connections to us from its visitors' browsers, each with its own IP and
/// rate limits, e.g. to guess room codes and PINs.
///
/// "Our own site" = the same host as the request went to, so no address has
/// to be configured: it works on localhost, a LAN address and the domain.
/// No `Origin` at all is allowed: that's a script or test, not a browser
/// page on another site, and a script can always connect directly anyway.
pub fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get("origin") else {
        return true;
    };
    let host = headers.get("host").and_then(|h| h.to_str().ok());
    let origin_host = origin
        .to_str()
        .ok()
        .and_then(|o| o.split_once("://"))
        .map(|(_scheme, rest)| rest);
    match (origin_host, host) {
        (Some(o), Some(h)) => o.eq_ignore_ascii_case(h),
        _ => false, // e.g. "Origin: null" (sandboxed pages, local files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CADDY: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(172, 18, 0, 3));

    fn xff(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", value.parse().unwrap());
        h
    }

    #[test]
    fn ignores_header_when_not_trusted() {
        assert_eq!(client_ip(CADDY, &xff("203.0.113.7"), false), CADDY);
    }

    #[test]
    fn reads_header_when_trusted() {
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(client_ip(CADDY, &xff("203.0.113.7"), true), ip);
    }

    #[test]
    fn takes_last_entry_of_a_list() {
        // The client faked "1.2.3.4"; our proxy appended the real address.
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(client_ip(CADDY, &xff("1.2.3.4, 203.0.113.7"), true), ip);
    }

    #[test]
    fn reads_ipv6() {
        let ip: IpAddr = "2001:db8::1".parse().unwrap();
        assert_eq!(client_ip(CADDY, &xff("2001:db8::1"), true), ip);
    }

    #[test]
    fn falls_back_to_peer_when_missing_or_garbage() {
        assert_eq!(client_ip(CADDY, &HeaderMap::new(), true), CADDY);
        assert_eq!(client_ip(CADDY, &xff("not-an-ip"), true), CADDY);
    }

    fn ws_headers(origin: Option<&str>, host: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("host", host.parse().unwrap());
        if let Some(o) = origin {
            h.insert("origin", o.parse().unwrap());
        }
        h
    }

    #[test]
    fn only_our_own_pages_may_connect() {
        let ok = |o: Option<&str>, h: &str| same_origin(&ws_headers(o, h));
        assert!(ok(
            Some("https://squackroom.duckdns.org"),
            "squackroom.duckdns.org"
        ));
        assert!(ok(Some("http://localhost:5180"), "localhost:5180"));
        assert!(ok(
            Some("https://SquackRoom.duckdns.org"),
            "squackroom.duckdns.org"
        ));
        assert!(ok(None, "squackroom.duckdns.org")); // a script, not a web page
        assert!(!ok(Some("https://evil.example"), "squackroom.duckdns.org"));
        assert!(!ok(
            Some("https://squackroom.duckdns.org.evil.example"),
            "squackroom.duckdns.org"
        ));
        assert!(!ok(Some("http://localhost:3000"), "localhost:5180"));
        assert!(!ok(Some("null"), "squackroom.duckdns.org"));
    }
}
