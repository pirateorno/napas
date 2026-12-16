//! The «Музыка» tab: Spotify on or off, the playing track and its controls.
//! A new track also shows on the Floating Island, with the same controls.

use crate::spotify::{self, Command, State};

use super::island::island_avatar;
use super::*;

/// How often Spotify's window title is read.
const POLL_EVERY: f64 = 1.0;

#[derive(Default)]
pub(super) struct Music {
    /// The tab is open (it is part of the home page: `chat.home` is set too).
    pub(super) open: bool,
    pub(super) spotify: bool,
    timer: Timer,
    state: Option<State>,
    /// The last track played, still shown while Spotify is paused.
    track: Option<(String, String)>,
}

impl App {
    /// Reads the saved switch at startup.
    pub(super) fn start_music(&mut self, cx: &mut Cx, profile: &std::path::Path) {
        self.chat.music.spotify = profile.join(SPOTIFY_FILE).exists();
        if self.chat.music.spotify {
            self.chat.music.timer = cx.start_interval(POLL_EVERY);
        }
    }

    pub(super) fn show_music(&mut self, cx: &mut Cx) {
        self.show_home(cx, true);
        self.chat.music.open = true;
        self.refresh_screen(cx);
        self.refresh_music(cx);
    }

    pub(super) fn music_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.chat.music.timer.is_event(event).is_none() {
            return false;
        }
        self.poll_spotify(cx);
        true
    }

    fn poll_spotify(&mut self, cx: &mut Cx) {
        let state = spotify::state();
        if self.chat.music.state.as_ref() == Some(&state) {
            return;
        }
        let first = self.chat.music.state.is_none();
        self.chat.music.state = Some(state.clone());
        if let State::Playing { artist, track } = state {
            let next = (track, artist);
            let changed = self.chat.music.track.as_ref() != Some(&next);
            self.chat.music.track = Some(next);
            // The tab already shows it; at startup a track that was playing is no news.
            if changed && !first && !(self.chat.music.open && self.chat.home && !self.chat.island.background) {
                self.show_track_island(cx);
            }
        }
        self.refresh_music(cx);
    }

    fn show_track_island(&mut self, cx: &mut Cx) {
        let Some((track, artist)) = self.chat.music.track.clone() else { return };
        let capsule = self.present_island(cx, &track, &artist, true);
        island_avatar(cx, &capsule, &track, None);
    }

    /// The tab and the island's play/pause follow Spotify's state.
    fn refresh_music(&mut self, cx: &mut Cx) {
        let music = &self.chat.music;
        let playing = matches!(music.state, Some(State::Playing { .. }));
        let running = music.spotify && !matches!(music.state, None | Some(State::Closed));
        let status = match (&music.state, music.spotify) {
            (_, false) => "Выключено",
            (None, true) => "Ищу Spotify…",
            (Some(State::Closed), true) => "Spotify не запущен",
            (Some(State::Paused), true) => "Пауза",
            (Some(State::Playing { .. }), true) => "Играет",
        };
        let (track, artist) = music
            .track
            .clone()
            .filter(|_| running)
            .unwrap_or_else(|| ("Ничего не играет".into(), String::new()));
        self.ui.label(cx, ids!(spotify_status)).set_text(cx, status);
        self.ui.label(cx, ids!(music_track)).set_text(cx, &track);
        self.ui.label(cx, ids!(music_artist)).set_text(cx, &artist);
        self.ui.view(cx, ids!(music_controls)).set_visible(cx, running);
        for capsule in [ids!(music_controls), ids!(island), ids!(island_notice)] {
            let capsule = self.ui.widget(cx, capsule);
            capsule.widget(cx, ids!(music_play)).set_visible(cx, !playing);
            capsule.widget(cx, ids!(music_pause)).set_visible(cx, playing);
        }
        let toggle = self.ui.check_box(cx, ids!(spotify_enabled));
        if toggle.active(cx) != self.chat.music.spotify {
            toggle.set_active(cx, self.chat.music.spotify, Animate::No);
        }
        toggle.set_text(if self.chat.music.spotify { "Вкл" } else { "Выкл" });
        self.ui.redraw(cx);
    }

    pub(super) fn music_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(music_service)).clicked(actions) {
            self.show_music(cx);
            return true;
        }
        if let Some(on) = self.ui.check_box(cx, ids!(spotify_enabled)).changed(actions) {
            if self.chat.send(Request::SetSpotify(on)) {
                self.chat.music.spotify = on;
                cx.stop_timer(self.chat.music.timer);
                self.chat.music.state = None;
                if on {
                    self.chat.music.timer = cx.start_interval(POLL_EVERY);
                    self.poll_spotify(cx);
                }
            }
            self.refresh_music(cx);
            return true;
        }
        let island = self.chat.island.music;
        let mut places = vec![self.ui.widget(cx, ids!(music_controls))];
        if island {
            places.extend([self.ui.widget(cx, ids!(island)), self.ui.widget(cx, ids!(island_notice))]);
        }
        let command = [
            (ids!(music_prev), Command::Previous),
            (ids!(music_play), Command::PlayPause),
            (ids!(music_pause), Command::PlayPause),
            (ids!(music_next), Command::Next),
        ]
        .into_iter()
        .find(|(button, _)| places.iter().any(|place| place.button(cx, *button).clicked(actions)))
        .map(|(_, command)| command);
        let Some(command) = command else { return false };
        spotify::send(command);
        if island {
            self.keep_island(cx);
        }
        true
    }
}

/// Present while Spotify is on; written by the worker (`Request::SetSpotify`).
pub(crate) const SPOTIFY_FILE: &str = "spotify";
