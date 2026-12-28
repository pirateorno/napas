//! Master password gate: nothing (workers, network, storage) starts until the vault opens.

use makepad_widgets::*;
use napas_core::vault::{self, VaultError};
use zeroize::Zeroizing;

use crate::{App, chat_worker};

/// The vault key guards every account, so the bar is high: at least 12 characters and
/// zxcvbn's top score (more than 10^10 guesses even for an attacker who knows common patterns).
const MIN_PASSWORD: usize = 12;
/// Locks after 10 minutes without any keyboard or mouse input in Windows.
const AUTO_LOCK_MS: u32 = 10 * 60 * 1000;
/// Set only by `run_stage`: no lock for being idle, the window counts as focused, no hotkey warning.
pub(crate) static KEEP_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this build has a file dialog.
const CAN_PICK: bool = cfg!(all(feature = "telegram", not(target_os = "android")));

impl App {
    /// Shows the lock screen while the vault is closed; returns whether the session may start.
    pub(super) fn vault_ready(&mut self, cx: &mut Cx) -> bool {
        let open = self.vault.is_some();
        self.show_weather(cx);
        self.ui.view(cx, ids!(app_body)).set_visible(cx, open);
        self.ui.view(cx, ids!(vault_screen)).set_visible(cx, !open);
        // Menus, modals and the lightbox live in the overlay, outside `app_body`.
        self.ui.widget(cx, ids!(message_overlay)).set_visible(cx, open);
        if !open {
            // A running session never offers a new vault: its key is fixed until restart.
            let missing = vault::missing(&chat_worker::profile());
            let create = !self.session && !missing && !vault::exists(&chat_worker::profile());
            self.ui.view(cx, ids!(vault_confirm)).set_visible(cx, create);
            self.ui.button(cx, ids!(vault_restore)).set_visible(cx, CAN_PICK && missing);
            self.ui
                .button(cx, ids!(vault_submit))
                .set_text(cx, if create { "Создать сейф" } else { "Открыть" });
            self.ui.label(cx, ids!(vault_title)).set_text(
                cx,
                if create { "Новый сейф Napas" } else { "Сейф Napas заблокирован" },
            );
            self.ui.label(cx, ids!(vault_hint)).set_text(
                cx,
                if create {
                    "Придумайте мастер-пароль. Его нельзя восстановить."
                } else if missing {
                    "Файл сейфа vault.bin пропал, а зашифрованные данные есть. Введите мастер-пароль и верните файл из копии: новый сейф эти данные не откроет."
                } else if has_pin() {
                    "Введите мастер-пароль или PIN"
                } else {
                    "Введите мастер-пароль"
                },
            );
            self.ui.text_input(cx, ids!(vault_password)).set_key_focus(cx);
            #[cfg(windows)]
            if !crate::guard::panic_key_ready() && !KEEP_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
                self.ui.label(cx, ids!(vault_panic_hint)).set_text(
                    cx,
                    "Ctrl+Alt+Shift+L занята другой программой: экстренного выхода нет",
                );
            }
        }
        open
    }

    /// Locks fully: every service disconnects, decrypted chats and tokens leave RAM with their
    /// owners, and the file and SQLite keys are zeroized. Unlocking starts the session again.
    pub(super) fn lock_vault(&mut self, cx: &mut Cx) {
        if self.vault.take().is_none() {
            return;
        }
        self.end_session(cx);
        // Names and proxy logins leave RAM too; the unlock reads them again. Not when the last
        // write failed: the copy here is then the only one.
        if napas_core::personas::Registry::load(&chat_worker::profile()).is_ok_and(|saved| saved == self.personas) {
            self.personas = Default::default();
            self.personas_loaded = false;
        }
        // Workers still shutting down cannot write anything now: sealing fails while locked.
        vault::deactivate();
        for field in [ids!(vault_pin), ids!(vault_old), ids!(vault_new), ids!(vault_new_2), ids!(vault_backup_password), ids!(group_password)] {
            self.ui.text_input(cx, field).set_text(cx, "");
        }
        self.vault_ready(cx);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
        self.ui.redraw(cx);
    }

    /// Shows whether quick PIN unlock is on in the vault settings.
    pub(super) fn show_pin_state(&mut self, cx: &mut Cx) {
        let on = has_pin();
        self.ui.text_input(cx, ids!(vault_pin)).set_visible(cx, !on);
        self.ui.button(cx, ids!(vault_pin_toggle)).set_text(cx, if on { "Отключить PIN" } else { "Включить PIN" });
    }

    /// Runs a vault job (Argon2id, TPM) off the UI thread, so locks and the panic key stay instant.
    fn spawn_vault_job(&mut self, label: LiveId, job: impl FnOnce() -> String + Send + 'static) {
        self.pin_job = Some((label, std::thread::spawn(job)));
    }

    /// Creating a TPM key takes a second or two, so it runs off the UI thread.
    #[cfg(windows)]
    fn toggle_pin(&mut self, cx: &mut Cx) {
        if self.pin_job.is_some() {
            return;
        }
        let profile = chat_worker::profile();
        let status = if vault::has_pin(&profile) {
            self.spawn_vault_job(id!(vault_pin_status), move || match vault::disable_pin(&profile) {
                Ok(()) => "PIN отключён".to_owned(),
                Err(error) => error.to_string(),
            });
            "Отключаем PIN…".to_owned()
        } else {
            let pin = Zeroizing::new(self.ui.text_input(cx, ids!(vault_pin)).text());
            if !is_pin(&pin) {
                "PIN — от 6 до 10 цифр".to_owned()
            } else if let Some(key) = self.vault.clone() {
                self.ui.text_input(cx, ids!(vault_pin)).set_text(cx, "");
                let pin = pin.clone();
                self.spawn_vault_job(id!(vault_pin_status), move || match vault::enable_pin(&profile, &key, &pin) {
                    Ok(()) => {
                        forget_pin_failures(&profile);
                        "PIN включён: вход на этом ПК по PIN, пароль тоже работает".to_owned()
                    }
                    Err(error) => error.to_string(),
                });
                "Создаём ключ в TPM…".to_owned()
            } else {
                return;
            }
        };
        self.ui.label(cx, ids!(vault_pin_status)).set_text(cx, &status);
        self.show_pin_state(cx);
    }

    /// Snow and rain read `draw_pass.time`, so the window repaints every frame while they draw:
    /// they stop behind the lock screen and while the main window is unfocused or hidden.
    pub(super) fn show_weather(&mut self, cx: &mut Cx) {
        let on = crate::skin::weather_on() && self.vault.is_some() && self.main_focused;
        let layer = self.ui.view(cx, ids!(weather_layer));
        if layer.visible() != on {
            layer.set_visible(cx, on);
            self.ui.redraw(cx);
        }
    }

    /// Locked after the first unlock: the island must not show message text either.
    pub(super) fn vault_locked(&self) -> bool {
        self.session && self.vault.is_none()
    }

    /// Lock triggers (Ctrl+Shift+L, idle, Windows lock, debugger, global panic key) and the
    /// lock screen's input.
    pub(super) fn vault_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if matches!(event, Event::Startup) && self.guard_timer.0 == 0 {
            self.guard_timer = cx.start_interval(1.0);
        }
        if self.guard_timer.is_event(event).is_some() {
            if self.unlock_job.as_ref().is_some_and(|job| job.is_finished()) {
                let result = self.unlock_job.take().unwrap().join().unwrap_or_else(|_| Err("Сбой проверки пароля".to_owned()));
                self.finish_unlock(cx, result);
            }
            if self.pin_job.as_ref().is_some_and(|(_, job)| job.is_finished()) {
                let (label, job) = self.pin_job.take().unwrap();
                let status = job.join().unwrap_or_else(|_| VaultError::Corrupt.to_string());
                self.ui.label(cx, &[label]).set_text(cx, &status);
                self.show_pin_state(cx);
            }
            #[cfg(windows)]
            {
                if self.vault.is_some() && crate::guard::should_lock(if KEEP_OPEN.load(std::sync::atomic::Ordering::Relaxed) { u32::MAX } else { AUTO_LOCK_MS }) {
                    self.lock_vault(cx);
                }
            }
            return false;
        }
        match event {
            Event::KeyDown(key)
                if key.key_code == KeyCode::KeyL && key.modifiers.control && key.modifiers.shift =>
            {
                self.lock_vault(cx);
                true
            }
            Event::Actions(actions) if self.vault.is_some() => {
                use crate::skin::{self, Skin};
                for (id, kind) in [(ids!(skin_glass), Skin::Glass), (ids!(skin_retro), Skin::Retro), (ids!(skin_aero), Skin::Aero), (ids!(skin_plain), Skin::Plain)] {
                    if self.ui.button(cx, id).clicked(actions) {
                        skin::switch(cx, kind, skin::is_dark());
                        return true;
                    }
                }
                for (id, dark) in [(ids!(skin_dark), true), (ids!(skin_light), false)] {
                    if self.ui.button(cx, id).clicked(actions) {
                        skin::switch(cx, skin::current(), dark);
                        return true;
                    }
                }
                for (id, kind) in [(ids!(weather_none), 0), (ids!(weather_snow), 1), (ids!(weather_rain), 2)] {
                    if self.ui.button(cx, id).clicked(actions) {
                        skin::switch_weather(cx, kind);
                        // A style reload keeps `visible` as it was, so the layer is shown here.
                        self.show_weather(cx);
                        self.ui.redraw(cx);
                        return true;
                    }
                }
                if self.ui.button(cx, ids!(vault_lock)).clicked(actions) {
                    self.lock_vault(cx);
                    return true;
                }
                #[cfg(windows)]
                if self.ui.button(cx, ids!(vault_pin_toggle)).clicked(actions) {
                    self.toggle_pin(cx);
                    return true;
                }
                #[cfg(all(feature = "telegram", not(target_os = "android")))]
                if self.ui.button(cx, ids!(vault_backup)).clicked(actions) {
                    if self.pin_job.is_some() {
                        return true;
                    }
                    let field = self.ui.text_input(cx, ids!(vault_backup_password));
                    let password = Zeroizing::new(field.text());
                    field.set_text(cx, "");
                    let status = if password.is_empty() {
                        "Введите мастер-пароль: он нужен, чтобы проверить копию"
                    } else {
                        self.spawn_vault_job(id!(vault_backup_status), move || {
                            let Some(to) = rfd::FileDialog::new().set_file_name("napas-vault.bin").save_file() else {
                                return String::new();
                            };
                            match vault::backup(&chat_worker::profile(), &to, password.as_bytes()) {
                                Ok(()) => format!("Копия сохранена: {}", to.display()),
                                Err(error) => format!("Копия не сохранена: {error}"),
                            }
                        });
                        "Выберите, куда сохранить…"
                    };
                    self.ui.label(cx, ids!(vault_backup_status)).set_text(cx, status);
                    return true;
                }
                if self.ui.button(cx, ids!(vault_change)).clicked(actions) {
                    if self.pin_job.is_some() {
                        return true;
                    }
                    let read = |id| Zeroizing::new(self.ui.text_input(cx, id).text());
                    let (old, new, again) = (read(ids!(vault_old)), read(ids!(vault_new)), read(ids!(vault_new_2)));
                    // The fields clear at once: the passwords now live only in the job.
                    for field in [ids!(vault_old), ids!(vault_new), ids!(vault_new_2)] {
                        self.ui.text_input(cx, field).set_text(cx, "");
                    }
                    self.spawn_vault_job(id!(vault_change_status), move || match change_password(&old, &new, &again) {
                        Ok(()) => "Пароль изменён".to_owned(),
                        Err(error) => error,
                    });
                    self.ui.label(cx, ids!(vault_change_status)).set_text(cx, "Меняем пароль…");
                } else if let Some(text) = self.ui.text_input(cx, ids!(vault_new)).changed(actions) {
                    let text = Zeroizing::new(text);
                    let hint = if text.is_empty() { String::new() } else { strength(&text).1 };
                    self.ui.label(cx, ids!(vault_change_status)).set_text(cx, &hint);
                }
                false
            }
            Event::Actions(actions) => {
                let password = self.ui.text_input(cx, ids!(vault_password));
                let confirm = self.ui.text_input(cx, ids!(vault_password_2));
                #[cfg(all(feature = "telegram", not(target_os = "android")))]
                if self.ui.button(cx, ids!(vault_restore)).clicked(actions) {
                    if self.unlock_job.is_some() {
                        return false;
                    }
                    let secret = Zeroizing::new(password.text());
                    let status = if secret.is_empty() {
                        "Введите пароль, который был при создании копии"
                    } else {
                        self.unlock_job = Some(std::thread::spawn(move || {
                            let from = rfd::FileDialog::new().add_filter("Копия сейфа", &["bin"]).pick_file();
                            let from = from.ok_or("Файл не выбран")?;
                            let key = vault::restore(&chat_worker::profile(), &from, secret.as_bytes())
                                .map_err(|error| error.to_string())?;
                            if key.matches_active() { Ok(key) } else { Err("Это другой сейф: перезапустите приложение".to_owned()) }
                        }));
                        "Выберите файл копии…"
                    };
                    self.ui.label(cx, ids!(vault_status)).set_text(cx, status);
                    return false;
                }
                if self.ui.button(cx, ids!(vault_submit)).clicked(actions)
                    || password.returned(actions).is_some()
                    || confirm.returned(actions).is_some()
                {
                    if self.unlock_job.is_some() {
                        return false;
                    }
                    let (first, second) = (Zeroizing::new(password.text()), Zeroizing::new(confirm.text()));
                    if self.session && !vault::exists(&chat_worker::profile()) {
                        self.finish_unlock(cx, Err("Файл сейфа пропал. Перезапустите приложение".to_owned()));
                        return false;
                    }
                    // Argon2id (64 MiB) or the TPM takes a second: never on the UI thread.
                    let open_only = self.session;
                    self.unlock_job = Some(std::thread::spawn(move || {
                        open_vault(&first, &second, open_only).and_then(|key| {
                            if key.matches_active() { Ok(key) } else { Err("Это другой сейф: перезапустите приложение".to_owned()) }
                        })
                    }));
                    self.ui.label(cx, ids!(vault_status)).set_text(cx, "Проверяем пароль…");
                } else if let Some(text) = password.changed(actions)
                    && !vault::exists(&chat_worker::profile())
                {
                    let text = Zeroizing::new(text);
                    let hint = if text.is_empty() { String::new() } else { strength(&text).1 };
                    self.ui.label(cx, ids!(vault_status)).set_text(cx, &hint);
                }
                false
            }
            _ => false,
        }
    }
}

