//! Spotify worker: its own thread with a Tokio runtime, so the network never
//! runs on the UI thread. Requests come through a bounded queue; updates go
//! back through `ToUISender`, which wakes the UI.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel},
    thread,
    time::Duration,
};

use makepad_widgets::{ToUISender, image_cache::ImageBuffer};
use napas_spotify::{Command, Lyrics, NowPlaying, Spotify, SpotifyError};

/// How often the playing track is asked while signed in.
const POLL: Duration = Duration::from_secs(1);
/// Cover side in pixels after decoding.
const COVER_SIDE: u32 = 160;

pub(crate) enum SpotifyRequest {
    Login,
    Logout,
    Command(Command),
    /// Turns the Dynamic Island on or off; kept in the profile.
    Island(bool),
}

pub(crate) enum SpotifyUpdate {
    /// Whether an account is signed in; the first one comes from the keyring.
    SignedIn(bool),
    /// The browser has to show Spotify's sign-in page.
    Open(String),
    Playing(Option<NowPlaying>),
    Cover(String, Option<ImageBuffer>),
    /// Timed lyrics for this track and artist; None when LRCLIB has none.
    Lyrics(String, String, Option<Lyrics>),
    Error(String),
    /// Whether the Dynamic Island is on, read from the profile at start.
    Island(bool),
}

pub(crate) fn start(output: ToUISender<SpotifyUpdate>) -> SyncSender<SpotifyRequest> {
    let (sender, requests) = sync_channel(8);
    let started = thread::Builder::new()
        .name("napas-spotify".into())
        .spawn(move || run(&requests, &output));
    if started.is_err() {
        // The sender stays usable; its requests just go nowhere.
        eprintln!("napas-spotify: worker thread not started");
    }
    sender
}

/// How a sign-in wait ended.
enum Stop {
    Done(Result<(), SpotifyError>),
    Cancelled,
    Closed,
}

fn run(requests: &Receiver<SpotifyRequest>, output: &ToUISender<SpotifyUpdate>) {
    let send = |update| {
        let _ = output.send(update);
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return send(SpotifyUpdate::Error(error.to_string())),
    };
    send(SpotifyUpdate::Island(!island_off().exists()));
    // Shared by every Persona: no Persona proxy applies to it.
    let mut spotify = match Spotify::with_proxy(None) {
        Ok(spotify) => spotify,
        Err(error) => {
            send(SpotifyUpdate::SignedIn(false));
            send(SpotifyUpdate::Error(error.to_string()));
            // Without Spotify the island switch still has to be kept.
            for request in requests {
                if let SpotifyRequest::Island(on) = request {
                    save_island(on);
                }
            }
            return;
        }
    };
    let mut signed_in = spotify.restore();
    send(SpotifyUpdate::SignedIn(signed_in));
    let mut last: Option<NowPlaying> = None;
    let mut cover: Option<String> = None;
    let mut lyrics_for: Option<(String, String)> = None;
    let mut last_error: Option<String> = None;
    // Set by a 429 (Retry-After) or a failure: the next poll waits this long instead.
    let mut backoff: Option<Duration> = None;
    loop {
        let request = if signed_in {
            // Nothing playing: the next change is rarely urgent, so poll less often.
            let wait = if let Some(wait) = backoff.take() {
                wait
            } else if last.as_ref().is_some_and(|now| now.playing) {
                POLL
            } else {
                POLL * 5
            };
            match requests.recv_timeout(wait) {
                Ok(request) => Some(request),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match requests.recv() {
                Ok(request) => Some(request),
                Err(_) => return,
            }
        };
        match request {
            Some(SpotifyRequest::Login) => {
                let opener = output.clone();
                let open = move |url: &str| {
                    let _ = opener.send(SpotifyUpdate::Open(url.into()));
                };
                // The browser may take minutes: keep reading the queue, so a logout cancels the
                // wait and a closed queue (session ended) stops the worker at once.
                let watch = async {
                    loop {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        match requests.try_recv() {
                            Ok(SpotifyRequest::Logout) => return Stop::Cancelled,
                            Ok(SpotifyRequest::Island(on)) => save_island(on),
                            Ok(_) | Err(TryRecvError::Empty) => {}
                            Err(TryRecvError::Disconnected) => return Stop::Closed,
                        }
                    }
                };
                let outcome = runtime.block_on(async {
                    tokio::select! {
                        result = spotify.login(open) => Stop::Done(result),
                        stop = watch => stop,
                    }
                });
                match outcome {
                    Stop::Done(Ok(())) => signed_in = true,
                    Stop::Done(Err(error)) => send(SpotifyUpdate::Error(error.to_string())),
                    Stop::Cancelled => {}
                    Stop::Closed => return,
                }
                send(SpotifyUpdate::SignedIn(signed_in));
            }
            Some(SpotifyRequest::Logout) => {
                if let Err(error) = spotify.logout() {
                    send(SpotifyUpdate::Error(format!("Вход Spotify не удалён из хранилища ОС: {error}")));
                }
                signed_in = false;
                send(SpotifyUpdate::SignedIn(false));
            }
            Some(SpotifyRequest::Command(command)) => {
                if let Err(error) = runtime.block_on(spotify.command(command)) {
                    send(SpotifyUpdate::Error(error.to_string()));
                }
            }
            Some(SpotifyRequest::Island(on)) => save_island(on),
            None => {}
        }
        if !signed_in {
            last = None;
            cover = None;
            continue;
        }
        match runtime.block_on(spotify.now_playing()) {
            Ok(now) => {
                last_error = None;
                let url = now.as_ref().and_then(|now| now.cover.clone());
                if let Some(url) = url.filter(|url| cover.as_ref() != Some(url)) {
                    let image = runtime
                        .block_on(spotify.cover(&url))
                        .ok()
                        .and_then(|bytes| crate::telegram_media::image_buffer(&bytes, COVER_SIDE));
                    send(SpotifyUpdate::Cover(url.clone(), image));
                    cover = Some(url);
                }
                if let Some(now) = now.as_ref() {
                    let key = (now.track.clone(), now.artist.clone());
                    if lyrics_for.as_ref() != Some(&key) {
                        // No lyrics is not an error worth showing: the line just stays empty.
                        let lines = runtime.block_on(spotify.lyrics(now)).ok().flatten();
                        send(SpotifyUpdate::Lyrics(key.0.clone(), key.1.clone(), lines));
                        lyrics_for = Some(key);
                    }
                }
                if now != last {
                    send(SpotifyUpdate::Playing(now.clone()));
                    last = now;
                }
            }
            Err(SpotifyError::NotSignedIn) => {
                signed_in = false;
                send(SpotifyUpdate::SignedIn(false));
            }
            Err(SpotifyError::RateLimited(wait)) => backoff = Some(wait),
            // Said once, not every second while the network is down.
            Err(error) => {
                backoff = Some(POLL * 10);
                let text = error.to_string();
                if last_error.as_ref() != Some(&text) {
                    send(SpotifyUpdate::Error(text.clone()));
                    last_error = Some(text);
                }
            }
        }
    }
}

/// The island is on unless this file exists.
fn island_off() -> std::path::PathBuf {
    crate::chat_worker::profile().join("island-off")
}

fn save_island(on: bool) {
    let path = island_off();
    let saved = if on {
        std::fs::remove_file(&path).or_else(|error| if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
    } else {
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, b""))
    };
    if let Err(error) = saved {
        eprintln!("napas-spotify: island switch not saved: {error}");
    }
}
