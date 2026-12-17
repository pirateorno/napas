//! Discord device cookies kept in memory across sign-in and authenticated REST calls.
//!
//! Follows Serein's `crates/discord-api/src/device.rs` (MIT OR Apache-2.0): only
//! `https://discord.com` cookies are taken and sent, bounded to 16 entries and 4096 bytes each.

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::DateTime;
use url::Url;
use wreq::header::{COOKIE, HeaderMap, HeaderValue, SET_COOKIE};

const HOST: &str = "discord.com";
const MAX_COOKIES: usize = 16;
const MAX_COOKIE_BYTES: usize = 4096;
const MAX_LIFETIME: Duration = Duration::from_secs(400 * 24 * 60 * 60);

#[derive(Clone, PartialEq)]
struct Cookie {
    name: String,
    value: String,
    path: String,
    expires: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Device {
    cookies: Mutex<Vec<Cookie>>,
}

pub(crate) fn store() -> &'static Arc<Device> {
    static DEVICE: OnceLock<Arc<Device>> = OnceLock::new();
    DEVICE.get_or_init(Arc::default)
}

impl Device {
    pub(crate) fn observe(&self, url: &Url, headers: &HeaderMap) {
        if !is_discord(url) {
            return;
        }
        let Ok(mut cookies) = self.cookies.lock() else {
            return;
        };
        let now = unix_now();
        cookies.retain(|cookie| cookie.expires.is_none_or(|at| at > now));

        for header in headers.get_all(SET_COOKIE) {
            let Ok(raw) = header.to_str() else {
                continue;
            };
            let Some(parsed) = parse_set_cookie(raw, url.path(), now) else {
                continue;
            };
            let previous = cookies
                .iter()
                .position(|kept| kept.name == parsed.name && kept.path == parsed.path);
            if parsed.delete || parsed.expires.is_some_and(|at| at <= now) {
                if let Some(at) = previous {
                    cookies.remove(at);
                }
                continue;
            }
            let entry = Cookie {
                name: parsed.name,
                value: parsed.value,
                path: parsed.path,
                expires: parsed.expires,
            };
            if !valid(&entry) {
                continue;
            }
            if let Some(kept) = previous
                .and_then(|at| cookies.get_mut(at))
                .filter(|kept| kept.value == entry.value)
            {
                *kept = entry;
                continue;
            }
            if let Some(at) = previous {
                cookies.remove(at);
            } else if cookies.len() >= MAX_COOKIES {
                let oldest = cookies
                    .iter()
                    .position(|kept| kept.expires.is_none())
                    .unwrap_or(0);
                cookies.remove(oldest);
            }
            cookies.push(entry);
        }
    }

    pub(crate) fn apply(&self, url: &Url, headers: &mut HeaderMap) {
        if !is_discord(url) || headers.contains_key(COOKIE) {
            return;
        }
        let Ok(cookies) = self.cookies.lock() else {
            return;
        };
        let now = unix_now();
        let path = url.path();
        let mut matching = cookies
            .iter()
            .filter(|cookie| cookie.expires.is_none_or(|at| at > now))
            .filter(|cookie| path_matches(path, &cookie.path))
            .collect::<Vec<_>>();
        matching.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
        let joined = matching
            .into_iter()
            .map(|cookie| format!("{}={}", cookie.name, cookie.value))
            .collect::<Vec<_>>()
            .join("; ");
        if !joined.is_empty()
            && let Ok(mut value) = HeaderValue::from_str(&joined)
        {
            value.set_sensitive(true);
            headers.insert(COOKIE, value);
        }
    }
}

struct ParsedCookie {
    name: String,
    value: String,
    path: String,
    expires: Option<u64>,
    delete: bool,
}

