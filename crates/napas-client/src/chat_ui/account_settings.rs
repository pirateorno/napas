//! Telegram privacy («Конфиденциальность») and the default notifications per chat type
//! («Уведомления и звуки») in the settings box. The defaults also decide which chats
//! without their own mute setting notify here.

use super::*;
use crate::chat_worker::{AccountSettings, AccountSettingsEdit as Edit};
use napas_telegram::{split_topic, NotifyDefault, NotifyScope, PrivacyKey, PrivacyOption, PrivacyRule};

const PRIVACY_ROWS: [(&[LiveId], PrivacyKey, &str); 7] = [
    (ids!(privacy_phone), PrivacyKey::Phone, "Номер телефона"),
    (ids!(privacy_last_seen), PrivacyKey::LastSeen, "Время захода"),
    (ids!(privacy_photo), PrivacyKey::Photo, "Фото профиля"),
    (ids!(privacy_forwards), PrivacyKey::Forwards, "Пересылка сообщений"),
    (ids!(privacy_calls), PrivacyKey::Calls, "Звонки"),
    (ids!(privacy_invites), PrivacyKey::Invites, "Группы и каналы"),
    (ids!(privacy_about), PrivacyKey::About, "О себе"),
];

const OPTIONS: [(&[LiveId], PrivacyOption); 3] = [
    (ids!(all), PrivacyOption::Everyone),
    (ids!(contacts), PrivacyOption::Contacts),
    (ids!(nobody), PrivacyOption::Nobody),
];

const NOTIFY_ROWS: [(&[LiveId], NotifyScope, &str); 3] = [
    (ids!(notify_users), NotifyScope::Users, "Личные"),
    (ids!(notify_chats), NotifyScope::Chats, "Группы"),
    (ids!(notify_broadcasts), NotifyScope::Broadcasts, "Каналы"),
];

const AUTO_SCOPES: [&[LiveId]; 3] = [ids!(auto_direct), ids!(auto_groups), ids!(auto_channels)];
const AUTO_ROWS: [(&[LiveId], &str); 4] = [
    (ids!(auto_photo), "Фото"),
    (ids!(auto_video), "Видео"),
    (ids!(auto_file), "Файлы"),
    (ids!(auto_voice), "Голосовые и кружки"),
];

#[derive(Default)]
pub(super) struct AccountUi {
    privacy: Vec<(PrivacyKey, PrivacyRule)>,
    /// `None` until loaded, then in the order of [`NotifyScope::ALL`].
    notify: Option<[NotifyDefault; 3]>,
    notify_requested: bool,
    privacy_page: bool,
    autoload: Option<napas_core::storage::Autoload>,
    auto_scope: usize,
}

impl ChatUi {
    /// The account default of the chat's type; Telegram's own until loaded.
    pub(super) fn notify_default(&self, channel: &EntityId) -> NotifyDefault {
        let kind = self.snapshot.channels.iter().find(|item| &item.id == channel).map(|item| &item.kind);
        let scope = match kind {
            Some(ChannelKind::Direct) => NotifyScope::Users,
            Some(ChannelKind::Announcement) => NotifyScope::Broadcasts,
            _ => NotifyScope::Chats,
        };
        self.account.notify.map_or_else(NotifyDefault::default, |all| all[scope as usize])
    }

    /// Muted by the chat's own setting, or by its type's default when it has none.
    pub(super) fn chat_muted(&self, channel: &EntityId, now: i64) -> bool {
        match self.telegram_dialogs.get(channel).map(|state| state.mute_until) {
            Some(until) if until != napas_telegram::DialogState::MUTE_DEFAULT => i64::from(until) > now,
            // A topic without its own state follows its forum.
            None if let Some((forum, _)) = split_topic(channel) => self.chat_muted(&forum, now),
            _ => self.notify_default(channel).muted,
        }
    }

    /// Loads the defaults once per account, so notifications follow them from the start.
    pub(super) fn load_notify_defaults(&mut self) {
        if self.account.notify.is_none() && !self.account.notify_requested {
            self.account.notify_requested = self.send(Request::AccountSettings(Edit::LoadNotify));
        }
    }
}

