//! Voice notes in the chat: playback through the default output device and
//! microphone recording. Audio callbacks only touch the shared buffers with
//! `try_lock`; decoding and encoding run on the chat worker.

use super::*;
use std::sync::Arc;

use makepad_widgets::makepad_platform::permission::{Permission, PermissionStatus};

use crate::voice::{self, Playback, Recording, SharedPlayback, SharedRecording};

/// Progress refresh while a note plays or records.
/// A press this long records; a shorter one is a click. Telegram uses about the same.
const HOLD: f64 = 0.25;
const TICK: f64 = 0.25;

/// What to do once the device list arrives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Waiting {
    Play,
    Record,
    Round,
}

#[derive(Default)]
pub(super) struct VoiceUi {
    /// Makepad lists the audio devices only after the first audio command.
    listed: bool,
    waiting: Option<Waiting>,
    outputs: Vec<AudioDeviceId>,
    inputs: Vec<AudioDeviceId>,
    output_installed: bool,
    input_installed: bool,
    output_open: bool,
    playback: SharedPlayback,
    /// Message whose samples are loaded into `playback`.
    current: Option<EntityId>,
    /// Message whose file is downloading.
    loading: Option<EntityId>,
    recording: SharedRecording,
    /// Chat a running recording belongs to.
    record_channel: Option<EntityId>,
    /// Account the recording was made with.
    record_owner: Option<EntityId>,
    /// The unsent recording waits while its chat cannot take it (another chat, a search).
    away: bool,
    /// The record button is held down.
    pub(super) pressed: bool,
    /// Runs from the press: a shorter one is a click that swaps voice and round.
    hold: Timer,
    /// The button records rounds instead of voice notes.
    round: bool,
    /// Recorded and waiting for «Отправить» or ×.
    review: bool,
    /// Microphone permission request in flight.
    permission: Option<i32>,
    timer: Timer,
}

/// What a voice row shows next to its waveform.
pub(super) struct VoiceRow {
    pub(super) playing: bool,
    pub(super) label: Option<String>,
    /// Played share of the note, 0..1.
    pub(super) progress: f32,
    /// Speed button text, only for the loaded note.
    pub(super) speed: Option<String>,
}

impl VoiceUi {
    /// A recording that belongs to what is on screen.
    pub(super) fn recording(&self) -> bool {
        self.holds_recording() && !self.away
    }

    /// Any recording, also one waiting in another chat.
    pub(super) fn holds_recording(&self) -> bool {
        self.record_channel.is_some()
    }

    /// A stopped recording that nobody has sent yet.
    pub(super) fn reviewing(&self) -> bool {
        self.recording() && self.review
    }

    pub(super) fn row(&self, id: &EntityId) -> VoiceRow {
        if self.loading.as_ref() == Some(id) {
            return VoiceRow {
                playing: false,
                label: Some("Загрузка…".into()),
                progress: 0.0,
                speed: None,
            };
        }
        if self.current.as_ref() != Some(id) {
            return VoiceRow {
                playing: false,
                label: None,
                progress: 0.0,
                speed: None,
            };
        }
        let Ok(state) = self.playback.lock() else {
            return VoiceRow {
                playing: false,
                label: None,
                progress: 0.0,
                speed: None,
            };
        };
        let rate = voice::RATE as usize;
        VoiceRow {
            playing: state.playing,
            progress: state.position as f32 / state.samples.len().max(1) as f32,
            speed: Some(format!("{}x", state.speed)),
            label: Some(format!(
                "{} / {}",
                voice::clock(state.position as usize / rate),
                voice::clock(state.samples.len() / rate)
            )),
        }
    }

    fn stop_playback(&mut self) {
        if let Ok(mut state) = self.playback.lock() {
            state.playing = false;
        }
    }

    pub(super) fn shutdown(&mut self, cx: &mut Cx) {
        // The audio callback owns another Arc even after the chat has gone away.
        *self.playback.lock().unwrap_or_else(|e| e.into_inner()) = Playback::default();
        if self.output_open {
            cx.use_audio_outputs(&[]);
        }
        if !self.timer.is_empty() {
            cx.stop_timer(self.timer);
        }
    }
}

