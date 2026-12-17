//! Master password gate: nothing (workers, network, storage) starts until the vault opens.

use makepad_widgets::*;
use prism_core::vault::{self, VaultError};
use zeroize::Zeroizing;

use crate::{App, chat_worker};

/// The vault key guards every account, so the bar is high: at least 12 characters and
/// zxcvbn's top score (more than 10^10 guesses even for an attacker who knows common patterns).
const MIN_PASSWORD: usize = 12;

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

    /// Ctrl+Shift+L wipes the key and quits; the lock screen's input is handled here too.
    pub(super) fn vault_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        match event {
            Event::KeyDown(key)
                if key.key_code == KeyCode::KeyL && key.modifiers.control && key.modifiers.shift =>
            {
                // Panic Lock: dropping the key zeroizes it, exiting frees every other secret in RAM.
                self.vault = None;
                std::process::exit(0);
            }
            Event::Actions(actions) if self.vault.is_none() => {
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
                            self.vault = Some(key);
                            self.ui.label(cx, ids!(vault_status)).set_text(cx, "");
                            self.vault_ready(cx);
                            self.start_session(cx);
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
