//! Group / Persona switcher in the top bar and their management on the home page.
//! Switching stops the current Persona's workers (no RAM or sockets left) and starts the next
//! one's from its own folder.

use std::path::PathBuf;

use makepad_widgets::*;
use napas_core::personas::Registry;

use crate::{App, chat_worker};

// shortcut: the menus have fixed rows, 8 groups and 12 people per group are shown; make them PortalLists if more are needed.
const PERSONA_GROUP_ROWS: [&[LiveId]; 8] = [
    ids!(persona_group_0), ids!(persona_group_1), ids!(persona_group_2), ids!(persona_group_3),
    ids!(persona_group_4), ids!(persona_group_5), ids!(persona_group_6), ids!(persona_group_7),
];
const PERSONA_PEOPLE_ROWS: [&[LiveId]; 12] = [
    ids!(persona_person_0), ids!(persona_person_1), ids!(persona_person_2), ids!(persona_person_3),
    ids!(persona_person_4), ids!(persona_person_5), ids!(persona_person_6), ids!(persona_person_7),
    ids!(persona_person_8), ids!(persona_person_9), ids!(persona_person_10), ids!(persona_person_11),
];

impl App {
    /// Groups under the top-bar button; hovering one opens its people to the right.
    fn open_persona_menu(&mut self, cx: &mut Cx) {
        let button = self.ui.widget(cx, ids!(persona_pick)).area();
        if !button.is_valid(cx) {
            return;
        }
        let rect = button.clipped_rect(cx);
        let active_group = self.personas.persona(&self.personas.active).map(|(group, _)| group.id.clone());
        for (index, row) in PERSONA_GROUP_ROWS.iter().enumerate() {
            let group = self.personas.groups.get(index);
            let button = self.ui.button(cx, row);
            button.set_visible(cx, group.is_some());
            if let Some(group) = group {
                let mark = if Some(&group.id) == active_group.as_ref() { "• " } else { "" };
                button.set_text(cx, &format!("{mark}{}  ({})", group.name, group.personas.len()));
            }
        }
        let menu = self.ui.view(cx, ids!(persona_groups));
        if let Some(mut view) = menu.borrow_mut() {
            view.walk.abs_pos = Some(dvec2(rect.pos.x, rect.pos.y + rect.size.y + 6.0));
        }
        menu.set_visible(cx, true);
        self.persona_menu_group = None;
        self.ui.view(cx, ids!(persona_people)).set_visible(cx, false);
        self.ui.redraw(cx);
    }

    fn show_persona_people(&mut self, cx: &mut Cx, index: usize) {
        if self.persona_menu_group == Some(index) {
            return;
        }
        let Some(group) = self.personas.groups.get(index) else { return };
        let row = self.ui.widget(cx, PERSONA_GROUP_ROWS[index]).area();
        let menu = self.ui.view(cx, ids!(persona_groups)).area();
        if !row.is_valid(cx) || !menu.is_valid(cx) {
            return;
        }
        let (row, menu) = (row.clipped_rect(cx), menu.clipped_rect(cx));
        for (slot, row_id) in PERSONA_PEOPLE_ROWS.iter().enumerate() {
            let persona = group.personas.get(slot);
            let button = self.ui.button(cx, row_id);
            button.set_visible(cx, persona.is_some());
            if let Some(persona) = persona {
                let mark = if persona.id == self.personas.active { "✓ " } else { "" };
                button.set_text(cx, &format!("{mark}{}", persona.name));
            }
        }
        let people = self.ui.view(cx, ids!(persona_people));
        if let Some(mut view) = people.borrow_mut() {
            // Level with the hovered group, just right of the groups menu.
            view.walk.abs_pos = Some(dvec2(menu.pos.x + menu.size.x + 4.0, row.pos.y - 8.0));
        }
        people.set_visible(cx, true);
        self.persona_menu_group = Some(index);
        self.ui.redraw(cx);
    }

