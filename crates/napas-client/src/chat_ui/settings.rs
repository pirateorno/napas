//! The one settings screen: sections on the left, the picked page on the right.
//! It is a page of the home screen, like the music one: opening a chat leaves it.

use super::*;
use crate::skin::{self, Skin};

const MENU_PREFS: [(&[LiveId], u8); 4] = [
    (ids!(menu_translate_on), crate::menu_prefs::TRANSLATE),
    (ids!(menu_remind_on), crate::menu_prefs::REMIND),
    (ids!(menu_debug_on), crate::menu_prefs::DEBUG),
    (ids!(own_right_on), crate::menu_prefs::OWN_RIGHT),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsPage {
    Look,
    Startup,
    Vault,
    Storage,
    Personas,
    #[cfg(feature = "telegram")]
    Profile,
    #[cfg(feature = "telegram")]
    Notifications,
    #[cfg(feature = "telegram")]
    Privacy,
    #[cfg(feature = "telegram")]
    Autoload,
    #[cfg(feature = "telegram")]
    Folders,
    #[cfg(feature = "telegram")]
    Contacts,
    #[cfg(feature = "telegram")]
    Sessions,
}

const APP_PAGES: [(SettingsPage, &[LiveId], &[LiveId], &str); 5] = [
    (SettingsPage::Look, ids!(tab_look), ids!(page_look), "Оформление"),
    (SettingsPage::Startup, ids!(tab_start), ids!(page_start), "Запуск и уведомления"),
    (SettingsPage::Vault, ids!(tab_vault), ids!(page_vault), "Сейф"),
    (SettingsPage::Storage, ids!(tab_storage), ids!(page_storage), "Хранилище"),
    (SettingsPage::Personas, ids!(tab_persona), ids!(page_persona), "Персоны"),
];

/// Three of these share `account_page`, which shows its own rows.
#[cfg(feature = "telegram")]
const TELEGRAM_PAGES: [(SettingsPage, &[LiveId], &[LiveId], &str); 7] = [
    (SettingsPage::Profile, ids!(settings_profile), ids!(own_profile_form), "Мой аккаунт"),
    (SettingsPage::Notifications, ids!(settings_notifications), ids!(account_page), "Уведомления и звуки"),
    (SettingsPage::Privacy, ids!(settings_privacy), ids!(account_page), "Конфиденциальность"),
    (SettingsPage::Autoload, ids!(settings_autoload), ids!(account_page), "Автозагрузка медиа"),
    (SettingsPage::Folders, ids!(settings_folders_open), ids!(settings_folders), "Папки"),
    (SettingsPage::Contacts, ids!(settings_contacts), ids!(settings_contacts_page), "Контакты"),
    (SettingsPage::Sessions, ids!(settings_sessions), ids!(settings_sessions_page), "Активные сеансы"),
];
#[cfg(not(feature = "telegram"))]
const TELEGRAM_PAGES: [(SettingsPage, &[LiveId], &[LiveId], &str); 0] = [];

impl App {
    pub(crate) fn open_settings(&mut self, cx: &mut Cx, page: SettingsPage) {
        #[cfg(feature = "telegram")]
        self.close_profile(cx);
        if self.chat.settings.is_none() {
            let (from_home, from_board) = (self.chat.home, self.chat.home && self.chat.board.open);
            self.show_home(cx, true);
            self.chat.settings_from_home = from_home;
            self.chat.settings_from_board = from_board;
        }
        self.chat.settings = Some(page);
        #[cfg(feature = "telegram")]
        {
            self.chat.settings_folder = None;
            self.chat.confirm_folder_delete = false;
            self.load_settings_page(cx, page);
            if page == SettingsPage::Storage {
                self.load_storage(cx);
            }
        }
        self.refresh_screen(cx);
        self.refresh_chat(cx);
        self.render_settings(cx);
    }

    /// Back to where the settings were opened from.
    pub(crate) fn close_settings(&mut self, cx: &mut Cx) {
        if self.chat.settings_from_board {
            self.show_board(cx);
        } else {
            self.show_home(cx, self.chat.settings_from_home);
        }
    }

    /// Ctrl+, opens the settings, Escape closes them.
    pub(crate) fn settings_key_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let Event::KeyDown(key) = event else { return false };
        if key.key_code == KeyCode::Comma && key.modifiers.control {
            if self.chat.settings.is_none() {
                self.open_settings(cx, SettingsPage::Look);
            }
            return true;
        }
        if key.key_code == KeyCode::Escape && self.chat.settings.is_some() {
            self.close_settings(cx);
            return true;
        }
        false
    }

    pub(crate) fn settings_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(settings_open)).clicked(actions) {
            self.open_settings(cx, SettingsPage::Look);
            return true;
        }
        if self.chat.settings.is_none() {
            return false;
        }
        if self.ui.button(cx, ids!(settings_close)).clicked(actions) {
            self.close_settings(cx);
            return true;
        }
        if self.ui.button(cx, ids!(open_folder)).clicked(actions) {
            let folder = self.persona_directory();
            open_link(cx, &folder.display().to_string());
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.ui.button(cx, ids!(vacuum)).clicked(actions) {
            self.vacuum_storage(cx);
            return true;
        }
        for (id, pref) in MENU_PREFS {
            if let Some(on) = self.ui.check_box(cx, id).changed(actions) {
                crate::menu_prefs::set(pref, on);
                self.mark_skin(cx);
                return true;
            }
        }
        for (page, tab, ..) in APP_PAGES.into_iter().chain(TELEGRAM_PAGES) {
            if self.ui.button(cx, tab).clicked(actions) {
                self.open_settings(cx, page);
                return true;
            }
        }
        #[cfg(feature = "telegram")]
        return self.own_profile_actions(cx, actions)
            || self.settings_folder_actions(cx, actions)
            || self.account_actions(cx, actions)
            || self.account_settings_actions(cx, actions);
        #[cfg(not(feature = "telegram"))]
        false
    }

    pub(crate) fn render_settings(&self, cx: &mut Cx) {
        let Some(open) = self.chat.settings else { return };
        let telegram = self.chat.is_telegram();
        self.ui.label(cx, ids!(settings_telegram_hint)).set_visible(cx, !telegram);
        for (page, tab, view, title) in APP_PAGES.into_iter().chain(TELEGRAM_PAGES) {
            set_selected(cx, self.ui.button(cx, tab), page == open, Animate::No);
            self.ui.view(cx, view).set_visible(cx, false);
            if page == open {
                self.ui.label(cx, ids!(settings_title)).set_text(cx, title);
            }
        }
        for (_, tab, ..) in TELEGRAM_PAGES {
            self.ui.button(cx, tab).set_visible(cx, telegram);
        }
        // After the loop: pages that share a view must not hide each other.
        if let Some((_, _, view, _)) = APP_PAGES.into_iter().chain(TELEGRAM_PAGES).find(|(page, ..)| *page == open) {
            self.ui.view(cx, view).set_visible(cx, true);
        }
        self.mark_skin(cx);
        #[cfg(feature = "telegram")]
        {
            self.render_settings_folders(cx);
            self.render_settings_header(cx);
            self.render_account_settings(cx);
        }
        self.ui.view(cx, ids!(settings_screen)).redraw(cx);
    }

    /// Asks for the archive's size. The worker answers in order, so this answer also means that
    /// no compaction is left running: only then the button works again.
    #[cfg(feature = "telegram")]
    fn load_storage(&mut self, cx: &mut Cx) {
        self.ui.view(cx, ids!(storage_telegram)).set_visible(cx, true);
        let asked = self.chat.send(Request::ArchiveSize);
        self.ui.button(cx, ids!(vacuum)).set_enabled(cx, !asked);
        self.ui.label(cx, ids!(vacuum_status)).set_text(
            cx,
            "Возвращает диску место, оставшееся после удалений. Сообщения не удаляются.",
        );
        self.ui.label(cx, ids!(archive_size)).set_text(
            cx,
            if asked { "Вычисляю размер…" } else { "Размер неизвестен. Откройте страницу ещё раз" },
        );
    }

    #[cfg(feature = "telegram")]
    fn vacuum_storage(&mut self, cx: &mut Cx) {
        let sent = self.chat.send(Request::Vacuum);
        self.ui.button(cx, ids!(vacuum)).set_enabled(cx, !sent);
        self.ui.label(cx, ids!(vacuum_status)).set_text(
            cx,
            if sent { "Сжимаю… Telegram может ненадолго замереть" } else { "Сейчас не получилось. Повторите чуть позже" },
        );
    }

    /// Answers for the storage page, whichever service is open. True: nobody else needs it.
    #[cfg(feature = "telegram")]
    pub(super) fn storage_response(&mut self, cx: &mut Cx, response: &Response) -> bool {
        let response: &Response = match response {
            Response::Telegram(response) => response,
            response => response,
        };
        match response {
            Response::ArchiveSize(result) => {
                let limit = napas_core::storage::ARCHIVE_LIMIT >> 30;
                let text = match result {
                    Ok(bytes) => format!("{} из {limit} ГиБ", file_size(*bytes)),
                    Err(error) => format!("Размер неизвестен · {error}. Предел {limit} ГиБ"),
                };
                self.ui.label(cx, ids!(archive_size)).set_text(cx, &text);
            }
            Response::Vacuumed(result) => {
                let text = match result {
                    Ok(()) => "База сжата".to_string(),
                    Err(error) => format!("Не сжато · {error}"),
                };
                self.ui.label(cx, ids!(vacuum_status)).set_text(cx, &text);
            }
            // Clearing the cache restarts the Telegram worker, and a compaction in its queue is lost.
            Response::Cache(_) | Response::TelegramAccount(_) => {
                if self.chat.settings == Some(SettingsPage::Storage) {
                    self.load_storage(cx);
                }
                return false;
            }
            _ => return false,
        }
        self.ui.button(cx, ids!(vacuum)).set_enabled(cx, true);
        self.ui.view(cx, ids!(storage_telegram)).redraw(cx);
        true
    }

    /// Marks the style, mode and weather in use.
    pub(crate) fn mark_skin(&self, cx: &mut Cx) {
        let (kind, dark, weather) = (skin::current(), skin::is_dark(), skin::weather());
        for (id, on) in [
            (ids!(skin_glass), kind == Skin::Glass),
            (ids!(skin_retro), kind == Skin::Retro),
            (ids!(skin_aero), kind == Skin::Aero),
            (ids!(skin_plain), kind == Skin::Plain),
            (ids!(skin_dark), dark),
            (ids!(skin_light), !dark),
            (ids!(weather_none), weather == 0.0),
            (ids!(weather_snow), weather == 1.0),
            (ids!(weather_rain), weather == 2.0),
        ] {
            set_selected(cx, self.ui.button(cx, id), on, Animate::No);
        }
        for (id, pref) in MENU_PREFS {
            let (toggle, on) = (self.ui.check_box(cx, id), crate::menu_prefs::on(pref));
            toggle.set_active(cx, on, Animate::No);
            toggle.set_text(if on { "Вкл" } else { "Выкл" });
        }
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn storage_page_asks_the_archive_size_and_shows_refusals() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let (send, requests) = std::sync::mpsc::sync_channel(8);
    app.chat.outgoing = Some(send);
    app.open_settings(&mut cx, SettingsPage::Storage);
    assert!(requests.try_iter().any(|request| matches!(request, Request::ArchiveSize)));
    let text = |app: &App, cx: &Cx, id: &[LiveId]| app.ui.label(cx, id).text();

    assert!(app.storage_response(&mut cx, &Response::ArchiveSize(Ok(2048))));
    assert_eq!(text(&app, &cx, ids!(archive_size)), "2.0 КиБ из 5 ГиБ");
    app.vacuum_storage(&mut cx);
    assert!(matches!(requests.try_recv(), Ok(Request::Vacuum)));
    // Signed out: the reason is on the page, wrapped like any Telegram answer.
    let refusal = Response::Telegram(Box::new(Response::Vacuumed(Err("Telegram не подключён".into()))));
    assert!(app.storage_response(&mut cx, &refusal));
    assert!(text(&app, &cx, ids!(vacuum_status)).contains("Telegram не подключён"));

    // The cache answer goes on to its own label, and the page asks anew.
    assert!(!app.storage_response(&mut cx, &Response::Cache(Ok(0))));
    assert!(matches!(requests.try_recv(), Ok(Request::ArchiveSize)));
}
