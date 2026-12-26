//! Link inspector: what a link really is before it is opened.

use url::{Host, Url};

/// Query parameters that only track who clicked (shares, ads, newsletters).
const TRACKING: &[&str] = &[
    "fbclid", "gclid", "dclid", "gbraid", "wbraid", "yclid", "msclkid", "ttclid", "twclid", "igsh", "igshid", "si",
    "mc_cid", "mc_eid", "_hsenc", "_hsmi", "ref_src", "ref_url", "spm", "share_id", "feature", "_openstat",
];

fn is_tracking(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("utm_") || TRACKING.contains(&name.as_str())
}

/// The URL without tracking parameters and fragment-free of nothing else: path, port and the
/// remaining query stay as they are. Unparsable text is returned unchanged.
pub fn clean(link: &str) -> String {
    let Ok(mut url) = Url::parse(link) else { return link.to_owned() };
    if let Some(query) = url.query() {
        // The raw pairs stay byte for byte: re-encoding would break signed and non-UTF-8 links.
        let tracks = |pair: &&str| url::form_urlencoded::parse(pair.as_bytes()).next().is_some_and(|(name, _)| is_tracking(&name));
        let kept = query.split('&').filter(|pair| !tracks(pair)).collect::<Vec<_>>().join("&");
        url.set_query(Some(kept.as_str()).filter(|kept| !kept.is_empty()));
    }
    url.into()
}

/// What deserves a second look before opening: shown to the user in Russian.
pub fn warnings(link: &str) -> Vec<&'static str> {
    let Ok(url) = Url::parse(link) else { return vec!["Не удалось разобрать адрес"] };
    let mut found = Vec::new();
    if url.scheme() == "http" {
        found.push("Без шифрования (http): содержимое можно подменить по дороге");
    }
    match url.host() {
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => found.push("Вместо домена — IP-адрес"),
        Some(Host::Domain(domain)) => {
            if domain.split('.').any(|label| label.starts_with("xn--")) {
                found.push("Домен с нелатинскими буквами (punycode): может притворяться известным сайтом");
            }
        }
        None => found.push("В адресе нет домена"),
    }
    if url.port().is_some() {
        found.push("Нестандартный порт");
    }
    if !url.username().is_empty() || url.password().is_some() {
        found.push("Логин в адресе: часть до @ — не домен");
    }
    found
}

/// Where a redirect response points, resolved against the URL that answered.
/// Loopback, private and link-local addresses: a link must not make the client probe the LAN.
/// shortcut: checks literal hosts only, a public name resolving to a LAN address still passes.
pub fn local_host(link: &str) -> bool {
    let Ok(url) = Url::parse(link) else { return true };
    match url.host() {
        Some(Host::Ipv4(ip)) => local_ip(ip.into()),
        Some(Host::Ipv6(ip)) => local_ip(ip.into()),
        Some(Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost") || domain.ends_with(".local")
        }
        None => true,
    }
}

/// An address in this machine or its local network: one filter for the URL host and for the
/// address a name resolves to, IPv4 and IPv6 alike (an IPv4-mapped IPv6 is judged as IPv4).
pub fn local_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
                // 100.64.0.0/10: carrier-grade NAT and VPN overlays (Tailscale).
                || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64)
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => local_ip(ip.into()),
            None => ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}

pub fn redirect_target(from: &str, location: &str) -> Option<String> {
    let next = Url::parse(from).ok()?.join(location).ok()?;
    // A login in the URL disguises the host; such a hop is not followed.
    (matches!(next.scheme(), "http" | "https") && next.username().is_empty() && next.password().is_none())
        .then(|| next.into())
}

/// `host` of a URL for display, e.g. the final domain of a chain.
pub fn host(link: &str) -> Option<String> {
    Url::parse(link).ok()?.host_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_hosts_are_refused() {
        for link in ["http://127.0.0.1/", "http://192.168.1.1/", "http://169.254.169.254/x", "http://[::1]/", "http://localhost:8080/", "http://router.local/"] {
            assert!(local_host(link), "{link}");
        }
        assert!(!local_host("https://example.com/"));
        assert!(!local_host("http://8.8.8.8/"));
        // The same filter for IPv6 forms of local IPv4 and for carrier-grade NAT.
        for link in ["http://[::ffff:0.0.0.0]/", "http://[::ffff:10.0.0.1]/", "http://100.100.1.1/", "http://[fd00::1]/"] {
            assert!(local_host(link), "{link}");
        }
        assert!(!local_ip("100.128.0.1".parse().unwrap()));
        assert_eq!(redirect_target("https://a.com/", "https://user:pw@b.com/"), None);
    }

    #[test]
    fn strips_trackers_only() {
        assert_eq!(
            clean("https://open.spotify.com/track/1?si=abc&utm_source=x&context=y#t"),
            "https://open.spotify.com/track/1?context=y#t"
        );
        assert_eq!(clean("https://www.instagram.com/p/X/?igsh=Zz"), "https://www.instagram.com/p/X/");
        assert_eq!(clean("https://a.b/?FBCLID=1&UTM_Medium=2"), "https://a.b/");
        assert_eq!(clean("https://a.b/?q=1"), "https://a.b/?q=1");
        // What stays is not re-encoded: signatures, bare names, cp1251.
        assert_eq!(clean("https://a.b/?s=a%20b~c&flag&utm_id=1&q=%EF%F0"), "https://a.b/?s=a%20b~c&flag&q=%EF%F0");
        assert_eq!(clean("not a url"), "not a url");
    }

    #[test]
    fn flags_risky_addresses() {
        assert!(warnings("https://example.com/").is_empty());
        assert_eq!(warnings("http://1.2.3.4:8080/").len(), 3);
        assert_eq!(warnings("https://xn--80ak6aa92e.com/").len(), 1);
        assert_eq!(warnings("https://google.com@evil.example/").len(), 1);
    }

    #[test]
    fn redirects_resolve_relative_and_refuse_other_schemes() {
        assert_eq!(redirect_target("https://bit.ly/x", "/y?z=1").as_deref(), Some("https://bit.ly/y?z=1"));
        assert_eq!(redirect_target("https://bit.ly/x", "https://t.co/a").as_deref(), Some("https://t.co/a"));
        assert_eq!(redirect_target("https://bit.ly/x", "javascript:alert(1)"), None);
        assert_eq!(redirect_target("https://bit.ly/x", "file:///C:/"), None);
    }
}