impl App {
    fn finish_unlock(&mut self, cx: &mut Cx, result: Result<vault::Key, String>) {
        // A weak new password stays in the field so it can be extended.
        if result.is_ok() || vault::exists(&chat_worker::profile()) {
            self.ui.text_input(cx, ids!(vault_password)).set_text(cx, "");
            self.ui.text_input(cx, ids!(vault_password_2)).set_text(cx, "");
        }
        match result {
            Ok(key) => {
                key.activate();
                self.vault = Some(key);
                self.ui.label(cx, ids!(vault_status)).set_text(cx, "");
                self.vault_ready(cx);
                self.show_pin_state(cx);
                // First unlock, or the session a lock ended.
                self.session = true;
                if self.chat.outgoing.is_none() {
                    self.start_session(cx);
                }
                #[cfg(feature = "telegram")]
                self.update_island(cx);
            }
            Err(error) => {
                self.ui.label(cx, ids!(vault_status)).set_text(cx, &error);
                // A damaged `vault.bin` looks like a wrong password, so the way out is offered here too.
                let profile = chat_worker::profile();
                let lost = vault::exists(&profile) || vault::missing(&profile);
                self.ui.button(cx, ids!(vault_restore)).set_visible(cx, CAN_PICK && lost);
            }
        }
    }
}

