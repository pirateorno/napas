//! Spotify worker: its own thread with a Tokio runtime, so the network never
//! runs on the UI thread. Requests come through a bounded queue; updates go
//! back through `ToUISender`, which wakes the UI.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel},
    thread,
    time::{Duration, Instant},
};

use makepad_widgets::{ToUISender, image_cache::ImageBuffer};
use napas_spotify::{Command, Lyrics, NowPlaying, Spotify, SpotifyError};

/// How often the playing track is asked while signed in.
const POLL: Duration = Duration::from_secs(1);
/// Cover side in pixels after decoding.
const COVER_SIDE: u32 = 160;
/// A cover or lyrics lost to a network failure are asked for again after this long.
const RETRY: Duration = Duration::from_secs(30);

pub(crate) enum SpotifyRequest {
    Login,
    Logout,
    Command(Command),
    /// Turns the Dynamic Island on or off; kept in the profile.
    Island(bool),
    /// Turns LRCLIB lyrics on or off; off, no track data leaves for lrclib.net.
    Lyrics(bool),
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
    /// Whether lyrics are looked up (the saved switch).
    LyricsOn(bool),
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
    send(SpotifyUpdate::Island(!flag(ISLAND_OFF).exists()));
    let mut lyrics_on = !flag(LYRICS_OFF).exists();
    send(SpotifyUpdate::LyricsOn(lyrics_on));
    // Shared by every Persona: no Persona proxy applies to it, and its token sits at the root.
    napas_spotify::seal_tokens_at(crate::chat_worker::profile().join("spotify.token"));
    let mut spotify = match Spotify::with_proxy(None) {
        Ok(spotify) => spotify,
        Err(error) => {
            send(SpotifyUpdate::SignedIn(false));
            send(SpotifyUpdate::Error(error.to_string()));
            // Without Spotify the island switch still has to be kept.
            for request in requests {
                match request {
                    SpotifyRequest::Island(on) => save_flag(ISLAND_OFF, on),
                    SpotifyRequest::Lyrics(on) => save_flag(LYRICS_OFF, on),
                    _ => {}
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
    // What failed last, and when to ask for it again; another track does not wait.
    let mut cover_retry: Option<(String, Instant)> = None;
    let mut lyrics_retry: Option<((String, String), Instant)> = None;
    let mut last_error: Option<String> = None;
    // Set by a failure: the next poll waits this long instead.
    let mut backoff: Option<Duration> = None;
    // Set by a 429 (Retry-After): nothing is asked of the player before this moment.
    let mut hold: Option<Instant> = None;
    loop {
        let request = if signed_in {
            // Nothing playing: the next change is rarely urgent, so poll less often.
            let wait = if let Some(wait) = held(hold, Instant::now()) {
                wait
            } else if let Some(wait) = backoff.take() {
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
                let lyrics = std::cell::Cell::new(lyrics_on);
                // The browser may take minutes: keep reading the queue, so a logout cancels the
                // wait and a closed queue (session ended) stops the worker at once.
                let watch = async {
                    loop {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        if let Some(stop) = while_signing_in(requests, &lyrics, save_flag) {
                            return stop;
                        }
                    }
                };
                let outcome = runtime.block_on(async {
                    tokio::select! {
                        result = spotify.login(open) => Stop::Done(result),
                        stop = watch => stop,
                    }
                });
                lyrics_on = lyrics.get();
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
                let result = match held(hold, Instant::now()) {
                    Some(wait) => Err(SpotifyError::RateLimited(wait)),
                    None => runtime.block_on(spotify.command(command)),
                };
                if let Err(error) = result {
                    if let SpotifyError::RateLimited(wait) = &error {
                        hold = Some(Instant::now() + *wait);
                    }
                    send(SpotifyUpdate::Error(error.to_string()));
                }
            }
            Some(SpotifyRequest::Island(on)) => save_flag(ISLAND_OFF, on),
            Some(SpotifyRequest::Lyrics(on)) => {
                save_flag(LYRICS_OFF, on);
                lyrics_on = on;
                lyrics_for = None;
                lyrics_retry = None;
            }
            None => {}
        }
        if !signed_in {
            last = None;
            cover = None;
            continue;
        }
        if held(hold, Instant::now()).is_some() {
            continue;
        }
        match runtime.block_on(spotify.now_playing()) {
            Ok(now) => {
                last_error = None;
                // First, so a slow cover or lyrics server does not hold the new track back.
                if now != last {
                    send(SpotifyUpdate::Playing(now.clone()));
                    last = now.clone();
                }
                let url = now.as_ref().and_then(|now| now.cover.clone());
                if let Some(url) = url.filter(|url| cover.as_ref() != Some(url) && !waits(&cover_retry, url, Instant::now())) {
                    match runtime.block_on(spotify.cover(&url)) {
                        Ok(bytes) => {
                            let image = crate::telegram_media::image_buffer(&bytes, COVER_SIDE);
                            send(SpotifyUpdate::Cover(url.clone(), image));
                            cover = Some(url);
                        }
                        Err(_) => cover_retry = Some((url, Instant::now() + RETRY)),
                    }
                }
                if let Some(now) = now.as_ref().filter(|_| lyrics_on) {
                    let key = (now.track.clone(), now.artist.clone());
                    if lyrics_for.as_ref() != Some(&key) && !waits(&lyrics_retry, &key, Instant::now()) {
                        match runtime.block_on(spotify.lyrics(now)) {
                            Ok(lines) => {
                                send(SpotifyUpdate::Lyrics(key.0.clone(), key.1.clone(), lines));
                                lyrics_for = Some(key);
                            }
                            // Not worth showing: the line just stays empty until the next try.
                            Err(_) => lyrics_retry = Some((key, Instant::now() + RETRY)),
                        }
                    }
                }
            }
            Err(SpotifyError::NotSignedIn) => {
                signed_in = false;
                send(SpotifyUpdate::SignedIn(false));
            }
            Err(SpotifyError::RateLimited(wait)) => hold = Some(Instant::now() + wait),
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

/// One look at the queue while the browser is open; returns why the sign-in must stop.
fn while_signing_in(
    requests: &Receiver<SpotifyRequest>,
    lyrics: &std::cell::Cell<bool>,
    save: impl Fn(&str, bool),
) -> Option<Stop> {
    match requests.try_recv() {
        Ok(SpotifyRequest::Logout) => return Some(Stop::Cancelled),
        Ok(SpotifyRequest::Island(on)) => save(ISLAND_OFF, on),
        Ok(SpotifyRequest::Lyrics(on)) => {
            save(LYRICS_OFF, on);
            lyrics.set(on);
        }
        Ok(_) | Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => return Some(Stop::Closed),
    }
    None
}

#[cfg(test)]
#[test]
fn lyrics_turned_off_during_sign_in_stay_off() {
    let (send, requests) = sync_channel(4);
    let (lyrics, saved) = (std::cell::Cell::new(true), std::cell::RefCell::new(Vec::new()));
    let save = |name: &str, on: bool| saved.borrow_mut().push((name.to_owned(), on));
    send.send(SpotifyRequest::Lyrics(false)).unwrap();
    assert!(while_signing_in(&requests, &lyrics, save).is_none());
    assert!(!lyrics.get());
    assert_eq!(*saved.borrow(), [(LYRICS_OFF.to_owned(), false)]);
}

#[cfg(test)]
#[test]
fn a_logout_or_a_lock_stops_the_sign_in() {
    let (send, requests) = sync_channel(4);
    let lyrics = std::cell::Cell::new(true);
    assert!(while_signing_in(&requests, &lyrics, |_, _| ()).is_none());
    send.send(SpotifyRequest::Logout).unwrap();
    assert!(matches!(while_signing_in(&requests, &lyrics, |_, _| ()), Some(Stop::Cancelled)));
    drop(send);
    assert!(matches!(while_signing_in(&requests, &lyrics, |_, _| ()), Some(Stop::Closed)));
}

/// Whether `key` failed a moment ago and is not asked for yet.
fn waits<K: PartialEq>(retry: &Option<(K, Instant)>, key: &K, now: Instant) -> bool {
    retry.as_ref().is_some_and(|(failed, until)| failed == key && now < *until)
}

#[cfg(test)]
#[test]
fn a_failed_lookup_waits_but_another_track_does_not() {
    let now = Instant::now();
    let retry = Some(("a", now + RETRY));
    assert!(waits(&retry, &"a", now));
    assert!(!waits(&retry, &"a", now + RETRY));
    assert!(!waits(&retry, &"b", now));
    assert!(!waits(&None, &"a", now));
}

/// What is left of a Retry-After pause.
fn held(until: Option<Instant>, now: Instant) -> Option<Duration> {
    until.and_then(|until| until.checked_duration_since(now)).filter(|left| !left.is_zero())
}

#[cfg(test)]
#[test]
fn a_retry_after_pause_counts_down_and_ends() {
    let now = Instant::now();
    let until = Some(now + Duration::from_secs(60));
    assert_eq!(held(until, now + Duration::from_secs(1)), Some(Duration::from_secs(59)));
    assert_eq!(held(until, now + Duration::from_secs(60)), None);
    assert_eq!(held(None, now), None);
}

/// A feature is on unless its file exists in the profile root.
const ISLAND_OFF: &str = "island-off";
const LYRICS_OFF: &str = "lyrics-off";

fn flag(name: &str) -> std::path::PathBuf {
    crate::chat_worker::profile().join(name)
}

fn save_flag(name: &str, on: bool) {
    let path = flag(name);
    let saved = if on {
        std::fs::remove_file(&path).or_else(|error| if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
    } else {
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, b""))
    };
    if let Err(error) = saved {
        eprintln!("napas-spotify: switch {name} not saved: {error}");
    }
}
