//! Group / Persona switcher in the top bar and their management on the home page.
//! Switching stops the current Persona's workers (no RAM or sockets left) and starts the next
//! one's from its own folder.

use std::path::PathBuf;

use makepad_widgets::*;
use napas_core::personas::Registry;

use super::ChatUi;
use crate::{App, chat_worker};

impl App {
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
        let labels: Vec<String> = self.personas.all().map(|(group, persona)| format!("{} / {}", group.name, persona.name)).collect();
        let active = self.personas.all().position(|(_, persona)| persona.id == self.personas.active).unwrap_or(0);
        let pick = self.ui.drop_down(cx, ids!(persona_pick));
        pick.set_labels(cx, labels);
        pick.set_selected_item(cx, active);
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
        if self.personas_broken {
            return false;
        }
        if let Some(index) = self.ui.drop_down(cx, ids!(persona_pick)).changed(actions) {
            let id = self.personas.all().nth(index).map(|(_, persona)| persona.id.clone());
            if let Some(id) = id {
                self.switch_persona(cx, id);
            }
            return true;
        }
        if self.ui.button(cx, ids!(persona_add)).clicked(actions) {
            let group = self.ui.text_input(cx, ids!(persona_group)).text();
            let name = self.ui.text_input(cx, ids!(persona_name)).text();
            let mut next = self.personas.clone();
            let status = match next.add(&group, &name) {
                Ok(_) => match next.save(&chat_worker::profile()) {
                    Ok(()) => {
                        self.personas = next;
                        self.ui.text_input(cx, ids!(persona_name)).set_text(cx, "");
                        format!("Персона «{}» создана — выберите её в шапке", name.trim())
                    }
                    Err(error) => format!("Не удалось сохранить: {error}"),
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
                next.save(&chat_worker::profile()).map_err(|error| format!("Не удалось сохранить: {error}"))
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
                next.save(&chat_worker::profile()).map_err(|error| format!("Не удалось сохранить: {error}"))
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
                next.save(&chat_worker::profile()).map_err(|error| format!("Не удалось сохранить: {error}"))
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
                next.save(&chat_worker::profile()).map_err(|error| format!("Не удалось сохранить: {error}"))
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
    fn switch_persona(&mut self, cx: &mut Cx, id: String) {
        if id == self.personas.active {
            return;
        }
        let previous = std::mem::replace(&mut self.personas.active, id);
        if let Err(error) = self.personas.save(&chat_worker::profile()) {
            self.personas.active = previous;
            self.ui.label(cx, ids!(persona_status)).set_text(cx, &format!("Не удалось переключить: {error}"));
            self.show_personas(cx);
            return;
        }
        self.restart_persona_session(cx);
    }

    /// Stops the active Persona's worker and starts it again with the current settings.
    fn restart_persona_session(&mut self, cx: &mut Cx) {
        // Spotify restarts too: its connection must use the new Persona's proxy.
        self.drop_chat_state(cx);
        self.start_session(cx);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Vault lock: every worker (chats, Discord sign-in, Spotify) and everything they decrypted
    /// goes; `start_session` brings them back after the unlock.
    pub(crate) fn end_session(&mut self, cx: &mut Cx) {
        self.drop_chat_state(cx);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Replaces the chat state with a fresh one. Dropping the old state drops its worker queue:
    /// the worker and its Telegram connection stop.
    fn drop_chat_state(&mut self, cx: &mut Cx) {
        // Queued before the worker queue drops, so the old worker stores it before it stops.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            self.save_open_draft(cx);
        }
        // A voice note being recorded belongs to the old chat.
        #[cfg(feature = "telegram")]
        self.cancel_recording(cx);
        #[cfg(feature = "telegram")]
        self.close_lightbox(cx);
        let old = std::mem::replace(&mut self.chat, ChatUi::default());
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