impl App {
    pub(super) fn voice_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if !matches!(event, Event::Draw(_)) {
            self.sync_recording(cx);
        }
        match event {
            Event::AudioDevices(devices) => {
                for desc in &devices.descs {
                    log!("audio device: {desc}");
                }
                let voice = &mut self.chat.voice;
                voice.listed = true;
                voice.outputs = devices.default_output();
                voice.inputs = devices.default_input();
                if voice.output_open {
                    cx.use_audio_outputs(&voice.outputs);
                }
                // Not in review: the microphone is closed there and must stay closed.
                if voice.recording() && !voice.review {
                    cx.use_audio_inputs(&voice.inputs);
                }
                match voice.waiting.take() {
                    Some(Waiting::Play) => self.open_output(cx),
                    Some(Waiting::Record) => self.start_recording(cx),
                    Some(Waiting::Round) => self.start_round(cx),
                    None => {}
                }
                false
            }
            _ if self.chat.voice.hold.is_event(event).is_some() => {
                self.chat.voice.hold = Timer::default();
                if self.chat.voice.pressed {
                    self.begin_recording(cx);
                }
                true
            }
            Event::PermissionResult(result)
                if self.chat.voice.permission == Some(result.request_id) =>
            {
                self.chat.voice.permission = None;
                if result.status == PermissionStatus::Granted {
                    self.start_recording(cx);
                } else {
                    self.status(cx, "Нет доступа к микрофону");
                }
                true
            }
            Event::MouseDown(down)
                if down.button.is_primary()
                    && self.ui.window(cx, ids!(main_window)).window_id() == Some(down.window_id) =>
            {
                // Not consumed: the island and the list still see the press.
                self.seek_voice(cx, down.abs);
                false
            }
            _ if self.chat.voice.timer.is_event(event).is_some() => {
                self.voice_tick(cx);
                true
            }
            _ => false,
        }
    }

    /// Puts an unsent recording aside while its chat cannot take it and brings it back after.
    /// Another account erases it.
    fn sync_recording(&mut self, cx: &mut Cx) {
        let voice = &self.chat.voice;
        if !voice.review || !voice.holds_recording() {
            return;
        }
        let own = self.chat.snapshot.users.first().map(|user| &user.id);
        if self.chat.is_telegram() && own.is_some() && own != voice.record_owner.as_ref() {
            self.cancel_recording(cx);
            return;
        }
        let away = voice.record_channel != self.chat.channel || !self.can_compose_telegram();
        if away != voice.away {
            self.chat.voice.away = away;
            self.refresh_chat(cx);
        }
    }

    /// A press on the loaded note's waveform moves playback there; a paused
    /// note stays paused.
    fn seek_voice(&mut self, cx: &mut Cx, abs: DVec2) {
        let Some(current) = &self.chat.voice.current else {
            return;
        };
        let list = self.ui.portal_list(cx, ids!(chat));
        let Some((_, item)) = self
            .chat
            .rows
            .iter()
            .position(|row| &row.message.id == current)
            .and_then(|index| list.get_item(index))
        else {
            return;
        };
        let wave = item.widget(cx, ids!(voice_wave));
        let rect = wave.area().rect(cx);
        // The list clips its rows: a wave scrolled under the header is not hit.
        if !wave.visible() || !rect.contains(abs) || !list.area().rect(cx).contains(abs) {
            return;
        }
        if let Ok(mut state) = self.chat.voice.playback.lock() {
            state.position = seek_frame(abs.x, rect.pos.x, rect.size.x, state.samples.len());
        }
        list.redraw(cx);
    }

    /// Steps the loaded note through 1x, 1.5x and 2x.
    pub(super) fn cycle_voice_speed(&mut self, cx: &mut Cx) {
        if let Ok(mut state) = self.chat.voice.playback.lock() {
            state.speed = voice::next_speed(state.speed);
        }
        self.ui.portal_list(cx, ids!(chat)).redraw(cx);
    }

    /// Plays, pauses or downloads the voice note of a row.
    pub(super) fn toggle_voice(&mut self, cx: &mut Cx, row: &ChatMessage) {
        let id = &row.message.id;
        let voice = &mut self.chat.voice;
        // A repeated click while loading re-sends the request: the first answer
        // wins and a request dropped by a service switch cannot wedge the row.
        if voice.current.as_ref() == Some(id) {
            let playing = voice.playback.lock().map(|mut state| {
                if state.position as usize >= state.samples.len() {
                    state.position = 0.0;
                }
                state.playing = !state.playing;
                state.playing
            });
            if playing.unwrap_or(false) {
                self.open_output(cx);
            }
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
            return;
        }
        voice.stop_playback();
        voice.current = None;
        if !self
            .chat
            .send(Request::Voice(row.message.channel.clone(), id.clone()))
        {
            self.status(cx, "Не удалось поставить загрузку в очередь");
            return;
        }
        self.chat.voice.loading = Some(id.clone());
        self.ui.portal_list(cx, ids!(chat)).redraw(cx);
    }

    pub(super) fn voice_loaded(
        &mut self,
        cx: &mut Cx,
        id: EntityId,
        result: Result<Arc<[f32]>, String>,
    ) {
        if self.chat.voice.loading.as_ref() != Some(&id) {
            return;
        }
        self.chat.voice.loading = None;
        match result {
            Ok(samples) => {
                if let Ok(mut state) = self.chat.voice.playback.lock() {
                    // The chosen speed carries over to the next note, like Telegram.
                    *state = Playback {
                        samples,
                        position: 0.0,
                        playing: true,
                        speed: state.speed,
                    };
                }
                self.chat.voice.current = Some(id);
                self.open_output(cx);
            }
            Err(error) => self.status(cx, &format!("Не удалось открыть голосовое: {error}")),
        }
        self.ui.portal_list(cx, ids!(chat)).redraw(cx);
    }

    /// Asks Makepad for the device list without opening a device. Returns
    /// false, and remembers `then`, while the list is not there yet.
    pub(super) fn devices_ready(&mut self, cx: &mut Cx, then: Waiting) -> bool {
        let voice = &mut self.chat.voice;
        if voice.listed {
            return true;
        }
        if voice.waiting.is_none() {
            // An empty selection opens nothing but makes the HAL list the devices.
            cx.use_audio_inputs(&[]);
        }
        voice.waiting = Some(then);
        false
    }

    fn open_output(&mut self, cx: &mut Cx) {
        if !self.devices_ready(cx, Waiting::Play) {
            return;
        }
        let voice = &mut self.chat.voice;
        if voice.outputs.is_empty() {
            voice.stop_playback();
            self.status(cx, "Нет устройства вывода звука");
            return;
        }
        if !voice.output_installed {
            let playback = voice.playback.clone();
            cx.audio_output(0, move |info, buffer| {
                let frames = buffer.frame_count();
                voice::render(&playback, info.sample_rate, &mut buffer.data, frames);
            });
            voice.output_installed = true;
        }
        if !voice.output_open {
            cx.use_audio_outputs(&voice.outputs);
            voice.output_open = true;
        }
        self.start_voice_timer(cx);
    }

    fn start_voice_timer(&mut self, cx: &mut Cx) {
        if self.chat.voice.timer.is_empty() {
            self.chat.voice.timer = cx.start_interval(TICK);
        }
    }

    fn voice_tick(&mut self, cx: &mut Cx) {
        let playing = self
            .chat
            .voice
            .playback
            .lock()
            .is_ok_and(|state| state.playing);
        if self.chat.voice.current.is_some() {
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
        }
        if !playing && self.chat.voice.output_open {
            cx.use_audio_outputs(&[]);
            self.chat.voice.output_open = false;
        }
        if let Some(channel) = self.chat.voice.record_channel.as_ref().filter(|_| !self.chat.voice.review) {
            if self.chat.channel.as_ref() != Some(channel) || !self.can_compose_telegram() {
                self.cancel_recording(cx);
            } else {
                let full = self
                    .chat
                    .voice
                    .recording
                    .lock()
                    .is_ok_and(|state| !state.active);
                if full {
                    // The recorder stops itself at the length limit.
                    self.hold_recording(cx);
                } else {
                    self.show_recording(cx);
                }
            }
        }
        if !playing && !self.chat.voice.recording() {
            cx.stop_timer(self.chat.voice.timer);
            self.chat.voice.timer = Timer::default();
        }
    }

    pub(super) fn voice_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        self.sync_recording(cx);
        let record = self.ui.button(cx, ids!(record_voice));
        if record.pressed(actions) {
            self.chat.voice.pressed = true;
            self.chat.voice.hold = cx.start_timeout(HOLD);
            return true;
        }
        if self.chat.voice.pressed && (record.clicked(actions) || record.released(actions)) {
            self.release_record(cx);
            return true;
        }
        if self.chat.voice.reviewing() && self.ui.button(cx, ids!(send)).clicked(actions) {
            let channel = self.chat.voice.record_channel.clone();
            // Checked before the recording is taken, so a refusal keeps it.
            if channel.is_some_and(|channel| !self.legend_asleep(cx, &channel)) {
                self.finish_recording(cx);
                self.refresh_chat(cx);
            }
            return true;
        }
        if self.ui.button(cx, ids!(record_cancel)).clicked(actions) {
            self.cancel_recording(cx);
            self.refresh_chat(cx);
            return true;
        }
        false
    }

    /// The button came up: a click swaps voice and round, a hold ends the recording. Nothing
    /// is sent here.
    fn release_record(&mut self, cx: &mut Cx) {
        let voice = &mut self.chat.voice;
        voice.pressed = false;
        if !voice.hold.is_empty() {
            cx.stop_timer(voice.hold);
            voice.hold = Timer::default();
            if super::camera::ROUNDS_SUPPORTED {
                voice.round = !voice.round;
                let hint = if voice.round { "Удерживайте, чтобы записать кружок" } else { "Удерживайте, чтобы записать голосовое" };
                self.status(cx, hint);
            }
            self.show_recording(cx);
        } else if self.chat.voice.recording() {
            self.hold_recording(cx);
        }
    }

    /// Stops the microphone and the camera and keeps what they recorded.
    pub(super) fn hold_recording(&mut self, cx: &mut Cx) {
        self.chat.voice.review = true;
        if let Ok(mut state) = self.chat.voice.recording.lock() {
            state.active = false;
        }
        cx.use_audio_inputs(&[]);
        self.pause_camera(cx);
        self.refresh_chat(cx);
    }

    /// The button is held long enough: asks for the microphone and starts recording.
    fn begin_recording(&mut self, cx: &mut Cx) {
        if let Some(channel) = &self.chat.voice.record_channel {
            let chat = self.chat.snapshot.channels.iter().find(|chat| &chat.id == channel);
            if let Some(chat) = chat.filter(|chat| self.chat.can_write(chat)) {
                let hint = format!("В чате «{}» есть неотправленная запись: отправьте или удалите её", chat.name);
                self.status(cx, &hint);
                return;
            }
            // Its chat is gone or closed for writing: it could never be sent.
            self.cancel_recording(cx);
        }
        if self.chat.voice.round {
            self.begin_round(cx);
            return;
        }
        if self.chat.voice.permission.is_some() {
            return;
        }
        if cfg!(any(
            target_os = "android",
            target_os = "macos",
            target_os = "ios"
        )) {
            let request = cx.request_permission(Permission::AudioInput);
            if request != 0 {
                self.chat.voice.permission = Some(request);
                return;
            }
        }
        self.start_recording(cx);
    }

    fn start_recording(&mut self, cx: &mut Cx) {
        // The device list or a permission can arrive after the button came up.
        if !self.chat.voice.pressed {
            return;
        }
        if !self.devices_ready(cx, Waiting::Record) {
            self.status(cx, "Подключаю микрофон…");
            return;
        }
        if self.start_microphone(cx) {
            self.refresh_chat(cx);
        }
    }

    /// Opens the default microphone for the current chat once the device list is there.
    pub(super) fn start_microphone(&mut self, cx: &mut Cx) -> bool {
        if self.chat.quote.is_some() || self.chat.quote_source.is_some() {
            self.status(cx, "Для записи отмените цитату");
            return false;
        }
        let Some(channel) = self
            .chat
            .channel
            .clone()
            .filter(|_| self.can_compose_telegram())
        else {
            return false;
        };
        let voice = &mut self.chat.voice;
        if voice.inputs.is_empty() {
            self.status(
                cx,
                "Микрофон не найден: в Windows не выбрано устройство записи по умолчанию",
            );
            return false;
        }
        voice.stop_playback();
        if let Ok(mut state) = voice.recording.lock() {
            *state = Recording {
                active: true,
                rate: 0.0,
                samples: Vec::new(),
            };
        }
        if !voice.input_installed {
            let recording = voice.recording.clone();
            cx.audio_input(0, move |info, buffer| {
                let frames = buffer.frame_count();
                voice::capture(&recording, info.sample_rate, &buffer.data, frames);
            });
            voice.input_installed = true;
        }
        cx.use_audio_inputs(&voice.inputs);
        voice.record_channel = Some(channel);
        voice.record_owner = self.chat.snapshot.users.first().map(|user| user.id.clone());
        voice.review = false;
        voice.away = false;
        self.start_voice_timer(cx);
        true
    }

    fn stop_recording(&mut self, cx: &mut Cx) -> Option<(EntityId, Vec<f32>, f64)> {
        let channel = self.chat.voice.record_channel.take()?;
        self.chat.voice.away = false;
        cx.use_audio_inputs(&[]);
        let (samples, rate) = self.chat.voice.recording.lock().map_or_else(
            |_| (Vec::new(), 0.0),
            |mut state| {
                state.active = false;
                (std::mem::take(&mut state.samples), state.rate)
            },
        );
        self.show_recording(cx);
        Some((channel, samples, rate))
    }

    pub(crate) fn cancel_recording(&mut self, cx: &mut Cx) {
        self.stop_recording(cx);
        // Dropping the encoder cancels the round.
        self.stop_round(cx);
        self.refresh_chat(cx);
    }

    pub(super) fn finish_recording(&mut self, cx: &mut Cx) {
        let Some((channel, samples, rate)) = self.stop_recording(cx) else {
            return;
        };
        if let Some(encoder) = self.stop_round(cx) {
            self.send_round(cx, channel, encoder, samples, rate);
            self.show_recording(cx);
            return;
        }
        if rate <= 0.0 || (samples.len() as f64) < rate / 2.0 {
            self.status(cx, "Слишком короткое голосовое");
            return;
        }
        // Same check as text: the Persona's legend is asleep at this hour.
        if self.legend_asleep(cx, &channel) {
            return;
        }
        let Some(mut row) = self.outgoing_row(channel, unsent::VOICE_BODY) else {
            return;
        };
        row.voice_waveform = Some(voice::waveform(&samples));
        row.voice_duration = Some((samples.len() as f64 / rate).round() as u32);
        if !self
            .chat
            .send_recording(Request::SendVoice(row.clone(), samples, rate))
        {
            self.status(cx, "Очередь занята. Голосовое вернётся во вложения");
            return;
        }
        self.push_outgoing(cx, row);
    }

    /// A local row for a recording, replying to the message being answered.
    pub(super) fn outgoing_row(&self, channel: EntityId, body: &str) -> Option<ChatMessage> {
        let user = self.chat.snapshot.users.first()?;
        let time = unix_millis();
        let mut row: ChatMessage = UnifiedMessage {
            id: compose::local_message_id(&channel, time),
            channel,
            author: user.id.clone(),
            sent_at_unix_ms: time,
            body: body.into(),
            attachments: Vec::new(),
        }
        .into();
        if let Some(Compose::Reply(target)) = &self.chat.compose {
            row.reply_to = Some(target.clone());
            row.reply_preview = self
                .chat
                .rows
                .iter()
                .find(|item| &item.message.id == target)
                .map(|item| preview(&item.message.body));
        }
        Some(row)
    }

    /// Shows a queued recording at the bottom of the chat until the server confirms it.
    pub(super) fn push_outgoing(&mut self, cx: &mut Cx, row: ChatMessage) {
        if matches!(self.chat.compose, Some(Compose::Reply(_))) {
            self.cancel_compose(cx);
        }
        self.chat
            .pending
            .insert(row.message.id.clone(), row.clone());
        self.chat.rows.push(row);
        let list = self.ui.portal_list(cx, ids!(chat));
        list.set_tail_range(true);
        list.set_first_id_and_scroll(self.chat.rows.len() - 1, 0.0);
        self.ui.redraw(cx);
        self.leave_anchor(cx);
    }

    /// Swaps the text field for the recording indicator and back.
    pub(super) fn show_recording(&mut self, cx: &mut Cx) {
        let recording = self.chat.voice.recording();
        self.ui
            .text_input(cx, ids!(draft))
            .set_visible(cx, !recording);
        self.ui
            .button(cx, ids!(record_cancel))
            .set_visible(cx, self.chat.voice.reviewing());
        self.ui.view(cx, ids!(round_preview)).set_visible(cx, recording && self.chat.camera.active());
        let status = self.ui.label(cx, ids!(record_status));
        status.set_visible(cx, recording);
        if recording {
            let seconds = self.chat.voice.recording.lock().map_or(0, |state| {
                if state.rate > 0.0 {
                    (state.samples.len() as f64 / state.rate) as usize
                } else {
                    0
                }
            });
            let (what, seconds) = if self.chat.camera.active() {
                ("Кружок", self.round_seconds())
            } else {
                ("Запись", seconds)
            };
            let hint = if self.chat.voice.review { "не отправлено" } else { "отпустите, чтобы остановить" };
            status.set_text(cx, &format!("{what} {} · {hint}", voice::clock(seconds)));
        }
        let mut target = self.ui.widget(cx, ids!(record_voice));
        let color = if recording { vec4(1.0, 0.48, 0.48, 1.0) } else { crate::skin::color(0xb8c6d8, 0x4a5568, 0xe0e0e0, 0x000000, 0xb9d2f0, 0x2b4f7f) };
        if self.chat.voice.round {
            script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/video.svg"), color: #(color) } });
        } else {
            script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/mic.svg"), color: #(color) } });
        }
        self.ui.redraw(cx);
    }
}

