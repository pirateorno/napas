//! The «Музыка» tab: Spotify sign-in, the playing track with its cover and
//! the controls. While something plays the island holds the track in the
//! window; with Prism in the background a new track shows on the desktop.

use std::sync::mpsc::SyncSender;

use prism_spotify::{Command, NowPlaying};

use crate::spotify_worker::{self, SpotifyRequest, SpotifyUpdate};

use super::island::island_picture;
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
    /// When `now` came: the position moves on from there while it plays.
    at: Option<std::time::Instant>,
    /// Timed lyrics of this track and artist; empty when there are none.
    lyrics: Option<(String, String, prism_spotify::Lyrics)>,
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

    /// Where the track is now, in milliseconds.
    fn position(&self) -> u32 {
        let Some(now) = &self.now else { return 0 };
        let since = self.at.filter(|_| now.playing).map_or(0, |at| at.elapsed().as_millis() as u32);
        now.progress_ms.saturating_add(since).min(now.duration_ms.max(now.progress_ms))
    }

    /// The lyrics line sung at this moment, if the track has timed lyrics.
    fn lyric(&self) -> &str {
        let (Some(now), Some((track, artist, lines))) = (&self.now, &self.lyrics) else { return "" };
        if (track, artist) != (&now.track, &now.artist) {
            return "";
        }
        lyric_at(lines, self.position())
    }
}

/// The last line that has started by `position`.
fn lyric_at(lines: &[(u32, String)], position: u32) -> &str {
    let index = lines.partition_point(|(at, _)| *at <= position);
    index.checked_sub(1).map_or("", |index| lines[index].1.as_str())
}

fn clock(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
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
        self.update_island(cx);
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
                    music.now = now;
                    music.at = Some(std::time::Instant::now());
                    music.error = None;
                }
                SpotifyUpdate::Cover(url, image) => {
                    let texture = image.map(|image| image.into_new_texture(cx));
                    music.cover = Some((url, texture));
                }
                SpotifyUpdate::Lyrics(track, artist, lines) => {
                    music.lyrics = Some((track, artist, lines.unwrap_or_default()));
                }
                SpotifyUpdate::Error(error) => {
                    music.signing_in = false;
                    music.error = Some(error);
                }
            }
        }
        if changed {
            self.refresh_music(cx);
            self.update_island(cx);
        }
    }

    /// The island holds the track while Spotify has one; in the window not
    /// over the «Музыка» tab, which shows it already.
    pub(super) fn music_on_island(&self, background: bool) -> bool {
        self.chat.music.playing() && (background || !(self.chat.music.open && self.chat.home))
    }

    /// The equalizer, the time and the lyrics line, a few times a second.
    pub(super) fn tick_music_island(&mut self, cx: &mut Cx) {
        let music = &self.chat.music;
        let Some(now) = &music.now else { return };
        let position = music.position();
        let progress = if now.duration_ms == 0 { 0.0 } else { position as f32 / now.duration_ms as f32 };
        let phase = (unix_millis() % 600_000) as f32 / 1000.0 * 6.0;
        let elapsed = clock(position);
        let left = format!("-{}", clock(now.duration_ms.saturating_sub(position)));
        let lyric = music.lyric().to_owned();
        for face in self.island_faces(cx) {
            for bars in [ids!(island_mini_bars), ids!(island_bars)] {
                face.view(cx, bars).set_uniform(cx, live_id!(phase), &[phase]);
            }
            face.view(cx, ids!(island_progress)).set_uniform(cx, live_id!(progress), &[progress]);
            face.label(cx, ids!(island_elapsed)).set_text(cx, &elapsed);
            face.label(cx, ids!(island_left)).set_text(cx, &left);
            face.label(cx, ids!(island_lyric)).set_text(cx, &lyric);
        }
        self.ui.redraw(cx);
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
            super::rows::bind_avatar_photo(cx, &tab_cover, cover.clone());
        }
        if let Some(now) = &music.now {
            let (track, artist, playing) = (now.track.clone(), now.artist.clone(), now.playing);
            for face in self.island_faces(cx) {
                face.label(cx, ids!(island_track)).set_text(cx, &track);
                face.label(cx, ids!(island_artist)).set_text(cx, &artist);
                for picture in [ids!(island_mini), ids!(island_cover)] {
                    island_picture(cx, &face.widget(cx, picture), &track, cover.clone());
                }
                for bars in [ids!(island_mini_bars), ids!(island_bars)] {
                    face.view(cx, bars).set_uniform(cx, live_id!(playing), &[if playing { 1.0 } else { 0.0 }]);
                }
            }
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
            self.update_island(cx);
            return true;
        }
        let [window, desktop] = self.island_faces(cx);
        let places = [self.ui.widget(cx, ids!(music_controls)), window, desktop];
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
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyric_line_follows_the_position() {
        let lines = vec![(1_000, "one".to_owned()), (4_000, "two".to_owned())];
        assert_eq!(lyric_at(&lines, 500), "");
        assert_eq!(lyric_at(&lines, 1_000), "one");
        assert_eq!(lyric_at(&lines, 9_000), "two");
        assert_eq!(clock(83_000), "1:23");
    }
}
