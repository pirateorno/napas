//! Master password gate: nothing (workers, network, storage) starts until the vault opens.

use makepad_widgets::*;
use prism_core::vault::{self, VaultError};
use zeroize::Zeroizing;

use crate::{App, chat_worker};

/// The vault key guards every account, so the bar is high: at least 12 characters and
/// zxcvbn's top score (more than 10^10 guesses even for an attacker who knows common patterns).
const MIN_PASSWORD: usize = 12;
/// Locks after 10 minutes without any keyboard or mouse input in Windows.
const AUTO_LOCK_MS: u32 = 10 * 60 * 1000;

impl App {
    /// Shows the lock screen while the vault is closed; returns whether the session may start.
    pub(super) fn vault_ready(&mut self, cx: &mut Cx) -> bool {
        let open = self.vault.is_some();
        self.ui.view(cx, ids!(app_body)).set_visible(cx, open);
        self.ui.view(cx, ids!(vault_screen)).set_visible(cx, !open);
        if !open {
            let create = !vault::exists(&chat_worker::profile());
            self.ui.view(cx, ids!(vault_confirm)).set_visible(cx, create);
            self.ui
                .button(cx, ids!(vault_submit))
                .set_text(cx, if create { "Создать сейф" } else { "Открыть" });
            self.ui.label(cx, ids!(vault_title)).set_text(
                cx,
                if create { "Новый сейф Prism" } else { "Сейф Prism заблокирован" },
            );
            self.ui.label(cx, ids!(vault_hint)).set_text(
                cx,
                if create {
                    "Придумайте мастер-пароль. Его нельзя восстановить."
                } else {
                    "Введите мастер-пароль"
                },
            );
            self.ui.text_input(cx, ids!(vault_password)).set_key_focus(cx);
        }
        open
    }

    /// Locks the window: the key is wiped and the content hidden; workers keep the chats in sync.
    pub(super) fn lock_vault(&mut self, cx: &mut Cx) {
        if self.vault.take().is_none() {
            return;
        }
        for field in [ids!(vault_old), ids!(vault_new), ids!(vault_new_2)] {
            self.ui.text_input(cx, field).set_text(cx, "");
        }
        self.vault_ready(cx);
        self.update_island(cx);
        self.ui.redraw(cx);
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
            #[cfg(windows)]
            {
                if crate::guard::take_panic() {
                    // Panic: dropping the key zeroizes it, exiting frees every other secret in RAM.
                    self.vault = None;
                    std::process::exit(0);
                }
                if self.vault.is_some() && crate::guard::should_lock(AUTO_LOCK_MS) {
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
                if self.ui.button(cx, ids!(vault_lock)).clicked(actions) {
                    self.lock_vault(cx);
                    return true;
                }
                if self.ui.button(cx, ids!(vault_change)).clicked(actions) {
                    let read = |id| Zeroizing::new(self.ui.text_input(cx, id).text());
                    let (old, new, again) = (read(ids!(vault_old)), read(ids!(vault_new)), read(ids!(vault_new_2)));
                    let status = match change_password(&old, &new, &again) {
                        Ok(()) => {
                            for field in [ids!(vault_old), ids!(vault_new), ids!(vault_new_2)] {
                                self.ui.text_input(cx, field).set_text(cx, "");
                            }
                            "Пароль изменён".to_owned()
                        }
                        Err(error) => error,
                    };
                    self.ui.label(cx, ids!(vault_change_status)).set_text(cx, &status);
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
                if self.ui.button(cx, ids!(vault_submit)).clicked(actions)
                    || password.returned(actions).is_some()
                    || confirm.returned(actions).is_some()
                {
                    let (first, second) = (Zeroizing::new(password.text()), Zeroizing::new(confirm.text()));
                    let result = open_vault(&first, &second);
                    // A weak new password stays in the field so it can be extended.
                    if result.is_ok() || vault::exists(&chat_worker::profile()) {
                        password.set_text(cx, "");
                        confirm.set_text(cx, "");
                    }
                    match result {
                        Ok(key) => {
                            key.activate();
                            self.vault = Some(key);
                            self.ui.label(cx, ids!(vault_status)).set_text(cx, "");
                            self.vault_ready(cx);
                            if !std::mem::replace(&mut self.session, true) {
                                self.start_session(cx);
                            }
                            self.update_island(cx);
                        }
                        Err(error) => self.ui.label(cx, ids!(vault_status)).set_text(cx, &error),
                    }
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

/// Creates the vault on first run (both fields must match), otherwise unlocks it.
fn open_vault(password: &str, confirm: &str) -> Result<vault::Key, String> {
    let profile = chat_worker::profile();
    if vault::exists(&profile) {
        // shortcut: Argon2id (~0.3 s) runs on the UI thread once per unlock; move to a thread if it stutters.
        return vault::unlock(&profile, password.as_bytes()).map_err(|error| error.to_string());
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
    let estimate = zxcvbn::zxcvbn(password, &["prism", "призм", "призма"]);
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
        for weak in ["password123", "qwertyuiop12", "Prism2026!", "aaaaaaaaaaaaaaaa", "Иван1990"] {
            assert!(!strength(weak).0, "{weak} should be rejected");
        }
        assert!(strength("капуста трамвай облако 47 вилка").0);
        assert!(strength("correct-horse-battery-staple-91").0);
    }
}
