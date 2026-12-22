// get the real client ip when we're behind caddy.
// anyone can fake X-Forwarded-For so only trust it with TRUST_PROXY=1

use axum::http::HeaderMap;
use std::net::IpAddr;

pub fn trust_proxy_from_env() -> bool {
    matches!(
        std::env::var("TRUST_PROXY").as_deref(),
        Ok("1") | Ok("true")
    )
}

// last entry is the one caddy added, the earlier ones can be faked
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

// stops other websites from connecting to us through their visitors.
// no Origin means it's a script, which could connect anyway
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
        _ => false, // "Origin: null"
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
        // 1.2.3.4 is faked by the client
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
        assert!(ok(None, "squackroom.duckdns.org"));
        assert!(!ok(Some("https://evil.example"), "squackroom.duckdns.org"));
        assert!(!ok(
            Some("https://squackroom.duckdns.org.evil.example"),
            "squackroom.duckdns.org"
        ));
        assert!(!ok(Some("http://localhost:3000"), "localhost:5180"));
        assert!(!ok(Some("null"), "squackroom.duckdns.org"));
    }
}
