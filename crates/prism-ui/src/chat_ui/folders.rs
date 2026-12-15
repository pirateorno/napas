use super::*;
use prism_telegram::{DialogFolder, FolderEdit};

pub(super) struct Editor {
    id: i32,
    original: String,
    deleting: bool,
}

impl App {
    pub(super) fn render_folder_editor(&self, cx: &mut Cx, selected: Option<&DialogFolder>) {
        let editable = selected.filter(|item| !item.shared);
        self.ui
            .button(cx, ids!(folder_edit))
            .set_visible(cx, editable.is_some());
        let editor = self.chat.folder_editor.as_ref().filter(|edit| {
            self.chat.is_telegram()
                && self.chat.query.is_empty()
                && editable.is_some_and(|item| edit.id == item.id && edit.original == item.title)
        });
        self.ui
            .view(cx, ids!(folder_editor))
            .set_visible(cx, editor.is_some());
        let Some(editor) = editor else { return };
        self.ui
            .view(cx, ids!(folder_rename_row))
            .set_visible(cx, !editor.deleting);
        self.ui
            .view(cx, ids!(folder_delete_row))
            .set_visible(cx, editor.deleting);
        self.ui
            .button(cx, ids!(folder_delete))
            .set_visible(cx, !editor.deleting);
        let member = self.ui.button(cx, ids!(folder_member));
        let channel = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|item| self.chat.channel.as_ref() == Some(&item.id));
        member.set_visible(cx, !editor.deleting && channel.is_some());
        if let Some(channel) = channel {
            let action = if self.folder_contains(&channel.id) {
                "Убрать"
            } else {
                "Добавить"
            };
            member.set_text(
                cx,
                &format!("{action} «{}»", shorten_label(&channel.name, 18)),
            );
        }
    }

    fn folder_contains(&self, id: &EntityId) -> bool {
        let TelegramFolder::Custom(folder) = self.chat.folder else {
            return false;
        };
        self.chat.folders.iter().any(|item| {
            item.id == folder && (item.included.contains(id) || item.matching.contains(id))
        })
    }

    pub(super) fn folder_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.chat.query.is_empty() {
            return false;
        }
        if self.chat.dialog_options
            && self.chat.remove_dialog.is_none()
            && self.ui.button(cx, ids!(folder_create)).clicked(actions)
            && let Some(channel) = self.chat.channel.clone()
        {
            let input = self.ui.text_input(cx, ids!(folder_new_name));
            let name = input.text();
            if self.submit_folder(cx, FolderEdit::Create(name, channel)) {
                input.set_text(cx, "");
                self.chat.dialog_options = false;
                self.refresh_chat(cx);
            }
            return true;
        }
        let TelegramFolder::Custom(id) = self.chat.folder else {
            return false;
        };
        let Some(folder) = self
            .chat
            .folders
            .iter()
            .find(|folder| folder.id == id && !folder.shared)
        else {
            return false;
        };
        if self.ui.button(cx, ids!(folder_edit)).clicked(actions) {
            self.ui
                .text_input(cx, ids!(folder_title))
                .set_text(cx, &folder.title);
            self.chat.folder_editor = Some(Editor {
                id,
                original: folder.title.clone(),
                deleting: false,
            });
            self.refresh_chat(cx);
            return true;
        }
        let Some(editor) = &self.chat.folder_editor else {
            return false;
        };
        if editor.id != id || editor.original != folder.title {
            self.chat.folder_editor = None;
            return false;
        }
        if self.ui.button(cx, ids!(folder_cancel)).clicked(actions) {
            self.chat.folder_editor = None;
            self.refresh_chat(cx);
            return true;
        }
        let old = editor.original.clone();
        let change = if editor.deleting {
            if !self
                .ui
                .button(cx, ids!(folder_delete_confirm))
                .clicked(actions)
            {
                return false;
            }
            FolderEdit::Delete(id, old)
        } else if self.ui.button(cx, ids!(folder_delete)).clicked(actions) {
            self.chat.folder_editor = Some(Editor {
                id,
                original: old,
                deleting: true,
            });
            self.refresh_chat(cx);
            return true;
        } else if self.ui.button(cx, ids!(folder_rename)).clicked(actions) {
            FolderEdit::Rename(id, old, self.ui.text_input(cx, ids!(folder_title)).text())
        } else if self.ui.button(cx, ids!(folder_member)).clicked(actions)
            && let Some(channel) = self.chat.channel.clone()
        {
            let include = !self.folder_contains(&channel);
            FolderEdit::Membership(id, old, channel, include)
        } else {
            return false;
        };
        if self.submit_folder(cx, change) {
            self.chat.folder_editor = None;
            self.refresh_chat(cx);
        }
        true
    }

    fn submit_folder(&self, cx: &mut Cx, change: FolderEdit) -> bool {
        if let FolderEdit::Create(name, _) | FolderEdit::Rename(_, _, name) = &change
            && !(1..=12).contains(&name.trim().chars().count())
        {
            self.status(cx, "Введите название от 1 до 12 символов");
            return false;
        }
        self.queue_telegram_action(cx, Request::EditFolder(change))
    }
}