#[cfg(test)]
#[test]
fn voice_row_shows_loading_then_progress_of_the_current_note() {
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    let mut voice = VoiceUi::default();
    assert!(voice.row(&id("a")).label.is_none());
    voice.loading = Some(id("a"));
    assert_eq!(voice.row(&id("a")).label.as_deref(), Some("Загрузка…"));
    voice.loading = None;
    voice.current = Some(id("a"));
    *voice.playback.lock().unwrap() = Playback {
        samples: vec![0.0; voice::RATE as usize * 65].into(),
        position: f64::from(voice::RATE) * 3.5,
        playing: true,
        speed: 1.5,
    };
    let row = voice.row(&id("a"));
    assert!(row.playing);
    assert_eq!(row.label.as_deref(), Some("0:03 / 1:05"));
    assert_eq!(row.speed.as_deref(), Some("1.5x"));
    assert!(voice.row(&id("b")).label.is_none());
    voice.stop_playback();
    assert!(!voice.row(&id("a")).playing);
}

/// The frame under `x` on a waveform starting at `left`, `width` wide.
fn seek_frame(x: f64, left: f64, width: f64, frames: usize) -> f64 {
    let share = if width > 0.0 { ((x - left) / width).clamp(0.0, 1.0) } else { 0.0 };
    (share * frames as f64).floor()
}