/// Creates the vault on first run (both fields must match), otherwise unlocks it. `open_only`:
/// a running session never creates one, even if the file vanished after the UI's check.
fn open_vault(password: &str, confirm: &str, open_only: bool) -> Result<vault::Key, String> {
    let profile = chat_worker::profile();
    if open_only && !vault::exists(&profile) {
        return Err("Файл сейфа пропал. Перезапустите приложение".into());
    }
    if vault::exists(&profile) {
        #[cfg(windows)]
        if is_pin(password) && vault::has_pin(&profile) {
            return unlock_with_pin(&profile, password);
        }
        let key = vault::unlock(&profile, password.as_bytes()).map_err(|error| error.to_string())?;
        #[cfg(windows)]
        forget_pin_failures(&profile);
        return Ok(key);
    }
    if vault::missing(&profile) {
        return Err(VaultError::Missing.to_string());
    }
    let (strong, hint) = strength(password);
    if !strong {
        return Err(hint);
    }
    if password != confirm {
        return Err("Пароли не совпадают".into());
    }
    vault::create(&profile, password.as_bytes()).map_err(|error: VaultError| error.to_string())
}

/// PINs are 6–10 digits; master passwords are at least 12 characters, so the two never collide.
fn is_pin(text: &str) -> bool {
    (6..=10).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn has_pin() -> bool {
    #[cfg(windows)]
    return vault::has_pin(&chat_worker::profile());
    #[cfg(not(windows))]
    false
}

/// Past this many wrong PINs in a row (across restarts) the PIN is removed and only the
/// password opens the vault. The TPM's own lockout guards the key apart from this count.
#[cfg(windows)]
const PIN_ATTEMPTS: u32 = 5;
/// Wrong PINs in a row, kept in the profile so a restart does not reset them.
#[cfg(windows)]
const PIN_FAILURES: &str = "pin-failures";

/// The right password or a new PIN ends the row of wrong PINs.
#[cfg(windows)]
fn forget_pin_failures(profile: &std::path::Path) {
    let counter = profile.join(PIN_FAILURES);
    if counter.is_file() {
        let _ = std::fs::write(counter, "0");
    }
}

#[cfg(windows)]
fn unlock_with_pin(profile: &std::path::Path, pin: &str) -> Result<vault::Key, String> {
    let counter = profile.join(PIN_FAILURES);
    match vault::unlock_pin(profile, pin) {
        Ok(key) => {
            let _ = std::fs::remove_file(&counter);
            Ok(key)
        }
        Err(VaultError::WrongPassword) => {
            let failures = std::fs::read_to_string(&counter).ok().and_then(|text| text.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
            // Unsaved, the count would reset on restart: then the PIN goes now, fail closed.
            let saved = std::fs::write(&counter, failures.to_string()).is_ok();
            if failures >= PIN_ATTEMPTS || !saved {
                let _ = std::fs::remove_file(&counter);
                match vault::disable_pin(profile) {
                    Ok(()) => Err("PIN отключён после 5 ошибок — войдите мастер-паролем".into()),
                    Err(error) => Err(format!("5 ошибок PIN, но отключить его не удалось ({error}) — войдите мастер-паролем")),
                }
            } else {
                Err(format!("Неверный PIN, осталось попыток: {}", PIN_ATTEMPTS - failures))
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

fn change_password(old: &str, new: &str, again: &str) -> Result<(), String> {
    if new != again {
        return Err("Новые пароли не совпадают".into());
    }
    let (strong, hint) = strength(new);
    if !strong {
        return Err(hint);
    }
    vault::change_password(&chat_worker::profile(), old.as_bytes(), new.as_bytes())
        .map_err(|error: VaultError| error.to_string())
}

/// Whether a new master password is acceptable, and a Russian hint for the user.
fn strength(password: &str) -> (bool, String) {
    use zxcvbn::{Score, feedback::Warning};
    let estimate = zxcvbn::zxcvbn(password, &["napas", "напас", "prism", "призма"]);
    let level = match estimate.score() {
        Score::Zero | Score::One => "очень слабый",
        Score::Two => "слабый",
        Score::Three => "средний",
        _ => "сильный",
    };
    let warning = estimate.feedback().and_then(|feedback| feedback.warning()).map(|warning| match warning {
        Warning::StraightRowsOfKeysAreEasyToGuess | Warning::ShortKeyboardPatternsAreEasyToGuess => {
            "клавиатурные ряды легко угадать"
        }
        Warning::RepeatsLikeAaaAreEasyToGuess | Warning::RepeatsLikeAbcAbcAreOnlySlightlyHarderToGuess => {
            "повторы легко угадать"
        }
        Warning::SequencesLikeAbcAreEasyToGuess => "последовательности вроде abc или 123 легко угадать",
        Warning::RecentYearsAreEasyToGuess | Warning::DatesAreOftenEasyToGuess => "годы и даты легко угадать",
        Warning::NamesAndSurnamesByThemselvesAreEasyToGuess | Warning::CommonNamesAndSurnamesAreEasyToGuess => {
            "имена и фамилии легко угадать"
        }
        Warning::AWordByItselfIsEasyToGuess => "одно слово легко угадать",
        _ => "это распространённый пароль",
    });
    let long = password.chars().count() >= MIN_PASSWORD;
    let strong = long && u8::from(estimate.score()) >= 4;
    let mut hint = format!("Надёжность: {level}");
    if let Some(warning) = warning {
        hint += &format!(" — {warning}");
    }
    if !strong {
        hint += &format!(". Нужно от {MIN_PASSWORD} символов и «сильный»: например, 4–5 случайных слов");
    }
    (strong, hint)
}

#[cfg(test)]
mod tests {
    use super::strength;

    #[test]
    fn rejects_common_short_and_patterned_passwords() {
        for weak in ["password123", "qwertyuiop12", "Napas2026!", "aaaaaaaaaaaaaaaa", "Иван1990"] {
            assert!(!strength(weak).0, "{weak} should be rejected");
        }
        assert!(strength("капуста трамвай облако 47 вилка").0);
        assert!(strength("correct-horse-battery-staple-91").0);
    }
}
