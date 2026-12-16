//! The «Музыка» tab: Spotify sign-in, the playing track with its cover and
//! the controls. While something plays the island holds the track in the
//! window; with Prism in the background a new track shows on the desktop.

use std::sync::mpsc::SyncSender;

use prism_spotify::{Command, NowPlaying};

use crate::spotify_worker::{self, SpotifyRequest, SpotifyUpdate};

use super::island::island_avatar;
use super::*;

#[derive(Default)]
pub(super) struct Music {
    /// The tab is open (it is part of the home page: `chat.home` is set too).
    pub(super) open: bool,
    outgoing: Option<SyncSender<SpotifyRequest>>,
    incoming: ToUIReceiver<SpotifyUpdate>,
    /// None until the worker has looked for a saved sign-in.
    signed_in: Option<bool>,
    /// The browser shows Spotify's sign-in page.
    signing_in: bool,
    now: Option<NowPlaying>,
    cover: Option<(String, Option<Texture>)>,
    error: Option<String>,
}

impl Music {
    fn send(&self, request: SpotifyRequest) -> bool {
        self.outgoing.as_ref().is_some_and(|outgoing| outgoing.try_send(request).is_ok())
    }

    fn cover(&self) -> Option<Texture> {
        let url = self.now.as_ref()?.cover.as_ref()?;
        self.cover.as_ref().filter(|(cover, _)| cover == url)?.1.clone()
    }

    fn playing(&self) -> bool {
        self.signed_in == Some(true) && self.now.is_some()
    }
}

impl App {
    pub(super) fn start_music(&mut self, cx: &mut Cx) {
        let sender = self.chat.music.incoming.sender();
        self.chat.music.outgoing = Some(spotify_worker::start(sender));
        self.refresh_music(cx);
    }

    pub(super) fn show_music(&mut self, cx: &mut Cx) {
        self.show_home(cx, true);
        self.chat.music.open = true;
        self.refresh_screen(cx);
        self.refresh_music(cx);
        self.sync_music_island(cx);
    }

    pub(super) fn drain_music(&mut self, cx: &mut Cx) {
        let mut changed = false;
        while let Ok(update) = self.chat.music.incoming.try_recv() {
            changed = true;
            let music = &mut self.chat.music;
            match update {
                SpotifyUpdate::SignedIn(on) => {
                    music.signed_in = Some(on);
                    music.signing_in = false;
                    if on {
                        music.error = None;
                    } else {
                        music.now = None;
                    }
                }
                SpotifyUpdate::Open(url) => open_link(cx, &url),
                SpotifyUpdate::Playing(now) => {
                    let new_track = now.as_ref().map(|now| (&now.track, &now.artist))
                        != music.now.as_ref().map(|now| (&now.track, &now.artist));
                    music.now = now;
                    music.error = None;
                    // On the desktop a new track shows for a while.
                    if new_track && self.chat.island.background && self.chat.island.chat.is_none() {
                        self.show_track_island(cx);
                    }
                }
                SpotifyUpdate::Cover(url, image) => {
                    let texture = image.map(|image| image.into_new_texture(cx));
                    music.cover = Some((url, texture));
                    if self.chat.island.music {
                        self.show_track_island(cx);
                    }
                }
                SpotifyUpdate::Error(error) => {
                    music.signing_in = false;
                    music.error = Some(error);
                }
            }
        }
        if changed {
            self.refresh_music(cx);
            self.sync_music_island(cx);
        }
    }

    fn show_track_island(&mut self, cx: &mut Cx) {
        let Some(now) = self.chat.music.now.clone() else { return };
        let capsule = self.present_island(cx, &now.track, &now.artist, true);
        island_avatar(cx, &capsule, &now.track, self.chat.music.cover());
        self.refresh_music(cx);
    }

    /// In the window the island holds the track for as long as Spotify has
    /// one, outside the «Музыка» tab; a message takes its place for a while.
    pub(super) fn sync_music_island(&mut self, cx: &mut Cx) {
        if self.chat.island.background || self.chat.island.chat.is_some() {
            return;
        }
        let want = self.chat.music.playing() && !(self.chat.music.open && self.chat.home);
        if want {
            self.show_track_island(cx);
            // Stays until something else needs the island.
            self.drop_island_timer(cx);
        } else if self.chat.island.music && !self.chat.island.notice {
            self.hide_island(cx);
        }
    }