    fn close_persona_menu(&mut self, cx: &mut Cx) {
        self.ui.view(cx, ids!(persona_groups)).set_visible(cx, false);
        self.ui.view(cx, ids!(persona_people)).set_visible(cx, false);
        self.persona_menu_group = None;
        self.ui.redraw(cx);
    }

    /// Hover opens a group's people; a press outside the menus or Escape closes them.
    pub(crate) fn persona_menu_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.vault.is_none() || !self.ui.view(cx, ids!(persona_groups)).visible() {
            return false;
        }
        match event {
            Event::MouseMove(mouse) => {
                let hovered = PERSONA_GROUP_ROWS.iter().position(|row| {
                    let button = self.ui.widget(cx, row);
                    button.visible() && super::area_contains(cx, button.area(), mouse.abs)
                });
                if let Some(index) = hovered {
                    self.show_persona_people(cx, index);
                }
                false
            }
            Event::MouseDown(mouse) => {
                let inside = [ids!(persona_groups), ids!(persona_people), ids!(persona_pick)].into_iter().any(|id| {
                    let view = self.ui.widget(cx, id);
                    view.visible() && super::area_contains(cx, view.area(), mouse.abs)
                });
                if !inside {
                    self.close_persona_menu(cx);
                    return true;
                }
                false
            }
            Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                self.close_persona_menu(cx);
                true
            }
            Event::WindowLostFocus(_) | Event::WindowGeomChange(_) => {
                self.close_persona_menu(cx);
                false
            }
            _ => false,
        }
    }

    /// The active Persona's folder; the list is read once the vault is open (it is sealed).
    pub(crate) fn persona_directory(&mut self) -> PathBuf {
        let root = chat_worker::profile();
        if !self.personas_loaded {
            self.personas = Registry::load(&root).unwrap_or_else(|error| {
                self.persona_error = Some(format!("Список персон не прочитан: {error}"));
                self.personas_broken = true;
                Registry::default()
            });
            self.personas_loaded = true;
        }
        Registry::directory(&root, &self.personas.active)
    }

    /// The active Persona's passport (proxy, ghost mode) for its worker.
    pub(crate) fn persona_passport(&self) -> napas_core::personas::Passport {
        self.personas.persona(&self.personas.active).map(|(_, persona)| persona.passport.clone()).unwrap_or_default()
    }

    pub(crate) fn show_personas(&mut self, cx: &mut Cx) {
        if let Some(error) = SAVE_ERROR.lock().ok().and_then(|mut error| error.take()) {
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &error);
        }
        // The password is not shown back; the host tells which proxy it is.
        let proxy = match self.personas.persona(&self.personas.active).map(|(_, persona)| &persona.passport) {
            Some(passport) if passport.proxy.is_some() => {
                format!("Прокси: {}", passport.proxy_host().unwrap_or_else(|| "задан".into()))
            }
            _ => "Прокси нет: Telegram подключается напрямую".into(),
        };
        self.ui.label(cx, ids!(persona_proxy_state)).set_text(cx, &proxy);
        let passport = self.persona_passport();
        self.ui.text_input(cx, ids!(persona_zone)).set_text(cx, &passport.zone_text());
        self.ui.text_input(cx, ids!(persona_sleep)).set_text(cx, &passport.sleep_text());
        let ghost = passport.ghost;
        self.ui.check_box(cx, ids!(persona_ghost)).set_active(cx, ghost, Animate::No);
        let title = self
            .personas
            .persona(&self.personas.active)
            .map(|(group, persona)| format!("{} / {}", group.name, persona.name))
            .unwrap_or_default();
        self.ui.button(cx, ids!(persona_pick)).set_text(cx, &title);
        if let Some((group, _)) = self.personas.persona(&self.personas.active) {
            let rgb = group.color;
            let color = vec4(
                ((rgb >> 16) & 0xff) as f32 / 255.0,
                ((rgb >> 8) & 0xff) as f32 / 255.0,
                (rgb & 0xff) as f32 / 255.0,
                1.0,
            );
            let mut dot = self.ui.view(cx, ids!(persona_dot));
            script_apply_eval!(cx, dot, { draw_bg +: { color: #(color) } });
        }
        let others: Vec<String> = self
            .personas
            .all()
            .filter(|(_, persona)| persona.id != self.personas.active && persona.id != "main")
            .map(|(group, persona)| format!("{} / {}", group.name, persona.name))
            .collect();
        let has_others = !others.is_empty();
        self.ui.drop_down(cx, ids!(persona_remove_pick)).set_labels(cx, others);
        self.ui.view(cx, ids!(persona_remove_row)).set_visible(cx, has_others);
        if let Some(error) = self.persona_error.take() {
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &error);
        }
        self.ui.redraw(cx);
    }

    /// Returns whether the actions were the switcher's or the management form's.
    pub(crate) fn persona_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        // A default list saved now would overwrite the real one.
        if self.vault.is_none() || self.personas_broken {
            return false;
        }
        if self.ui.button(cx, ids!(persona_pick)).clicked(actions) {
            let open = self.ui.view(cx, ids!(persona_groups)).visible();
            if open { self.close_persona_menu(cx) } else { self.open_persona_menu(cx) }
            return true;
        }
        // A click on a group opens its people too, for touch where there is no hover.
        for (index, row) in PERSONA_GROUP_ROWS.iter().enumerate() {
            if self.ui.button(cx, row).clicked(actions) {
                self.show_persona_people(cx, index);
                return true;
            }
        }
        for (index, row) in PERSONA_PEOPLE_ROWS.iter().enumerate() {
            if self.ui.button(cx, row).clicked(actions) {
                let id = self.persona_menu_group.and_then(|group| self.personas.groups.get(group)).and_then(|group| group.personas.get(index)).map(|persona| persona.id.clone());
                self.close_persona_menu(cx);
                if let Some(id) = id {
                    self.switch_persona(cx, id);
                }
                return true;
            }
        }
        if self.ui.button(cx, ids!(persona_add)).clicked(actions) {
            let group = self.ui.text_input(cx, ids!(persona_group)).text();
            let name = self.ui.text_input(cx, ids!(persona_name)).text();
            let mut next = self.personas.clone();
            let status = match next.add(&group, &name) {
                Ok(_) => match save_registry(&next) {
                    Ok(()) => {
                        self.personas = next;
                        self.ui.text_input(cx, ids!(persona_name)).set_text(cx, "");
                        format!("Персона «{}» создана — выберите её в шапке", name.trim())
                    }
                    Err(error) => error,
                },
                Err(error) => error.to_owned(),
            };
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &status);
            self.show_personas(cx);
            return true;
        }
        if self.ui.button(cx, ids!(persona_proxy_save)).clicked(actions)
            || self.ui.text_input(cx, ids!(persona_proxy)).returned(actions).is_some()
        {
            let text = zeroize::Zeroizing::new(self.ui.text_input(cx, ids!(persona_proxy)).text());
            let mut next = self.personas.clone();
            let result = next.set_proxy(&self.personas.active.clone(), &text).map_err(str::to_owned).and_then(|()| {
                save_registry(&next)
            });
            match result {
                Ok(()) => {
                    self.personas = next;
                    self.ui.text_input(cx, ids!(persona_proxy)).set_text(cx, "");
                    self.restart_persona_session(cx);
                    self.ui.label(cx, ids!(persona_status)).set_text(cx, "Прокси сохранён, Telegram переподключается");
                }
                Err(error) => self.ui.label(cx, ids!(persona_status)).set_text(cx, &error),
            }
            self.show_personas(cx);
            return true;
        }
        if self.ui.button(cx, ids!(persona_schedule_save)).clicked(actions) {
            let zone = self.ui.text_input(cx, ids!(persona_zone)).text();
            let sleep = self.ui.text_input(cx, ids!(persona_sleep)).text();
            let mut next = self.personas.clone();
            let status = match next.set_schedule(&self.personas.active.clone(), &zone, &sleep).map_err(str::to_owned).and_then(|()| {
                save_registry(&next)
            }) {
                Ok(()) => {
                    self.personas = next;
                    self.chat.sleep_confirmed = None;
                    "Часовой пояс и сон сохранены".to_owned()
                }
                Err(error) => error,
            };
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &status);
            self.show_personas(cx);
            return true;
        }
        if let Some(ghost) = self.ui.check_box(cx, ids!(persona_ghost)).changed(actions) {
            let mut next = self.personas.clone();
            let result = next.set_ghost(&self.personas.active.clone(), ghost).map_err(str::to_owned).and_then(|()| {
                save_registry(&next)
            });
            match result {
                Ok(()) => {
                    self.personas = next;
                    self.restart_persona_session(cx);
                    let status = if ghost { "Режим призрака включён" } else { "Режим призрака выключен" };
                    self.ui.label(cx, ids!(persona_status)).set_text(cx, status);
                }
                Err(error) => self.ui.label(cx, ids!(persona_status)).set_text(cx, &error),
            }
            self.show_personas(cx);
            return true;
        }
        if self.ui.button(cx, ids!(persona_rename)).clicked(actions) {
            let name = self.ui.text_input(cx, ids!(persona_name)).text();
            let mut next = self.personas.clone();
            let status = match next.rename(&self.personas.active.clone(), &name).map_err(str::to_owned).and_then(|()| {
                save_registry(&next)
            }) {
                Ok(()) => {
                    self.personas = next;
                    "Текущая персона переименована".to_owned()
                }
                Err(error) => error,
            };
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &status);
            self.show_personas(cx);
            return true;
        }
        if self.ui.button(cx, ids!(persona_remove)).clicked(actions) {
            self.remove_persona(cx);
            return true;
        }
        false
    }

    /// Deletes the picked Persona with all its local data; the second click confirms.
    fn remove_persona(&mut self, cx: &mut Cx) {
        let index = self.ui.drop_down(cx, ids!(persona_remove_pick)).selected_item();
        let Some(id) = self
            .personas
            .all()
            .filter(|(_, persona)| persona.id != self.personas.active && persona.id != "main")
            .nth(index)
            .map(|(_, persona)| persona.id.clone())
        else {
            return;
        };
        if self.persona_confirm.as_deref() != Some(&id) {
            self.persona_confirm = Some(id);
            self.ui.label(cx, ids!(persona_status)).set_text(
                cx,
                "Нажмите «Удалить» ещё раз: сообщения, медиа и вход этой персоны будут стёрты с диска. \
                 Сессию Telegram на сервере завершите в настройках Telegram.",
            );
            return;
        }
        self.persona_confirm = None;
        // Synchronous: the folder goes only after the list without it is on disk. Queued writes
        // land first, so an older one cannot overwrite this.
        flush_registry();
        let root = chat_worker::profile();
        let mut next = self.personas.clone();
        let status = match next.remove(&id).map_err(str::to_owned).and_then(|()| {
            next.save(&root).map_err(|error| format!("Не удалось сохранить: {error}"))
        }) {
            Ok(()) => {
                self.personas = next;
                // Gigabytes of media: erased off the UI thread. The folder is no longer listed.
                let directory = Registry::directory(&root, &id);
                std::thread::spawn(move || match std::fs::remove_dir_all(&directory) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        eprintln!("persona folder {}: {error}", directory.display());
                    }
                    _ => {}
                });
                "Персона удалена".to_owned()
            }
            Err(error) => error,
        };
        self.ui.label(cx, ids!(persona_status)).set_text(cx, &status);
        self.show_personas(cx);
    }

    /// Stops the current Persona's workers and starts the picked one's from its own folder.
    pub(super) fn switch_persona(&mut self, cx: &mut Cx, id: String) {
        if id == self.personas.active {
            return;
        }
        let previous = std::mem::replace(&mut self.personas.active, id);
        if let Err(error) = save_registry(&self.personas) {
            self.personas.active = previous;
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &error);
            self.show_personas(cx);
            return;
        }
        self.restart_persona_session(cx);
    }

    /// Stops the active Persona's worker and starts it again with the current settings.
    fn restart_persona_session(&mut self, cx: &mut Cx) {
        self.drop_chat_state(cx, true);
        self.start_session(cx);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Vault lock: every worker (chats, Discord sign-in, Spotify) and everything they decrypted
    /// goes; `start_session` brings them back after the unlock.
    pub(crate) fn end_session(&mut self, cx: &mut Cx) {
        // Queued list writes land before the keys go: sealing fails once locked.
        flush_registry();
        self.drop_chat_state(cx, false);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Replaces the chat state with a fresh one. Dropping the old state drops its worker queue:
    /// the worker and its Telegram connection stop.
    /// `keep_music`: Spotify is shared by all Personas, so a Persona switch keeps it; a lock does not.
    fn drop_chat_state(&mut self, cx: &mut Cx, keep_music: bool) {
        // Queued before the worker queue drops, so the old worker stores it before it stops.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            self.save_open_draft(cx);
        }
        // Makepad keeps the widget tree when ChatUi is replaced.
        self.close_persona_menu(cx);
        self.close_palette(cx);
        self.dismiss_message_menu(cx);
        #[cfg(feature = "telegram")]
        {
            self.close_dialog_menu(cx);
            self.close_modal(cx);
            self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            self.close_lightbox(cx);
            self.cancel_recording(cx);
            self.chat.voice.shutdown(cx);
        }
        #[cfg_attr(not(all(windows, feature = "spotify")), allow(unused_mut))]
        let mut old = std::mem::take(&mut self.chat);
        #[cfg(not(all(windows, feature = "spotify")))]
        let _ = keep_music;
        #[cfg(all(windows, feature = "spotify"))]
        if keep_music {
            self.chat.music = std::mem::take(&mut old.music);
        }
        #[cfg(feature = "telegram")]
        {
            self.chat.island = old.island;
            // Its message belongs to the old session: a click would open it in the new one.
            self.chat.island.chat = None;
        }
        drop(old.outgoing);
        self.stop_login(cx);
    }
}