#[test]
fn a_press_on_the_waveform_maps_to_a_frame() {
    assert_eq!(seek_frame(150.0, 100.0, 200.0, 1000), 250.0);
    assert_eq!(seek_frame(50.0, 100.0, 200.0, 1000), 0.0);
    assert_eq!(seek_frame(400.0, 100.0, 200.0, 1000), 1000.0);
    assert_eq!(seek_frame(150.0, 100.0, 0.0, 1000), 0.0);
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn session_end_silences_the_old_callback_and_hides_private_overlays() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let playback = app.chat.voice.playback.clone();
    *playback.lock().unwrap() = Playback {
        samples: vec![0.5; 32].into(),
        playing: true,
        ..Playback::default()
    };
    let panels = [ids!(persona_menu), ids!(sleep_menu), ids!(modal), ids!(send_options), ids!(attach_options), ids!(schedule_menu), ids!(profile_layer)];
    let peer = EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: "1".into() };
    app.chat.modal = Some(super::overlays::Modal::Moderation { group: peer.clone(), author: peer.clone(), name: String::new() });
    app.chat.profile = Some(peer);
    for panel in panels {
        app.ui.view(&cx, panel).set_visible(&mut cx, true);
        assert!(app.ui.view(&cx, panel).visible());
    }

    app.end_session(&mut cx);

    let mut data = [1.0; 8];
    voice::render(&playback, f64::from(voice::RATE), &mut data, 8);
    assert_eq!(data, [0.0; 8]);
    assert!(playback.lock().unwrap().samples.is_empty());
    for panel in panels {
        assert!(!app.ui.view(&cx, panel).visible());
    }
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn an_unsent_recording_waits_for_its_own_chat_and_account() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let id = |remote: &str| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() };
    app.chat.service = Service::Telegram;
    app.chat.home = false;
    app.chat.snapshot.users.clear();
    app.chat.channel = Some(id("a"));
    let voice = &mut app.chat.voice;
    voice.record_channel = Some(id("a"));
    voice.review = true;
    voice.recording.lock().unwrap().samples = vec![0.1; 8];
    app.sync_recording(&mut cx);
    assert!(app.chat.voice.reviewing());

    app.chat.channel = Some(id("b"));
    app.sync_recording(&mut cx);
    app.voice_tick(&mut cx);
    assert!(!app.chat.voice.reviewing() && app.chat.voice.holds_recording());

    app.chat.channel = Some(id("a"));
    app.chat.query = "search".into();
    app.sync_recording(&mut cx);
    assert!(!app.chat.voice.reviewing());
    app.chat.query.clear();
    app.sync_recording(&mut cx);
    assert!(app.chat.voice.reviewing());
    assert_eq!(app.chat.voice.recording.lock().unwrap().samples.len(), 8);

    app.chat.voice.record_owner = Some(id("me"));
    app.chat.snapshot.users = vec![napas_core::model::UnifiedUser { id: id("other"), display_name: String::new(), avatar_url: None }];
    app.sync_recording(&mut cx);
    assert!(!app.chat.voice.holds_recording());
    assert!(app.chat.voice.recording.lock().unwrap().samples.is_empty());
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn microphone_waits_for_the_device_list_and_takes_the_default_input() {
    use makepad_widgets::makepad_platform::audio::{
        AudioDeviceDesc, AudioDeviceType, AudioDevicesEvent,
    };

    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    // Makepad sends no device list before the first audio command.
    assert!(!app.devices_ready(&mut cx, Waiting::Record));
    assert_eq!(app.chat.voice.waiting, Some(Waiting::Record));
    let device = |id: u64, device_type, is_default| AudioDeviceDesc {
        device_id: AudioDeviceId(LiveId(id)),
        device_type,
        is_default,
        has_failed: false,
        channel_count: 1,
        name: format!("device {id}"),
    };
    let devices = AudioDevicesEvent {
        descs: vec![
            device(1, AudioDeviceType::Loopback, true),
            device(2, AudioDeviceType::Input, false),
            device(3, AudioDeviceType::Input, true),
            device(4, AudioDeviceType::Output, true),
        ],
    };
    app.voice_event(&mut cx, &Event::AudioDevices(devices));
    let voice = &app.chat.voice;
    assert!(voice.listed);
    assert_eq!(voice.waiting, None);
    assert_eq!(voice.inputs, [AudioDeviceId(LiveId(3))]);
    assert_eq!(voice.outputs, [AudioDeviceId(LiveId(4))]);
    // No chat is open, so the waiting recording must not start.
    assert!(!voice.recording());
    assert!(app.devices_ready(&mut cx, Waiting::Record));
}
