//! Tiles for the map in the location form, from OpenStreetMap: through the active Persona's proxy
//! only, and from the disk when they were seen before. Lives while the form is open.
use std::{
    collections::{HashSet, VecDeque},
    io::Read,
    path::PathBuf,
    thread,
    time::Duration,
};

use makepad_widgets::{ToUISender, image_cache::ImageBuffer};
use napas_core::storage::MediaCache;
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinSet,
};

use crate::map_view::Tile;

/// Tests of the whole window must not reach the internet.
const SERVER: &str = if cfg!(test) { "http://127.0.0.1:9" } else { "https://tile.openstreetmap.org" };
/// The tile server blocks clients that do not name themselves or pose as a browser.
const USER_AGENT: &str = concat!("Napas/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(20);
/// It is run by volunteers: no more than this at once.
const AT_ONCE: usize = 2;
/// shortcut: a tile is asked for again only after it was pushed out; add an age if old maps get in the way.
const DISK_BUDGET: u64 = 64 * 1024 * 1024;
const MAX_TILE_BYTES: usize = 1024 * 1024;

pub(crate) type Loaded = Result<(Tile, ImageBuffer), String>;

/// Takes lists of wanted tiles, each instead of the one before. Dropping the sender stops everything.
pub(crate) fn start(folder: PathBuf, proxy: Option<String>, output: ToUISender<Loaded>) -> UnboundedSender<Vec<Tile>> {
    let (send, wanted) = unbounded_channel();
    // A debug build can be pointed at a local server: the stage has no internet.
    let server = std::env::var("NAPAS_MAP_URL").ok().filter(|_| cfg!(debug_assertions)).unwrap_or(SERVER.into());
    let spawned = thread::Builder::new().name("napas-map".into()).spawn(move || {
        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime.block_on(serve(&server, folder, proxy.as_deref(), wanted, |loaded| {
                let _ = output.send(loaded);
            })),
            Err(error) => {
                let _ = output.send(Err(error.to_string()));
            }
        }
    });
    if let Err(error) = spawned {
        eprintln!("map: {error}");
    }
    send
}

async fn serve(
    server: &str,
    folder: PathBuf,
    proxy: Option<&str>,
    mut wanted: UnboundedReceiver<Vec<Tile>>,
    output: impl Fn(Loaded),
) {
    let client = match crate::link_worker::client(proxy, USER_AGENT, TIMEOUT) {
        Ok(client) => client,
        Err(error) => return output(Err(error)),
    };
    // Without the cache the map still works, only slower.
    let mut cache = MediaCache::open(folder, DISK_BUDGET).ok();
    let mut queue = VecDeque::new();
    let mut loading = HashSet::new();
    let mut jobs = JoinSet::new();
    loop {
        while jobs.len() < AT_ONCE && let Some(tile) = queue.pop_front() {
            // Outlived a lock: nothing goes on in the network then.
            if napas_core::vault::locked() {
                return;
            }
            if loading.contains(&tile) {
                continue;
            }
            if let Some(picture) = cache.as_mut().and_then(|cache| cached(cache, tile)) {
                output(Ok((tile, picture)));
                continue;
            }
            loading.insert(tile);
            let url = format!("{server}/{}/{}/{}.png", tile.z, tile.x, tile.y);
            let request = client.get(url);
            jobs.spawn(async move { (tile, fetch(request).await) });
        }
        tokio::select! {
            tiles = wanted.recv() => match tiles {
                Some(tiles) => queue = tiles.into(),
                None => return,
            },
            Some(done) = jobs.join_next() => {
                let Ok((tile, result)) = done else { continue };
                loading.remove(&tile);
                match result.and_then(|bytes| Ok((decode(&bytes).ok_or("сервер прислал не картинку")?, bytes))) {
                    Ok((picture, bytes)) => {
                        if let Some(cache) = &mut cache {
                            let _ = cache.put(key(tile), &bytes);
                        }
                        output(Ok((tile, picture)));
                    }
                    Err(error) => {
                        // The rest would most likely fail too; the next move of the map asks again.
                        queue.clear();
                        output(Err(error));
                    }
                }
            }
        }
    }
}

fn key(tile: Tile) -> u128 {
    u128::from(tile.z) << 64 | u128::from(tile.x) << 32 | u128::from(tile.y)
}

fn cached(cache: &mut MediaCache, tile: Tile) -> Option<ImageBuffer> {
    let mut bytes = Vec::new();
    cache.get(key(tile)).ok()??.read_to_end(&mut bytes).ok()?;
    decode(&bytes)
}

async fn fetch(request: wreq::RequestBuilder) -> Result<Vec<u8>, String> {
    use futures_util::TryStreamExt;
    let reply = request.send().await.map_err(|error| error.to_string())?;
    if !reply.status().is_success() {
        return Err(format!("сервер ответил {}", reply.status().as_u16()));
    }
    let mut bytes = Vec::new();
    let mut stream = reply.bytes_stream();
    while let Some(chunk) = stream.try_next().await.map_err(|error| error.to_string())? {
        if bytes.len() + chunk.len() > MAX_TILE_BYTES {
            return Err("слишком большой ответ".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Option<ImageBuffer> {
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?.to_rgba8();
    let (width, height) = picture.dimensions();
    ImageBuffer::new(picture.as_raw(), width as usize, height as usize).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    const TILE: Tile = Tile { z: 3, x: 4, y: 2 };

    /// Serves one picture for any tile and keeps the heads of the requests.
    fn server() -> (String, Arc<Mutex<Vec<String>>>) {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let heads = Arc::new(Mutex::new(Vec::new()));
        let seen = heads.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                seen.lock().unwrap().push(String::from_utf8_lossy(&request[..read]).into_owned());
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&png));
            }
        });
        (base, heads)
    }

    /// Asks for one tile and returns the first answer.
    fn ask(server: &str, folder: &std::path::Path, proxy: Option<&str>) -> Loaded {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (send, wanted) = unbounded_channel();
        send.send(vec![TILE]).unwrap();
        let mut send = Some(send);
        let (answers, first) = std::sync::mpsc::channel();
        let stop = std::cell::RefCell::new(&mut send);
        runtime.block_on(serve(server, folder.into(), proxy, wanted, |loaded| {
            let _ = answers.send(loaded);
            stop.borrow_mut().take();
        }));
        first.recv().unwrap()
    }

    #[test]
    fn a_tile_is_loaded_once_and_never_past_the_proxy() {
        let folder = tempfile::tempdir().unwrap();
        let (base, heads) = server();
        // A dead proxy: an error, and the server is not asked directly.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("socks5://{}", dead.local_addr().unwrap());
        drop(dead);
        assert!(ask(&base, folder.path(), Some(&proxy)).is_err());
        assert!(heads.lock().unwrap().is_empty());

        assert_eq!(ask(&base, folder.path(), None).unwrap().0, TILE);
        {
            let heads = heads.lock().unwrap();
            assert!(heads[0].starts_with("GET /3/4/2.png "), "{}", heads[0]);
            assert!(heads[0].contains(USER_AGENT), "{}", heads[0]);
        }
        // From the disk the second time, so even with the server out of reach.
        assert!(ask(&base, folder.path(), Some(&proxy)).is_ok());
        assert_eq!(heads.lock().unwrap().len(), 1);
    }
}