    /// The tab and the island's play/pause follow Spotify's state.
    fn refresh_music(&mut self, cx: &mut Cx) {
        let music = &self.chat.music;
        let playing = music.now.as_ref().is_some_and(|now| now.playing);
        let status = match (music.signed_in, &music.now, &music.error) {
            (_, _, Some(error)) => error.as_str(),
            _ if music.signing_in => "Войдите в Spotify в открывшемся браузере",
            (None, _, _) => "Проверяю вход…",
            (Some(false), _, _) => "Выключено",
            (Some(true), None, _) => "Ничего не играет",
            (Some(true), Some(_), _) if playing => "Играет",
            (Some(true), Some(_), _) => "Пауза",
        };
        let (track, artist) = music
            .now
            .as_ref()
            .filter(|_| music.playing())
            .map(|now| (now.track.clone(), now.artist.clone()))
            .unwrap_or_else(|| ("Ничего не играет".into(), String::new()));
        let on = music.signed_in == Some(true) || music.signing_in;
        let has_track = music.playing();
        let cover = music.cover();
        self.ui.label(cx, ids!(spotify_status)).set_text(cx, status);
        self.ui.label(cx, ids!(music_track)).set_text(cx, &track);
        self.ui.label(cx, ids!(music_artist)).set_text(cx, &artist);
        self.ui.view(cx, ids!(music_controls)).set_visible(cx, has_track);
        let tab_cover = self.ui.widget(cx, ids!(music_cover));
        tab_cover.set_visible(cx, has_track);
        if has_track {
            let initial: String = track.chars().next().map_or("?".into(), |ch| ch.to_uppercase().collect());
            tab_cover.label(cx, ids!(avatar)).set_text(cx, &initial);
            super::rows::bind_avatar_photo(cx, &tab_cover, cover);
        }
        for place in [ids!(music_controls), ids!(island), ids!(island_notice)] {
            let place = self.ui.widget(cx, place);
            place.widget(cx, ids!(music_play)).set_visible(cx, !playing);
            place.widget(cx, ids!(music_pause)).set_visible(cx, playing);
        }
        let toggle = self.ui.check_box(cx, ids!(spotify_enabled));
        if toggle.active(cx) != on {
            toggle.set_active(cx, on, Animate::No);
        }
        toggle.set_text(if on { "Вкл" } else { "Выкл" });
        self.ui.redraw(cx);
    }

    pub(super) fn music_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(music_service)).clicked(actions) {
            self.show_music(cx);
            return true;
        }
        if let Some(on) = self.ui.check_box(cx, ids!(spotify_enabled)).changed(actions) {
            let music = &mut self.chat.music;
            music.error = None;
            let request = if on { SpotifyRequest::Login } else { SpotifyRequest::Logout };
            if music.send(request) {
                music.signing_in = on;
                if !on {
                    music.now = None;
                }
            } else {
                music.error = Some("Spotify занят, попробуйте ещё раз".into());
            }
            self.refresh_music(cx);
            self.sync_music_island(cx);
            return true;
        }
        let mut places = vec![self.ui.widget(cx, ids!(music_controls))];
        // A drag that ends on a button is not a press.
        if self.chat.island.music && !self.chat.island.dragged {
            places.extend([self.ui.widget(cx, ids!(island)), self.ui.widget(cx, ids!(island_notice))]);
        }
        let command = [
            (ids!(music_prev), Command::Previous),
            (ids!(music_play), Command::Play),
            (ids!(music_pause), Command::Pause),
            (ids!(music_next), Command::Next),
        ]
        .into_iter()
        .find(|(button, _)| places.iter().any(|place| place.button(cx, *button).clicked(actions)))
        .map(|(_, command)| command);
        let Some(command) = command else { return false };
        if !self.chat.music.send(SpotifyRequest::Command(command)) {
            return true;
        }
        // Play and pause answer at once; the next poll confirms them.
        if let Some(now) = &mut self.chat.music.now {
            match command {
                Command::Play => now.playing = true,
                Command::Pause => now.playing = false,
                Command::Previous | Command::Next => {}
            }
        }
        self.refresh_music(cx);
        if self.chat.island.notice {
            self.keep_island(cx);
        }
        true
    }
}