impl App {
    pub(super) fn account_settings_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        for (button, page) in [
            (ids!(settings_privacy), Edit::LoadPrivacy),
            (ids!(settings_notifications), Edit::LoadNotify),
            (ids!(settings_autoload), Edit::LoadAutoload),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                self.open_account_settings(cx, page);
                return true;
            }
        }
        if self.ui.button(cx, ids!(account_back)).clicked(actions) {
            self.show_account_page(cx, false);
            return true;
        }
        if !self.ui.view(cx, ids!(account_page)).visible() {
            return false;
        }
        if self.ui.view(cx, ids!(autoload_rows)).visible() {
            for (scope, button) in AUTO_SCOPES.into_iter().enumerate() {
                if self.ui.button(cx, button).clicked(actions) {
                    self.chat.account.auto_scope = scope;
                    self.render_overlays(cx);
                    return true;
                }
            }
            let Some(mut rules) = self.chat.account.autoload else {
                return false;
            };
            for (i, (id, _)) in AUTO_ROWS.into_iter().enumerate() {
                let row = self.ui.widget(cx, id);
                let rule = &mut rules.0[self.chat.account.auto_scope][i];
                if row.button(cx, ids!(enabled)).clicked(actions) {
                    rule.enabled = !rule.enabled;
                } else if row.button(cx, ids!(limit)).clicked(actions) {
                    rule.max_mb = match rule.max_mb {
                        None => Some(1),
                        Some(1) => Some(5),
                        Some(5) => Some(15),
                        Some(15) => Some(50),
                        _ => None,
                    };
                } else {
                    continue;
                }
                self.account_request(cx, Edit::SetAutoload(rules), "Сохраняю…");
                return true;
            }
            return false;
        }
        for (row, key, _) in PRIVACY_ROWS {
            let row = self.ui.widget(cx, row);
            for (button, option) in OPTIONS {
                if row.button(cx, button).clicked(actions) {
                    let account = &self.chat.account;
                    let current = account.privacy.iter().find(|(k, _)| *k == key).map(|(_, rule)| rule.option);
                    if current.is_some_and(|current| current != option) {
                        self.account_request(cx, Edit::SetPrivacy(key, option), "Сохраняю…");
                    }
                    return true;
                }
            }
        }
        for (row, scope, _) in NOTIFY_ROWS {
            let Some(value) = self.chat.account.notify.map(|all| all[scope as usize]) else { break };
            let row = self.ui.widget(cx, row);
            let changed = if row.button(cx, ids!(sound)).clicked(actions) {
                NotifyDefault { muted: !value.muted, ..value }
            } else if row.button(cx, ids!(preview)).clicked(actions) {
                NotifyDefault { previews: !value.previews, ..value }
            } else {
                continue;
            };
            self.account_request(cx, Edit::SetNotify(scope, changed), "Сохраняю…");
            return true;
        }
        false
    }

    fn open_account_settings(&mut self, cx: &mut Cx, edit: Edit) {
        let privacy = matches!(edit, Edit::LoadPrivacy);
        self.ui
            .view(cx, ids!(autoload_rows))
            .set_visible(cx, matches!(edit, Edit::LoadAutoload));
        self.chat.account.privacy_page = privacy;
        self.ui.view(cx, ids!(settings_home)).set_visible(cx, false);
        self.ui
            .view(cx, ids!(settings_folders))
            .set_visible(cx, false);
        self.ui.view(cx, ids!(account_page)).set_visible(cx, true);
        self.ui
            .view(cx, ids!(privacy_rows))
            .set_visible(cx, privacy);
        self.ui
            .view(cx, ids!(notify_rows))
            .set_visible(cx, matches!(edit, Edit::LoadNotify));
        self.account_request(cx, edit, "Загружаю…");
        self.render_overlays(cx);
    }

    fn account_request(&mut self, cx: &mut Cx, edit: Edit, text: &str) {
        if !self.chat.is_telegram() {
            self.settings_status(cx, "Доступно только в Telegram");
        } else if self.queue_telegram_action(cx, Request::AccountSettings(edit)) {
            self.settings_status(cx, text);
        }
    }

    fn settings_status(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(account_status)).set_text(cx, text);
        self.ui.widget(cx, ids!(modal)).redraw(cx);
    }

    /// Fills the open page and gives its title; `None` while it is closed.
    pub(super) fn render_account_settings(&self, cx: &mut Cx) -> Option<&'static str> {
        if !self.ui.view(cx, ids!(account_page)).visible() {
            return None;
        }
        let account = &self.chat.account;
        if self.ui.view(cx, ids!(autoload_rows)).visible() {
            for (scope, button) in AUTO_SCOPES.into_iter().enumerate() {
                set_selected(
                    cx,
                    self.ui.button(cx, button),
                    account.auto_scope == scope,
                    Animate::No,
                );
            }
            for (i, (id, name)) in AUTO_ROWS.into_iter().enumerate() {
                let row = self.ui.widget(cx, id);
                row.label(cx, ids!(name)).set_text(cx, name);
                let Some(rules) = account.autoload else {
                    continue;
                };
                let rule = rules.0[account.auto_scope][i];
                let enabled = row.button(cx, ids!(enabled));
                enabled.set_text(cx, if rule.enabled { "Вкл." } else { "Выкл." });
                set_selected(cx, enabled, rule.enabled, Animate::No);
                let limit = rule
                    .max_mb
                    .map_or_else(|| "Без ограничений".to_string(), |mb| format!("{mb} МБ"));
                row.button(cx, ids!(limit)).set_text(cx, &limit);
            }
            return Some("Автозагрузка медиа");
        }
        for (row, key, name) in PRIVACY_ROWS {
            let row = self.ui.widget(cx, row);
            row.label(cx, ids!(name)).set_text(cx, name);
            let rule = account.privacy.iter().find(|(k, _)| *k == key).map(|(_, rule)| *rule);
            for (button, option) in OPTIONS {
                let on = rule.is_some_and(|rule| rule.option == option);
                set_selected(cx, row.button(cx, button), on, Animate::No);
            }
            row.label(cx, ids!(except)).set_text(cx, &rule.map(exceptions).unwrap_or_default());
        }
        for (row, scope, name) in NOTIFY_ROWS {
            let row = self.ui.widget(cx, row);
            row.label(cx, ids!(name)).set_text(cx, name);
            let value = account.notify.map(|all| all[scope as usize]);
            set_selected(
                cx,
                row.button(cx, ids!(sound)),
                value.is_some_and(|v| !v.muted),
                Animate::No,
            );
            set_selected(
                cx,
                row.button(cx, ids!(preview)),
                value.is_some_and(|v| v.previews),
                Animate::No,
            );
        }
        Some(if account.privacy_page {
            "Конфиденциальность"
        } else {
            "Уведомления и звуки"
        })
    }

    pub(super) fn account_settings_response(
        &mut self,
        cx: &mut Cx,
        result: Result<AccountSettings, String>,
    ) {
        let account = &mut self.chat.account;
        match result {
            Ok(AccountSettings::Autoload(rules)) => {
                account.autoload = Some(rules);
                self.settings_status(cx, "");
                self.chat
                    .post_previews
                    .retain(|_, preview| preview.is_some());
                self.chat
                    .preview_order
                    .retain(|id| self.chat.post_previews.contains_key(id));
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
            }
            Ok(AccountSettings::Privacy(rules)) => {
                for (key, rule) in rules {
                    match account.privacy.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 = rule,
                        None => account.privacy.push((key, rule)),
                    }
                }
                self.settings_status(cx, "");
            }
            Ok(AccountSettings::Notify(values)) => {
                let all = account.notify.get_or_insert_default();
                for (scope, value) in values {
                    all[scope as usize] = value;
                }
                self.settings_status(cx, "");
                // Badges and mute marks of chats that follow the defaults.
                self.refresh_chat(cx);
            }
            Err(error) => {
                account.notify_requested = account.notify.is_some();
                self.settings_status(cx, &format!("Не удалось: {error}"));
            }
        }
        self.render_overlays(cx);
    }
}

/// "+2 −1": how many people and chats are let in and kept out beside the main option.
fn exceptions(rule: PrivacyRule) -> String {
    let mut parts = Vec::new();
    if rule.allowed > 0 {
        parts.push(format!("+{}", rule.allowed));
    }
    if rule.denied > 0 {
        parts.push(format!("−{}", rule.denied));
    }
    parts.join(" ")
}
