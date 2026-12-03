//! The caller's network address. `X-Forwarded-*` headers are believed only from a configured proxy address.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap};
use pyn_core::source_range::{SourceRange, unmap};

use crate::AppState;

/// The peers whose `X-Forwarded-*` headers are believed; empty believes none.
#[derive(Debug, Clone, Default)]
pub struct TrustedProxies(Arc<[SourceRange]>);

impl TrustedProxies {
    /// A comma-separated list of addresses and CIDR blocks.
    pub fn parse(list: &str) -> Result<Self, String> {
        list.split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| SourceRange::parse(entry).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()
            .map(|ranges| Self(ranges.into()))
    }

    fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|r| r.contains(ip))
    }
}

/// A key for the caller's address; an IPv6 address stands for its whole /64.
pub(crate) struct Client(pub Option<String>);

/// Whether the connection comes from a trusted proxy.
pub(crate) struct ViaProxy(pub bool);

fn key(raw: &str) -> String {
    match raw.trim().parse::<IpAddr>() {
        Ok(IpAddr::V6(ip)) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
        Ok(ip) => ip.to_string(),
        Err(_) => raw.trim().chars().take(64).collect(),
    }
}

fn peer(extensions: &Extensions) -> Option<IpAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| unmap(c.0.ip()))
}

/// The caller behind a trusted peer: `X-Forwarded-For` from the right past every trusted proxy, to the first other entry.
/// An empty or unreadable entry stops the walk at the last proxy reached.
fn forwarded(headers: &HeaderMap, from: IpAddr, trusted: &TrustedProxies) -> String {
    let mut reached = from.to_string();
    for line in headers.get_all("x-forwarded-for").iter().rev() {
        let Ok(line) = line.to_str() else {
            return reached;
        };
        for entry in line.rsplit(',').map(str::trim) {
            if entry.is_empty() {
                return reached;
            }
            match entry.parse::<IpAddr>().map(unmap) {
                Ok(ip) if trusted.contains(ip) => reached = ip.to_string(),
                Ok(ip) => return ip.to_string(),
                Err(_) => return entry.to_string(),
            }
        }
    }
    reached
}

/// The caller's address as text: the peer, or what a trusted peer forwarded.
/// Rate limits and service credential source checks both start here.
pub(crate) fn address(
    headers: &HeaderMap,
    extensions: &Extensions,
    trusted: &TrustedProxies,
) -> Option<String> {
    let from = peer(extensions)?;
    Some(if trusted.contains(from) {
        forwarded(headers, from, trusted)
    } else {
        from.to_string()
    })
}

/// The caller's address as an IP, when it parses.
pub(crate) fn source_ip(
    headers: &HeaderMap,
    extensions: &Extensions,
    trusted: &TrustedProxies,
) -> Option<IpAddr> {
    address(headers, extensions, trusted)?.parse().ok()
}

impl FromRequestParts<AppState> for ViaProxy {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(ViaProxy(
            peer(&parts.extensions).is_some_and(|ip| state.trusted_proxies.contains(ip)),
        ))
    }
}

impl FromRequestParts<AppState> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Client(
            address(&parts.headers, &parts.extensions, &state.trusted_proxies).map(|a| key(&a)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(lines: &[&str]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for line in lines {
            map.append("x-forwarded-for", HeaderValue::from_str(line).unwrap());
        }
        map
    }

    fn from(peer: &str) -> Extensions {
        let mut ext = Extensions::new();
        ext.insert(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 4000)));
        ext
    }

    fn proxies() -> TrustedProxies {
        TrustedProxies::parse("10.0.0.9, 192.168.7.0/24, 2001:db8:ffff::/48").unwrap()
    }

    #[test]
    fn a_trusted_peer_yields_the_first_untrusted_entry_from_the_right() {
        let cases: &[(&[&str], &str)] = &[
            (&["1.1.1.1"], "1.1.1.1"),
            (&["9.9.9.9, 1.1.1.1"], "1.1.1.1"),
            (&["9.9.9.9, 1.1.1.1, 192.168.7.4"], "1.1.1.1"),
            (&["9.9.9.9, 1.1.1.1, 192.168.7.4, 10.0.0.9"], "1.1.1.1"),
            (&["9.9.9.9", "1.1.1.1", "192.168.7.4"], "1.1.1.1"),
            (&["  1.1.1.1 ,\t 192.168.7.4  "], "1.1.1.1"),
            (&["2001:db8::1, 2001:db8:ffff::2"], "2001:db8::1"),
            (&["::ffff:1.1.1.1, ::ffff:192.168.7.4"], "1.1.1.1"),
            (&["192.168.7.5, 192.168.7.4"], "192.168.7.5"),
            (&["1.1.1.1, nonsense"], "nonsense"),
            (&["1.1.1.1,, 192.168.7.4"], "192.168.7.4"),
            (&["1.1.1.1,"], "10.0.0.9"),
            (&[""], "10.0.0.9"),
            (&[], "10.0.0.9"),
        ];
        for (lines, want) in cases {
            assert_eq!(
                address(&headers(lines), &from("10.0.0.9"), &proxies()).as_deref(),
                Some(*want),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn a_non_text_line_stops_the_walk() {
        let mut map = headers(&["9.9.9.9"]);
        map.append("x-forwarded-for", HeaderValue::from_bytes(b"\xff").unwrap());
        map.append("x-forwarded-for", HeaderValue::from_static("192.168.7.4"));
        assert_eq!(
            address(&map, &from("10.0.0.9"), &proxies()).as_deref(),
            Some("192.168.7.4")
        );
    }

    #[test]
    fn the_header_is_ignored_from_any_other_peer() {
        let h = headers(&["10.0.0.9, 192.168.7.4"]);
        for (peer, trusted) in [
            ("10.0.0.8", proxies()),
            ("8.8.8.8", proxies()),
            ("10.0.0.9", TrustedProxies::default()),
        ] {
            assert_eq!(
                address(&h, &from(peer), &trusted).as_deref(),
                Some(peer),
                "{peer}"
            );
        }
        assert_eq!(address(&h, &Extensions::new(), &proxies()), None);
    }

    #[test]
    fn a_mapped_ipv4_peer_matches_an_ipv4_proxy() {
        assert_eq!(
            address(&headers(&["1.1.1.1"]), &from("::ffff:10.0.0.9"), &proxies()).as_deref(),
            Some("1.1.1.1")
        );
    }

    #[test]
    fn a_bad_entry_is_refused() {
        for bad in ["proxy", "10.0.0.0/33", "10.0.0.1:80"] {
            assert!(TrustedProxies::parse(bad).is_err(), "{bad}");
        }
        assert!(TrustedProxies::parse(" , ").unwrap().0.is_empty());
    }

    #[test]
    fn an_ipv6_client_is_keyed_by_its_64() {
        assert_eq!(key("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
    }
}