fn parse_set_cookie(raw: &str, request_path: &str, now: u64) -> Option<ParsedCookie> {
    let mut parts = raw.split(';');
    let pair = parts.next()?.trim();
    let (name, value) = pair.split_once('=')?;
    let name = name.trim();
    let value = value.trim();
    if name.is_empty() {
        return None;
    }

    let mut path: Option<String> = None;
    let mut max_age: Option<i64> = None;
    let mut expires: Option<u64> = None;
    for attr in parts {
        let attr = attr.trim();
        let (key, attr_val) = match attr.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim())),
            None => (attr, None),
        };
        if key.eq_ignore_ascii_case("domain")
            && let Some(domain) = attr_val
        {
            let domain = domain.trim_start_matches('.');
            if !domain.eq_ignore_ascii_case(HOST) {
                return None;
            }
        } else if key.eq_ignore_ascii_case("path")
            && let Some(p) = attr_val
            && p.starts_with('/')
        {
            path = Some(p.to_owned());
        } else if key.eq_ignore_ascii_case("max-age")
            && let Some(secs) = attr_val.and_then(|v| v.parse::<i64>().ok())
        {
            max_age = Some(secs);
        } else if key.eq_ignore_ascii_case("expires")
            && let Some(raw_date) = attr_val
            && let Ok(parsed) = DateTime::parse_from_rfc2822(raw_date)
        {
            let ts = parsed.timestamp().max(0) as u64;
            expires = Some(ts.min(now.saturating_add(MAX_LIFETIME.as_secs())));
        }
    }

    let (resolved_expires, delete) = match max_age {
        Some(secs) if secs <= 0 => (Some(0), true),
        Some(secs) => (
            Some(now.saturating_add((secs as u64).min(MAX_LIFETIME.as_secs()))),
            false,
        ),
        None => (expires, false),
    };

    Some(ParsedCookie {
        name: name.to_owned(),
        value: value.to_owned(),
        path: path.unwrap_or_else(|| default_path(request_path).to_owned()),
        expires: resolved_expires,
        delete,
    })
}

fn is_discord(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(HOST))
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie
        || (request.starts_with(cookie)
            && (cookie.ends_with('/') || request[cookie.len()..].starts_with('/')))
}

fn default_path(request: &str) -> &str {
    match request.rfind('/') {
        Some(end) if end > 0 && request.starts_with('/') => &request[..end],
        _ => "/",
    }
}

fn valid(cookie: &Cookie) -> bool {
    let token = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b';' | b',' | b'"' | b'\\'))
    };
    let value = cookie
        .value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(&cookie.value);
    !cookie.name.is_empty()
        && cookie.name.len() + cookie.value.len() <= MAX_COOKIE_BYTES
        && !cookie.name.contains('=')
        && token(&cookie.name)
        && token(value)
        && cookie.path.len() <= 256
        && cookie.path.starts_with('/')
        && token(&cookie.path)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_keep_scope_order_and_deletion() {
        let device = Device::default();
        let url = Url::parse("https://discord.com/api/v9/auth/login").unwrap();
        let mut resp_headers = HeaderMap::new();
        for raw in [
            "root=1; Path=/",
            "scoped=2",
            "quoted=\"v\"; Path=/",
            "foreign=3; Domain=example.com",
            "spaced=a b; Path=/",
        ] {
            resp_headers.append(SET_COOKIE, HeaderValue::from_str(raw).unwrap());
        }
        device.observe(&url, &resp_headers);

        let mut req_headers = HeaderMap::new();
        device.apply(
            &Url::parse("https://discord.com/api/v9/auth/mfa/totp").unwrap(),
            &mut req_headers,
        );
        assert_eq!(req_headers[COOKIE], "scoped=2; root=1; quoted=\"v\"");

        let mut other_headers = HeaderMap::new();
        device.apply(
            &Url::parse("https://cdn.discordapp.com/attachments/1").unwrap(),
            &mut other_headers,
        );
        assert!(!other_headers.contains_key(COOKIE));

        let mut delete_headers = HeaderMap::new();
        delete_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("quoted=\"\"; Path=/; Max-Age=0"),
        );
        delete_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("root=a b; Path=/; Max-Age=0"),
        );
        device.observe(&url, &delete_headers);

        let mut after = HeaderMap::new();
        device.apply(
            &Url::parse("https://discord.com/api/v9/auth/mfa/totp").unwrap(),
            &mut after,
        );
        assert_eq!(after[COOKIE], "scoped=2");
    }
}
