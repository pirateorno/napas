//! Master password gate: nothing (workers, network, storage) starts until the vault opens.

use makepad_widgets::*;
use prism_core::vault::{self, VaultError};
use zeroize::Zeroizing;

use crate::{App, chat_worker};

const MIN_PASSWORD: usize = 8;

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
                    password.set_text(cx, "");
                    confirm.set_text(cx, "");
                    match open_vault(&first, &second) {
                        Ok(key) => {
                            self.vault = Some(key);
                            self.ui.label(cx, ids!(vault_status)).set_text(cx, "");
                            self.vault_ready(cx);
                            self.start_session(cx);
                        }
                        Err(error) => self.ui.label(cx, ids!(vault_status)).set_text(cx, &error),
                    }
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
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("Минимум {MIN_PASSWORD} символов"));
    }
    if password != confirm {
        return Err("Пароли не совпадают".into());
    }
    vault::create(&profile, password.as_bytes()).map_err(|error: VaultError| error.to_string())
}
