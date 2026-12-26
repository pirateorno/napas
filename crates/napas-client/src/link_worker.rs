//! Link inspector's network side: follows a link's redirects one hop at a time, without
//! downloading pages or running scripts, through the active Persona's proxy only.

use std::{thread, time::Duration};

use makepad_widgets::ToUISender;
use napas_core::links;

/// At most this many redirects; shorteners chain 2–4, more is a loop or a trap.
const MAX_HOPS: usize = 10;
const HOP_TIMEOUT: Duration = Duration::from_secs(8);
/// A common browser, so the chain matches what a click would see.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// One step of the chain: the URL asked and its HTTP status.
pub(crate) struct Hop {
    pub url: String,
    pub status: u16,
}

pub(crate) struct Unwound {
    pub link: String,
    pub result: Result<Vec<Hop>, String>,
}

/// Unwinds `link` on its own thread and sends the chain to the UI.
pub(crate) fn unwind(link: String, proxy: Option<String>, output: ToUISender<Unwound>) {
    let spawned = thread::Builder::new().name("napas-link-inspector".into()).spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("Не удалось запустить сеть: {error}"))
            .and_then(|runtime| runtime.block_on(chain(&link, proxy.as_deref())));
        let _ = output.send(Unwound { link, result });
    });
    if let Err(error) = spawned {
        eprintln!("link inspector: {error}");
    }
}

/// System DNS that drops local addresses; a name with only local ones fails to resolve.
struct PublicOnly;

impl wreq::dns::Resolve for PublicOnly {
    fn resolve(&self, name: wreq::dns::Name) -> wreq::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|addr| !links::local_ip(addr.ip()))
                .collect();
            if addrs.is_empty() {
                return Err(format!("{host} ведёт в локальную сеть: не открываю").into());
            }
            Ok(Box::new(addrs.into_iter()) as wreq::dns::Addrs)
        })
    }
}

/// A client that goes through the Persona's proxy when there is one, and never into the local network.
pub(crate) fn client(proxy: Option<&str>, user_agent: &'static str, timeout: Duration) -> Result<wreq::Client, String> {
    let mut builder = wreq::Client::builder()
        .redirect(wreq::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(user_agent);
    if let Some(proxy) = proxy {
        // socks5h: the proxy resolves names too, so not even DNS leaves past it.
        let proxy = proxy.replacen("socks5://", "socks5h://", 1);
        builder = builder.proxy(wreq::Proxy::all(proxy.as_str()).map_err(|error| format!("Прокси: {error}"))?);
    } else if !cfg!(test) {
        // Direct: the address actually connected to is checked, on every hop, so a public name
        // pointing at 127.0.0.1 or the LAN never gets a request.
        builder = builder.dns_resolver(PublicOnly);
    }
    builder.build().map_err(|error| format!("Сеть: {error}"))
}

async fn chain(link: &str, proxy: Option<&str>) -> Result<Vec<Hop>, String> {
    let client = client(proxy, USER_AGENT, HOP_TIMEOUT)?;
    let mut hops = Vec::new();
    let mut url = link.to_owned();
    for _ in 0..MAX_HOPS {
        // Outlived a lock: nothing goes on in the network then.
        if napas_core::vault::locked() {
            return Err("Сейф закрыт".into());
        }
        // Tests unwind against their own loopback server; `local_host` has its own test.
        if !cfg!(test) && links::local_host(&url) {
            return Err(format!("Ссылка ведёт в локальную сеть ({}): не открываю", links::host(&url).unwrap_or_default()));
        }
        // GET, like a click; the body is never read and the connection closes when dropped.
        let response = client.get(url.as_str()).send().await.map_err(|error| {
            let via = if proxy.is_some() { " через прокси персоны" } else { "" };
            format!("Не удалось открыть {}{via}: {error}", links::host(&url).unwrap_or_default())
        })?;
        let status = response.status().as_u16();
        let next = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .filter(|_| (300..400).contains(&status))
            .and_then(|location| links::redirect_target(&url, location));
        hops.push(Hop { url: url.clone(), status });
        match next {
            Some(next) => url = next,
            None => return Ok(hops),
        }
    }
    hops.push(Hop { url, status: 0 });
    Ok(hops)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    use super::chain;

    /// Answers `/a` with a redirect to `/b` and `/b` with 200, counting requests.
    fn server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let head = String::from_utf8_lossy(&request[..read]);
                let reply = if head.starts_with("GET /a ") {
                    "HTTP/1.1 302 Found\r\nLocation: /b?utm_source=x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (base, hits)
    }

    #[test]
    fn follows_redirects_and_never_bypasses_the_proxy() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (base, hits) = server();
        let hops = runtime.block_on(chain(&format!("{base}/a"), None)).unwrap();
        let steps: Vec<_> = hops.iter().map(|hop| (hop.status, hop.url.clone())).collect();
        assert_eq!(steps, vec![(302, format!("{base}/a")), (200, format!("{base}/b?utm_source=x"))]);

        // A dead proxy: an error, and the target is never contacted directly.
        let before = hits.load(std::sync::atomic::Ordering::SeqCst);
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("socks5://{}", dead.local_addr().unwrap());
        drop(dead);
        assert!(runtime.block_on(chain(&format!("{base}/a"), Some(&proxy))).is_err());
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), before);
    }
}
