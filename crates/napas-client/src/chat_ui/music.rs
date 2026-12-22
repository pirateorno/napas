//! The «Музыка» tab: Spotify sign-in, the playing track with its cover and
//! the controls. While something plays the island holds the track in the
//! window; with Napas in the background a new track shows on the desktop.

use std::sync::mpsc::SyncSender;

use napas_spotify::{Command, NowPlaying};

use crate::spotify_worker::{self, SpotifyRequest, SpotifyUpdate};

use super::island::island_picture;
use super::*;

#[derive(Default)]
pub(super) struct Music {
    /// The tab is open (it is part of the home page: `chat.home` is set too).
    pub(super) open: bool,
    pub(super) outgoing: Option<SyncSender<SpotifyRequest>>,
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
    lyrics: Option<(String, String, napas_spotify::Lyrics)>,
    /// The Dynamic Island switch in the «Музыка» tab; on until the profile says otherwise.
    pub(super) island_off: bool,
    pub(super) lyrics_off: bool,
    /// A volume just set here: Spotify's own reply lags behind it a little.
    volume_set: Option<(u8, std::time::Instant)>,
    /// The volume bar under the mouse button.
    volume_drag: Option<WidgetRef>,
}

/// How long a volume set here wins over the one Spotify reports.
const VOLUME_HOLD: std::time::Duration = std::time::Duration::from_secs(3);
/// The bars are thin: a press this far above or below still hits them.
const BAR_SLACK: f64 = 8.0;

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

    fn volume(&self) -> Option<u8> {
        let set = self.volume_set.filter(|(_, at)| at.elapsed() < VOLUME_HOLD || self.volume_drag.is_some());
        set.map(|(volume, _)| volume).or(self.now.as_ref()?.volume)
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

#[derive(Clone, Copy, PartialEq)]
enum Bar {
    Seek,
    IslandVolume,
    Volume,
}

/// Where along the bar `x` falls, from 0 to 1.
fn bar_share(bar: &WidgetRef, cx: &mut Cx, x: f64) -> f64 {
    let rect = bar.area().rect(cx);
    if rect.size.x <= 0.0 { 0.0 } else { ((x - rect.pos.x) / rect.size.x).clamp(0.0, 1.0) }
}

fn clock(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl App {
    pub(super) fn start_music(&mut self, cx: &mut Cx) {
        let sender = self.chat.music.incoming.sender();
        // One Spotify for the whole app: Personas (and their proxies) do not apply to it, and a
        // Persona switch keeps it running. Only the vault lock stops it.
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
                SpotifyUpdate::Island(on) => {
                    music.island_off = !on;
                }
                SpotifyUpdate::LyricsOn(on) => {
                    music.lyrics_off = !on;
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
            // Only the island's own area: the chat list and the rest of the window stay cached.
            face.redraw(cx);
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
        self.ui.view(cx, ids!(home_music)).set_visible(cx, has_track);
        if has_track {
            self.ui.label(cx, ids!(home_track)).set_text(cx, &track);
            self.ui.label(cx, ids!(home_artist)).set_text(cx, &artist);
            let home_cover = self.ui.widget(cx, ids!(home_cover));
            super::rows::bind_avatar_photo(cx, &home_cover, cover.clone());
            let initial: String = track.chars().next().map_or("?".into(), |ch| ch.to_uppercase().collect());
            tab_cover.label(cx, ids!(avatar)).set_text(cx, &initial);
            home_cover.label(cx, ids!(avatar)).set_text(cx, &initial);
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
        for place in [ids!(music_controls), ids!(home_controls), ids!(island), ids!(island_notice)] {
            let place = self.ui.widget(cx, place);
            place.widget(cx, ids!(music_play)).set_visible(cx, !playing);
            place.widget(cx, ids!(music_pause)).set_visible(cx, playing);
        }
        for (toggle, on) in [(ids!(spotify_enabled), on), (ids!(island_enabled), !music.island_off), (ids!(lyrics_enabled), !music.lyrics_off)] {
            let toggle = self.ui.check_box(cx, toggle);
            if toggle.active(cx) != on {
                toggle.set_active(cx, on, Animate::No);
            }
            toggle.set_text(if on { "Вкл" } else { "Выкл" });
        }
        self.show_volume(cx);
    }

    fn show_volume(&mut self, cx: &mut Cx) {
        let volume = self.chat.music.volume().filter(|_| self.chat.music.playing());
        let level = volume.map_or(0.0, |volume| f32::from(volume) / 100.0);
        self.ui.view(cx, ids!(music_volume_row)).set_visible(cx, volume.is_some());
        self.ui.view(cx, ids!(music_volume)).set_uniform(cx, live_id!(progress), &[level]);
        for face in self.island_faces(cx) {
            face.view(cx, ids!(island_volume_row)).set_visible(cx, volume.is_some());
            face.view(cx, ids!(island_volume)).set_uniform(cx, live_id!(progress), &[level]);
        }
        self.ui.redraw(cx);
    }

    /// Bars that take a press now: the track's position and the volume, on
    /// the island's card and in the «Музыка» tab, with their windows.
    fn music_bars(&self, cx: &mut Cx) -> Vec<(Option<WindowId>, WidgetRef, Bar)> {
        let main = self.ui.window(cx, ids!(main_window)).window_id();
        let desktop = self.ui.window(cx, ids!(island_window)).window_id();
        let mut bars = Vec::new();
        for (window, face) in [main, desktop].into_iter().zip(self.island_faces(cx)) {
            if face.visible() && face.widget(cx, ids!(island_card)).visible() {
                bars.push((window, face.widget(cx, ids!(island_progress)), Bar::Seek));
                bars.push((window, face.widget(cx, ids!(island_volume)), Bar::IslandVolume));
            }
        }
        if self.chat.music.open && self.chat.home {
            bars.push((main, self.ui.widget(cx, ids!(music_volume)), Bar::Volume));
        }
        bars
    }

    /// A press on a bar seeks the track or sets the volume; the volume
    /// follows a drag too. Returns whether the press hit the island's card.
    pub(super) fn music_bar_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        match event {
            Event::MouseDown(down) if down.button.is_primary() && self.chat.music.playing() => {
                let hit = self.music_bars(cx).into_iter().find(|(window, bar, _)| {
                    let rect = bar.area().rect(cx);
                    *window == Some(down.window_id)
                        && bar.visible()
                        && down.abs.x >= rect.pos.x
                        && down.abs.x <= rect.pos.x + rect.size.x
                        && (down.abs.y - (rect.pos.y + rect.size.y * 0.5)).abs() <= rect.size.y * 0.5 + BAR_SLACK
                });
                let Some((_, bar, kind)) = hit else { return false };
                let share = bar_share(&bar, cx, down.abs.x);
                if kind != Bar::Seek {
                    self.chat.music.volume_drag = Some(bar);
                    self.drag_volume(cx, share);
                } else if let Some(now) = &mut self.chat.music.now {
                    let ms = (share * f64::from(now.duration_ms)) as u32;
                    now.progress_ms = ms;
                    self.chat.music.at = Some(std::time::Instant::now());
                    self.chat.music.send(SpotifyRequest::Command(Command::Seek(ms)));
                    self.tick_music_island(cx);
                }
                kind != Bar::Volume
            }
            Event::MouseMove(moved) => {
                if let Some(bar) = self.chat.music.volume_drag.clone() {
                    let share = bar_share(&bar, cx, moved.abs.x);
                    self.drag_volume(cx, share);
                }
                false
            }
            Event::MouseUp(_) => {
                if self.chat.music.volume_drag.take().is_some()
                    && let Some((volume, _)) = self.chat.music.volume_set
                {
                    self.chat.music.volume_set = Some((volume, std::time::Instant::now()));
                    self.chat.music.send(SpotifyRequest::Command(Command::Volume(volume)));
                }
                false
            }
            _ => false,
        }
    }

    fn drag_volume(&mut self, cx: &mut Cx, share: f64) {
        self.chat.music.volume_set = Some(((share * 100.0).round() as u8, std::time::Instant::now()));
        self.show_volume(cx);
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
        if let Some(on) = self.ui.check_box(cx, ids!(lyrics_enabled)).changed(actions) {
            let music = &mut self.chat.music;
            music.lyrics_off = !on;
            if !on {
                music.lyrics = None;
            }
            music.send(SpotifyRequest::Lyrics(on));
            self.refresh_music(cx);
            return true;
        }
        if let Some(on) = self.ui.check_box(cx, ids!(island_enabled)).changed(actions) {
            self.chat.music.island_off = !on;
            self.chat.music.send(SpotifyRequest::Island(on));
            self.refresh_music(cx);
            self.update_island(cx);
            return true;
        }
        let [window, desktop] = self.island_faces(cx);
        let places = [self.ui.widget(cx, ids!(music_controls)), self.ui.widget(cx, ids!(home_controls)), window, desktop];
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
                Command::Previous | Command::Next | Command::Seek(_) | Command::Volume(_) => {}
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