/// A write for the Persona list's own thread: the UI never waits on seal + fsync.
enum Save {
    Write(PathBuf, Registry),
    Flush(std::sync::mpsc::SyncSender<()>),
}

/// The last failed background write, shown in the Persona settings.
static SAVE_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn saver() -> &'static std::sync::mpsc::Sender<Save> {
    static SAVER: std::sync::OnceLock<std::sync::mpsc::Sender<Save>> = std::sync::OnceLock::new();
    SAVER.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel();
        // One thread, in order: a later setting never lands before an earlier one.
        std::thread::Builder::new()
            .name("napas-personas".into())
            .spawn(move || {
                for save in receive {
                    match save {
                        Save::Write(root, registry) => {
                            if let Err(error) = registry.save(&root) {
                                *SAVE_ERROR.lock().unwrap_or_else(|poison| poison.into_inner()) =
                                    Some(format!("Не удалось сохранить список персон: {error}"));
                            }
                        }
                        Save::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .expect("persona list thread");
        send
    })
}

/// Queues the list for writing; the UI already shows the new state.
fn save_registry(next: &Registry) -> Result<(), String> {
    saver()
        .send(Save::Write(chat_worker::profile(), next.clone()))
        .map_err(|_| "Не удалось сохранить: поток записи остановлен".to_owned())
}

/// Waits (up to 5 s) for queued list writes: before the vault locks and before exit.
pub(crate) fn flush_registry() {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    if saver().send(Save::Flush(done)).is_ok() {
        let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
    }
}
