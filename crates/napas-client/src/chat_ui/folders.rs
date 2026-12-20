//! Telegram folders: managed in the settings box, filled from a chat's
//! right-click menu in the list.

use super::*;
use napas_telegram::FolderEdit;

/// Folder slots of the settings box and of a chat's "Добавить в папку" page.
/// Telegram allows 10 folders (20 with Premium); more are listed only in the rail.
pub(super) const SETTINGS_FOLDERS: [&[LiveId]; 8] = [
    ids!(sfolder_0), ids!(sfolder_1), ids!(sfolder_2), ids!(sfolder_3),
    ids!(sfolder_4), ids!(sfolder_5), ids!(sfolder_6), ids!(sfolder_7),
];
pub(super) const DIALOG_FOLDERS: [&[LiveId]; 8] = [
    ids!(dfolder_0), ids!(dfolder_1), ids!(dfolder_2), ids!(dfolder_3),
    ids!(dfolder_4), ids!(dfolder_5), ids!(dfolder_6), ids!(dfolder_7),
];

impl ChatUi {
    /// Custom folders this account may edit (shared chat lists are read-only).
    pub(super) fn editable_folders(&self) -> impl Iterator<Item = &napas_telegram::DialogFolder> {
        self.folders.iter().filter(|folder| !folder.shared).take(SETTINGS_FOLDERS.len())
    }

    pub(super) fn folder_has(&self, folder: i32, id: &EntityId) -> bool {
        self.folders.iter().any(|item| {
            item.id == folder && (item.included.contains(id) || item.matching.contains(id))
        })
    }
}

impl App {
    pub(super) fn render_settings_folders(&self, cx: &mut Cx) {
        let chat = &self.chat;
        let mut folders = chat.editable_folders();
        for slot in SETTINGS_FOLDERS {
            let button = self.ui.button(cx, slot);
            let folder = folders.next();
            button.set_visible(cx, folder.is_some());
            if let Some(folder) = folder {
                button.set_text(cx, &folder.title);
                set_selected(cx, button, chat.settings_folder == Some(folder.id), Animate::No);
            }
        }
        let picked = chat
            .settings_folder
            .and_then(|id| chat.folders.iter().find(|folder| folder.id == id));
        self.ui.view(cx, ids!(folder_editor)).set_visible(cx, picked.is_some());
        if let Some(folder) = picked {
            self.ui
                .button(cx, ids!(folder_up))
                .set_enabled(cx, chat.folder_neighbor(folder.id, true).is_some());
            self.ui
                .button(cx, ids!(folder_down))
                .set_enabled(cx, chat.folder_neighbor(folder.id, false).is_some());
            self.ui.button(cx, ids!(folder_delete)).set_text(
                cx,
                if chat.confirm_folder_delete { "Нажмите ещё раз" } else { "Удалить папку" },
            );
        }
    }

    pub(super) fn settings_folder_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let ids: Vec<i32> = self.chat.editable_folders().map(|folder| folder.id).collect();
        for (slot, id) in SETTINGS_FOLDERS.into_iter().zip(ids) {
            if self.ui.button(cx, slot).clicked(actions) {
                let title = self.chat.folders.iter().find(|f| f.id == id).map(|f| f.title.clone());
                self.chat.settings_folder = Some(id);
                self.chat.confirm_folder_delete = false;
                self.ui
                    .text_input(cx, ids!(folder_title))
                    .set_text(cx, title.as_deref().unwrap_or(""));
                self.render_overlays(cx);
                return true;
            }
        }
        if self.ui.button(cx, ids!(folder_create)).clicked(actions) {
            let Some(channel) = self.chat.channel.clone() else {
                self.status(cx, "Откройте чат: новая папка начинается с него");
                return true;
            };
            let input = self.ui.text_input(cx, ids!(folder_new_name));
            if self.submit_folder(cx, FolderEdit::Create(input.text().trim().to_owned(), channel)) {
                input.set_text(cx, "");
            }
            return true;
        }
        let Some(folder) = self
            .chat
            .settings_folder
            .and_then(|id| self.chat.folders.iter().find(|folder| folder.id == id))
        else {
            return false;
        };
        let (id, old) = (folder.id, folder.title.clone());
        for (button, up) in [(ids!(folder_up), true), (ids!(folder_down), false)] {
            if self.ui.button(cx, button).clicked(actions)
                && let Some((a, b)) = self.chat.folder_neighbor(id, up)
            {
                self.queue_telegram_action(cx, Request::SwapFolders(a, b));
                return true;
            }
        }
        if self.ui.button(cx, ids!(folder_read)).clicked(actions) {
            let unread = self.chat.unread_in_folder(TelegramFolder::Custom(id));
            if unread.is_empty() {
                self.status(cx, "В папке нет непрочитанных");
            } else {
                self.queue_telegram_action(cx, Request::MarkFolderRead(unread));
            }
            return true;
        }
        let change = if self.ui.button(cx, ids!(folder_rename)).clicked(actions) {
            FolderEdit::Rename(id, old, self.ui.text_input(cx, ids!(folder_title)).text())
        } else if self.ui.button(cx, ids!(folder_delete)).clicked(actions) {
            if !self.chat.confirm_folder_delete {
                self.chat.confirm_folder_delete = true;
                self.render_overlays(cx);
                return true;
            }
            FolderEdit::Delete(id, old)
        } else {
            return false;
        };
        let deleted = matches!(change, FolderEdit::Delete(..));
        if self.submit_folder(cx, change) && deleted {
            self.chat.settings_folder = None;
            self.chat.confirm_folder_delete = false;
            if self.chat.folder == TelegramFolder::Custom(id) {
                self.chat.folder = TelegramFolder::All;
                self.refresh_chat(cx);
            }
            self.render_overlays(cx);
        }
        true
    }

    pub(super) fn submit_folder(&self, cx: &mut Cx, change: FolderEdit) -> bool {
        if let FolderEdit::Create(name, _) | FolderEdit::Rename(_, _, name) = &change
            && !(1..=12).contains(&name.trim().chars().count())
        {
            self.status(cx, "Введите название от 1 до 12 символов");
            return false;
        }
        self.queue_telegram_action(cx, Request::EditFolder(change))
    }
}
