//! Message context menu, quick reactions, forwarding and the detail overlay.

use super::*;
use crate::menu_prefs;

impl ChatUi {
    pub(super) fn can_delete_message(&self, row: &ChatMessage) -> bool {
        if self.owned(&row.message.author) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.is_telegram() && row.deleted_at_ms.is_none() {
            return self.dialog_state(&Self::moderated_group(&row.message.channel)).can_delete_messages;
        }
        false
    }
}

impl App {
    /// The open popup of the send button or the "+".
    fn composer_menu(&self, cx: &Cx) -> Option<ViewRef> {
        [ids!(send_options), ids!(attach_options)]
            .into_iter()
            .map(|id| self.ui.view(cx, id))
            .find(|menu| menu.visible())
    }

    #[cfg(feature = "telegram")]
    fn open_composer_menu(&mut self, cx: &mut Cx, send: bool) {
        // Aligned to the composer's edge, 8 px above the button.
        let (anchor, menu) = if send { (ids!(send), ids!(send_options)) } else { (ids!(attach_open), ids!(attach_options)) };
        let rows = if send { 4 } else { 3 + usize::from(self.can_create_poll()) };
        let rect = self.ui.widget(cx, anchor).area().clipped_rect(cx);
        let x = if send { rect.pos.x + rect.size.x - 240.0 } else { rect.pos.x };
        let menu = self.ui.view(cx, menu);
        if let Some(mut view) = menu.borrow_mut() {
            view.walk.abs_pos = Some(dvec2(x, rect.pos.y - (12 + 36 * rows) as f64 - 8.0));
        }
        menu.set_visible(cx, true);
        self.ui.redraw(cx);
    }

    #[cfg(feature = "telegram")]
    pub(super) fn composer_menu_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        for (id, send) in [(ids!(send_more), true), (ids!(attach_open), false)] {
            if self.ui.button(cx, id).clicked(actions) {
                self.open_composer_menu(cx, send);
                return true;
            }
        }
        false
    }

    pub(crate) fn message_menu_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        #[cfg(feature = "telegram")]
        if self.calendar_event(cx, event) {
            return true;
        }
        match event {
            Event::MouseDown(mouse) => {
                #[cfg(feature = "telegram")]
                for (anchors, menu, send) in [
                    ([ids!(send), ids!(send_more)], ids!(send_options), true),
                    ([ids!(attach_open), ids!(attach_open)], ids!(attach_options), false),
                ] {
                    let menu = self.ui.view(cx, menu);
                    let over = anchors.into_iter().any(|id| area_contains(cx, self.ui.widget(cx, id).area(), mouse.abs));
                    if menu.visible() {
                        if area_contains(cx, menu.area(), mouse.abs) {
                            self.ui.widget(cx, ids!(message_overlay)).handle_event(
                                cx,
                                event,
                                &mut Scope::empty(),
                            );
                            return true;
                        }
                        menu.set_visible(cx, false);
                        self.ui.redraw(cx);
                        // The second press on the button only closes its menu.
                        if over {
                            return true;
                        }
                    } else if over && mouse.button.is_secondary() && self.can_compose_telegram() {
                        self.open_composer_menu(cx, send);
                        return true;
                    }
                }
                if self
                    .chat
                    .message_menu
                    .as_ref()
                    .is_some_and(|menu| menu.bounds.contains(mouse.abs))
                {
                    if mouse.button.is_primary() {
                        self.ui.widget(cx, ids!(message_overlay)).handle_event(
                            cx,
                            event,
                            &mut Scope::empty(),
                        );
                    }
                    return true;
                }
                self.dismiss_message_menu(cx);
                if mouse.button.is_primary()
                    && !self.chat.selected.is_empty()
                    && let Some(message) = self.chat.message_areas.iter().find_map(|(id, area)| {
                        area_contains(cx, *area, mouse.abs).then(|| id.clone())
                    })
                {
                    self.toggle_selected(cx, message.clone());
                    self.chat.right_press = Some(RightPress {
                        message,
                        primary: true,
                        inside: false,
                        at: mouse.abs,
                        base: self.chat.selected.clone(),
                        dragging: false,
                    });
                    return true;
                }
                let primary = mouse.button.is_primary();
                if !(mouse.button.is_secondary() || primary)
                    || !self.ui.view(cx, ids!(chat_root)).visible()
                    || !self.chat.query.is_empty()
                    || !area_contains(cx, self.ui.portal_list(cx, ids!(chat)).area(), mouse.abs)
                    || area_contains(cx, self.ui.view(cx, ids!(chat_top)).area(), mouse.abs)
                    || area_contains(cx, self.ui.view(cx, ids!(chat_footer)).area(), mouse.abs)
                {
                    return false;
                }
                let hit = self.chat.message_areas.iter().find_map(|(id, area)| {
                    area_contains(cx, *area, mouse.abs).then(|| id.clone())
                });
                let inside = hit.is_some();
                let list = self.ui.portal_list(cx, ids!(chat)).area().clipped_rect(cx);
                // The right edge is the scroll bar.
                let beside = primary && mouse.abs.x < list.pos.x + list.size.x - 14.0;
                let Some(message) = hit.or_else(|| beside.then(|| self.message_beside(cx, mouse.abs.y)).flatten())
                else {
                    return false;
                };
                self.chat.right_press = Some(RightPress {
                    message,
                    primary,
                    inside,
                    at: mouse.abs,
                    base: self.chat.selected.clone(),
                    dragging: false,
                });
                // A left press still reaches links, buttons and text.
                !primary
            }
            Event::MouseMove(mouse) if self.chat.right_press.is_some() => {
                let mut under = self.chat.message_areas.iter().find_map(|(id, area)| {
                    area_contains(cx, *area, mouse.abs).then(|| id.clone())
                });
                let press = self.chat.right_press.as_ref().unwrap();
                let primary = press.primary;
                if primary {
                    under = under.or_else(|| self.message_beside(cx, mouse.abs.y));
                }
                if !press.dragging {
                    let near = (mouse.abs - press.at).length() < 6.0;
                    let own_text = press.inside && under.as_ref().is_none_or(|id| *id == press.message);
                    if near || (primary && own_text) {
                        return !primary;
                    }
                    if primary {
                        // Drops the text selection the drag began with.
                        cx.set_key_focus(Area::Empty);
                    }
                }
                self.chat.right_press.as_mut().unwrap().dragging = true;
                if let Some(under) = under {
                    let press = self.chat.right_press.as_ref().unwrap();
                    let selected = drag_range(&self.chat.rows, &press.message, &under, &press.base);
                    if selected != self.chat.selected {
                        self.chat.selected = selected;
                        self.refresh_selection(cx);
                        self.refresh_chat(cx);
                    }
                }
                true
            }
            Event::MouseUp(mouse)
                if mouse.button.is_primary() && self.chat.right_press.as_ref().is_some_and(|press| press.primary) =>
            {
                self.chat.right_press = None;
                // The widget under the press still has to see the button come up.
                false
            }
            Event::MouseUp(mouse) if mouse.button.is_secondary() && self.chat.right_press.is_some() => {
                let press = self.chat.right_press.take().unwrap();
                if !press.dragging {
                    let workspace = self.ui.view(cx, ids!(workspace)).area();
                    if workspace.is_valid(cx) {
                        self.show_message_menu(cx, &press.message, press.at, workspace.clipped_rect(cx));
                    }
                }
                true
            }
            Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                if let Some(menu) = self.composer_menu(cx) {
                    menu.set_visible(cx, false);
                    return true;
                }
                if self.dismiss_message_menu(cx) {
                    return true;
                }
                if !self.chat.selected.is_empty() {
                    self.clear_selection(cx);
                    return true;
                }
                false
            }
            Event::MouseUp(_) | Event::MouseMove(_) if self.composer_menu(cx).is_some() =>
            {
                // The right button that opened the menu must not pick an item on release.
                if !matches!(event, Event::MouseUp(up) if !up.button.is_primary()) {
                    self.ui
                        .widget(cx, ids!(message_overlay))
                        .handle_event(cx, event, &mut Scope::empty());
                }
                matches!(event, Event::MouseUp(_))
            }
            Event::MouseUp(mouse) if self.chat.message_menu.is_some() => {
                if mouse.button.is_primary() {
                    self.ui.widget(cx, ids!(message_overlay)).handle_event(
                        cx,
                        event,
                        &mut Scope::empty(),
                    );
                }
                true
            }
            Event::Scroll(_)
            | Event::WindowLostFocus(_)
            | Event::Background
            | Event::WindowGeomChange(_) => {
                self.dismiss_message_menu(cx);
                false
            }
            _ => false,
        }
    }

    /// The message level with `y`, for a pointer in the empty space beside the bubbles.
    fn message_beside(&self, cx: &Cx, y: f64) -> Option<EntityId> {
        let gap = |area: &Area| {
            let rect = area.is_valid(cx).then(|| area.clipped_rect(cx)).filter(|rect| rect.size.y > 0.0)?;
            Some((rect.pos.y - y).max(y - rect.pos.y - rect.size.y).max(0.0))
        };
        let areas = self.chat.message_areas.iter();
        areas.filter_map(|(id, area)| Some((gap(area)?, id))).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id)| id.clone())
    }

    pub(crate) fn show_message_menu(
        &mut self,
        cx: &mut Cx,
        message: &EntityId,
        cursor: DVec2,
        workspace: Rect,
    ) {
        self.layout_message_menu(cx, message, cursor, workspace, true);
    }

    fn layout_message_menu(
        &mut self,
        cx: &mut Cx,
        message: &EntityId,
        cursor: DVec2,
        workspace: Rect,
        main: bool,
    ) {
        let Some((index, row)) = self
            .chat
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| &row.message.id == message)
        else {
            return;
        };
        // TextFlow clears the selection when the menu takes keyboard focus.
        let selected = self
            .ui
            .portal_list(cx, ids!(chat))
            .get_item(index)
            .and_then(|(_, item)| {
                item.html(cx, ids!(message))
                    .borrow()
                    .map(|html| html.text_flow.selected_text())
            })
            .unwrap_or_default();
        let own = self.chat.owned(&row.message.author);
        let busy = self.chat.pending.contains_key(message) || self.chat.saving.contains(message);
        let deleted = row.deleted_at_ms.is_some();
        let telegram = self.chat.is_telegram();
        let translate = self.chat.can_translate(row);
        #[cfg(feature = "telegram")]
        let moderate = self
            .chat
            .can_moderate(&row.message.channel, &row.message.author);
        #[cfg(not(feature = "telegram"))]
        let moderate = false;
        let shown = [
            (ids!(menu_reply), main),
            (
                ids!(menu_quote),
                main && telegram
                    && !busy
                    && !deleted
                    && !self.chat.read_only()
                    && !selected.trim().is_empty(),
            ),
            (ids!(menu_copy), main),
            (ids!(menu_debug), main && menu_prefs::on(menu_prefs::DEBUG)),
            (ids!(menu_forward), main && telegram),
            (ids!(menu_board), main && !busy),
            (ids!(menu_select), main && !deleted),
            (ids!(menu_remind), main && telegram && !busy && !deleted && menu_prefs::on(menu_prefs::REMIND)),
            (ids!(remind_20), !main),
            (ids!(remind_60), !main),
            (ids!(remind_180), !main),
            (ids!(remind_tomorrow), !main),
            (ids!(menu_pin), main && telegram),
            (ids!(menu_edit), main && own),
            (ids!(menu_translate), main && translate),
            (ids!(menu_history), main && row.has_edits),
            (ids!(menu_members), main && moderate),
            (ids!(menu_delete), main && self.chat.can_delete_message(row)),
        ];
        let rows = shown.iter().filter(|(_, visible)| *visible).count() as f64;
        #[cfg(feature = "telegram")]
        let quick = main
            && telegram
            && !busy
            && !deleted
            && !self.chat.pending_reactions.contains(message);
        #[cfg(not(feature = "telegram"))]
        let quick = false;
        let quick_height = if quick { 40.0 } else { 0.0 };
        let size = dvec2(
            208.0,
            quick_height + 16.0 + rows * 32.0 + (rows - 1.0) * 4.0,
        );
        let bounds = message_menu_bounds(workspace, cursor, size);
        let quick_reactions = self.ui.view(cx, ids!(quick_reactions));
        quick_reactions.set_visible(cx, quick);
        if let Some(mut view) = quick_reactions.borrow_mut() {
            view.walk.abs_pos = Some(bounds.pos);
            view.walk.width = Size::Fixed(bounds.size.x);
        }
        #[cfg(feature = "telegram")]
        if quick {
            for (button, emoji) in QUICK_REACTIONS {
                set_selected(
                    cx,
                    self.ui.button(cx, button),
                    reaction_chosen(row, emoji),
                    Animate::No,
                );
            }
        }
        let menu = self.ui.view(cx, ids!(message_menu));
        if let Some(mut view) = menu.borrow_mut() {
            view.walk.abs_pos = Some(bounds.pos + dvec2(0.0, quick_height));
            view.walk.width = Size::Fixed(bounds.size.x);
            view.walk.height = Size::Fixed((bounds.size.y - quick_height).max(0.0));
        }
        for (id, visible) in shown {
            self.ui.button(cx, id).set_visible(cx, visible);
        }
        self.ui
            .button(cx, ids!(menu_reply))
            .set_enabled(cx, !busy && !deleted && !self.chat.read_only());
        self.ui
            .button(cx, ids!(menu_copy))
            .set_enabled(cx, !row.message.body.trim().is_empty());
        #[cfg(feature = "telegram")]
        if telegram {
            let pinned = self
                .chat
                .pinned
                .as_ref()
                .is_some_and(|pinned| &pinned.message.id == message);
            let pin = self.ui.button(cx, ids!(menu_pin));
            pin.set_text(
                cx,
                if pinned {
                    "Открепить"
                } else {
                    "Закрепить"
                },
            );
            pin.set_enabled(cx, !busy && (pinned || !deleted));
            self.ui
                .button(cx, ids!(menu_forward))
                .set_enabled(cx, !busy && !deleted);
        }
        self.ui
            .button(cx, ids!(menu_edit))
            .set_enabled(cx, !busy && !deleted && !self.chat.read_only());
        self.ui.button(cx, ids!(menu_delete)).set_enabled(cx, !busy);
        self.chat.message_menu = Some(MessageMenu {
            selected,
            message: message.clone(),
            bounds,
        });
        menu.set_visible(cx, true);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    pub(crate) fn dismiss_message_menu(&mut self, cx: &mut Cx) -> bool {
        if self.chat.message_menu.take().is_none() {
            return false;
        }
        self.ui.view(cx, ids!(message_menu)).set_visible(cx, false);
        self.ui
            .view(cx, ids!(quick_reactions))
            .set_visible(cx, false);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        true
    }

    pub(crate) fn toggle_selected(&mut self, cx: &mut Cx, message: EntityId) {
        if !self.chat.selected.remove(&message) {
            self.chat.selected.insert(message);
        }
        self.refresh_selection(cx);
    }

    pub(crate) fn clear_selection(&mut self, cx: &mut Cx) {
        if !self.chat.selected.is_empty() {
            self.chat.selected.clear();
            self.refresh_selection(cx);
        }
    }

    /// The picked rows in chat order.
    fn selected_rows(&self) -> Vec<ChatMessage> {
        self.chat.rows.iter().filter(|row| self.chat.selected.contains(&row.message.id)).cloned().collect()
    }

    fn refresh_selection(&mut self, cx: &mut Cx) {
        let rows = self.selected_rows();
        let count = rows.len();
        self.ui.view(cx, ids!(selection_bar)).set_visible(cx, count > 0);
        self.ui.label(cx, ids!(selection_count)).set_text(cx, &format!("Выбрано: {count}"));
        let deletable = rows.iter().any(|row| {
            row.deleted_at_ms.is_none() && self.chat.can_delete_message(row)
        });
        self.ui.button(cx, ids!(selection_delete)).set_visible(cx, deletable);
        let forward = self.chat.is_telegram() && rows.iter().all(|row| row.deleted_at_ms.is_none());
        self.ui.button(cx, ids!(selection_forward)).set_visible(cx, forward);
        self.ui.redraw(cx);
    }

    /// The selection bar's buttons.
    pub(crate) fn selection_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.chat.selected.is_empty() {
            return false;
        }
        if self.ui.button(cx, ids!(selection_cancel)).clicked(actions) {
            self.clear_selection(cx);
            return true;
        }
        let rows = self.selected_rows();
        if self.ui.button(cx, ids!(selection_copy)).clicked(actions) {
            let text: Vec<_> = rows
                .iter()
                .map(|row| markdown::plain_text(&row.message.body).trim_end_matches('\n').to_owned())
                .filter(|text| !text.trim().is_empty())
                .collect();
            cx.copy_to_clipboard(&text.join("\n\n"));
            self.status(cx, &format!("Скопировано сообщений: {}", text.len()));
            self.clear_selection(cx);
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.ui.button(cx, ids!(selection_forward)).clicked(actions) {
            if let Some(first) = rows.first() {
                let ids = rows.iter().map(|row| row.message.id.clone()).collect();
                self.open_forward_picker(cx, first.message.channel.clone(), ids);
            }
            return true;
        }
        if self.ui.button(cx, ids!(selection_delete)).clicked(actions) {
            let mut failed = false;
            let deletable: Vec<_> = rows.into_iter()
                .filter(|row| row.deleted_at_ms.is_none() && self.chat.can_delete_message(row))
                .collect();
            for row in deletable {
                let id = row.message.id.clone();
                if self.chat.send(Request::Delete(id.clone(), row.message.channel)) {
                    self.chat.saving.insert(id.clone());
                    if matches!(&self.chat.compose, Some(Compose::Edit(target) | Compose::Reply(target)) if *target == id) {
                        self.cancel_compose(cx);
                    }
                } else {
                    failed = true;
                }
            }
            if failed {
                self.status(cx, "Не все удаления поставлены в очередь");
            }
            self.clear_selection(cx);
            self.refresh_chat(cx);
            return true;
        }
        false
    }

    pub(crate) fn clear_message_pointer(&mut self, cx: &mut Cx) {
        self.chat.message_areas.clear();
        self.clear_selection(cx);
        self.dismiss_message_menu(cx);
        self.close_edit_history(cx);
        #[cfg(feature = "telegram")]
        {
            self.close_dialog_menu(cx);
            self.close_forward_picker(cx);
            self.close_lightbox(cx);
        }
    }

    pub(crate) fn close_edit_history(&mut self, cx: &mut Cx) {
        self.chat.edit_history_revision += 1;
        self.ui.view(cx, ids!(edit_history)).set_visible(cx, false);
        self.ui.label(cx, ids!(edit_history_body)).set_text(cx, "");
    }

    fn begin_quote(&mut self, cx: &mut Cx, id: EntityId, fragment: (String, i32)) {
        self.cancel_compose(cx);
        self.ui.label(cx, ids!(compose_title)).set_text(
            cx,
            &format!(
                "Цитата: {}",
                fragment.0.chars().take(100).collect::<String>()
            ),
        );
        self.chat.compose = Some(Compose::Reply(id));
        self.chat.quote = Some(fragment);
        self.ui.text_input(cx, ids!(draft)).set_key_focus(cx);
        self.refresh_chat(cx);
    }

    pub(crate) fn message_menu_action(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if let Some(id) = self.chat.quote_source.clone() {
            if self.ui.button(cx, ids!(quote_cancel)).clicked(actions) {
                self.cancel_compose(cx);
                return true;
            }
            if self.ui.button(cx, ids!(quote_apply)).clicked(actions) {
                let input = self.ui.text_input(cx, ids!(quote_source));
                let selection = input.selection();
                let fragment = self
                    .chat
                    .rows
                    .iter()
                    .find(|row| row.message.id == id)
                    .and_then(|row| {
                        let original = row
                            .extras
                            .original_text
                            .as_deref()
                            .unwrap_or(&row.message.body);
                        if input.text() != original {
                            return None;
                        }
                        quote_fragment(original, selection.anchor.index, selection.cursor.index)
                    });
                if let Some(fragment) = fragment {
                    self.begin_quote(cx, id, fragment);
                } else {
                    self.status(cx, "Выделите текст, не меняя исходное сообщение");
                }
                return true;
            }
        }
        #[cfg(feature = "telegram")]
        if self.moderation_clicked(cx, actions) {
            return true;
        }
        let Some(menu) = &self.chat.message_menu else {
            return false;
        };
        let message = &menu.message;
        #[cfg(feature = "telegram")]
        if self.ui.button(cx, ids!(menu_remind)).clicked(actions) {
            let bounds = menu.bounds;
            self.layout_message_menu(cx, &message.clone(), bounds.pos, bounds, false);
            return true;
        }
        #[cfg(feature = "telegram")]
        if let Some(delay) = super::reminders::choice(&self.ui, cx, actions) {
            self.set_reminder(cx, message.clone(), delay);
            self.dismiss_message_menu(cx);
            return true;
        }
        let quote = self.ui.button(cx, ids!(menu_quote)).clicked(actions);
        let selected = quote.then(|| menu.selected.clone());
        let reply = self.ui.button(cx, ids!(menu_reply)).clicked(actions);
        let copy = self.ui.button(cx, ids!(menu_copy)).clicked(actions);
        let debug = self.ui.button(cx, ids!(menu_debug)).clicked(actions);
        let translate = self.ui.button(cx, ids!(menu_translate)).clicked(actions);
        let history = self.ui.button(cx, ids!(menu_history)).clicked(actions);
        let edit = self.ui.button(cx, ids!(menu_edit)).clicked(actions);
        let delete = self.ui.button(cx, ids!(menu_delete)).clicked(actions);
        let pin = self.ui.button(cx, ids!(menu_pin)).clicked(actions);
        let forward = self.ui.button(cx, ids!(menu_forward)).clicked(actions);
        let select = self.ui.button(cx, ids!(menu_select)).clicked(actions);
        let board = self.ui.button(cx, ids!(menu_board)).clicked(actions);
        #[cfg(feature = "telegram")]
        let reaction = QUICK_REACTIONS
            .into_iter()
            .find(|(button, _)| self.ui.button(cx, button).clicked(actions))
            .map(|(_, emoji)| emoji);
        #[cfg(not(feature = "telegram"))]
        let reaction: Option<&str> = None;
        if !(reply
            || quote
            || copy
            || debug
            || translate
            || history
            || edit
            || delete
            || pin
            || forward
            || select
            || board
            || reaction.is_some())
        {
            return false;
        }
        let row = self
            .chat
            .rows
            .iter()
            .find(|row| &row.message.id == message)
            .cloned();
        self.dismiss_message_menu(cx);
        let Some(row) = row else { return true };
        if board {
            self.pin_message(cx, &row);
            return true;
        }
        #[cfg(feature = "telegram")]
        if let Some(emoji) = reaction {
            self.toggle_reaction(cx, &row, emoji);
            return true;
        }
        if let Some(selected) = selected {
            let original = row
                .extras
                .original_text
                .as_deref()
                .unwrap_or(&row.message.body);
            let id = row.message.id;
            if !selected.trim().is_empty()
                && let Some(start) = original.find(&selected)
                && original.rfind(&selected) == Some(start)
                && let Some(fragment) = quote_fragment(original, start, start + selected.len())
            {
                self.begin_quote(cx, id, fragment);
            } else {
                self.cancel_compose(cx);
                self.chat.quote_source = Some(id);
                self.ui
                    .text_input(cx, ids!(quote_source))
                    .set_text(cx, original);
                self.ui.view(cx, ids!(quote_picker)).set_visible(cx, true);
            }
            return true;
        }
        if debug {
            cx.copy_to_clipboard(&debug_dump(&row));
            return true;
        }
        if select {
            self.toggle_selected(cx, row.message.id);
            return true;
        }
        let translate = translate && self.chat.can_translate(&row);
        let delete = delete && self.chat.can_delete_message(&row);
        let id = row.message.id;
        if copy {
            cx.copy_to_clipboard(markdown::plain_text(&row.message.body).trim_end_matches('\n'));
            return true;
        }
        if translate || (history && row.has_edits) {
            let revision = self.chat.edit_history_revision + 1;
            let (request, title) = match translate {
                #[cfg(feature = "telegram")]
                true => (
                    Request::Translate(revision, row.message.channel, id),
                    "Перевод на русский",
                ),
                _ => (Request::MessageEdits(revision, id), "История правок"),
            };
            if self.chat.send(request) {
                self.ui
                    .label(cx, ids!(message_detail_title))
                    .set_text(cx, title);
                self.chat.edit_history_revision = revision;
                self.ui
                    .label(cx, ids!(edit_history_body))
                    .set_text(cx, "Загружаю…");
                self.ui
                    .view(cx, ids!(edit_history_scroll))
                    .set_scroll_pos(cx, dvec2(0.0, 0.0));
                self.ui.view(cx, ids!(edit_history)).set_visible(cx, true);
            } else {
                self.status(cx, "Не удалось поставить загрузку в очередь");
            }
            return true;
        }
        if (row.deleted_at_ms.is_some() || self.chat.read_only()) && (reply || edit) {
            return true;
        }
        if self.chat.pending.contains_key(&id) || self.chat.saving.contains(&id) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && (pin || forward) {
            let channel = row.message.channel;
            if pin
                && self
                    .chat
                    .pinned
                    .as_ref()
                    .is_some_and(|pinned| pinned.message.id == id)
            {
                self.queue_telegram_action(
                    cx,
                    Request::Unpin {
                        channel,
                        message: id,
                    },
                );
            } else if row.deleted_at_ms.is_none() {
                if pin {
                    self.queue_telegram_action(
                        cx,
                        Request::Pin {
                            channel,
                            message: id,
                            notify: false,
                        },
                    );
                } else {
                    self.open_forward_picker(cx, channel, vec![id]);
                }
            }
            return true;
        }
        if reply {
            self.cancel_compose(cx);
            self.chat.compose = Some(Compose::Reply(id));
            self.ui
                .label(cx, ids!(compose_title))
                .set_text(cx, &format!("Ответ: {}", preview(&row.message.body)));
        } else if edit && self.chat.owned(&row.message.author) {
            #[cfg(feature = "telegram")]
            if self.chat.is_telegram() {
                self.cancel_compose(cx);
                if self
                    .chat
                    .send(Request::EditText(id.clone(), row.message.channel))
                {
                    self.chat.edit_loading = Some(id);
                    self.status(cx, "Загружаю текст сообщения…");
                } else {
                    self.status(cx, "Не удалось поставить загрузку в очередь");
                }
                return true;
            }
            self.begin_edit(cx, id, &row.message.body);
        } else if delete {
            if self
                .chat
                .send(Request::Delete(id.clone(), row.message.channel))
            {
                self.chat.saving.insert(id.clone());
                if matches!(&self.chat.compose, Some(Compose::Edit(target) | Compose::Reply(target)) if *target == id)
                {
                    self.cancel_compose(cx);
                }
            } else {
                self.status(cx, "Не удалось поставить удаление в очередь");
            }
        }
        self.refresh_chat(cx);
        true
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn toggle_reaction(&mut self, cx: &mut Cx, row: &ChatMessage, emoji: &str) {
        let message = &row.message.id;
        if !self.chat.is_telegram()
            || row.deleted_at_ms.is_some()
            || self.chat.pending.contains_key(message)
            || self.chat.saving.contains(message)
            || self.chat.pending_reactions.contains(message)
        {
            return;
        }
        if self.chat.send(Request::ToggleReaction {
            channel: row.message.channel.clone(),
            message: message.clone(),
            emoji: emoji.into(),
            add: !reaction_chosen(row, emoji),
        }) {
            self.chat.pending_reactions.insert(message.clone());
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
        } else {
            self.status(cx, "Не удалось поставить реакцию в очередь");
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn show_reactions(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        reactions: Vec<napas_core::model::MessageReaction>,
    ) {
        if self.chat.channel.as_ref() == Some(channel)
            && let Some(row) = self
                .chat
                .rows
                .iter_mut()
                .find(|row| &row.message.id == id && row.deleted_at_ms.is_none())
        {
            row.reactions = reactions;
        }
    }
}

#[cfg(feature = "telegram")]
pub(crate) fn reaction_chosen(row: &ChatMessage, emoji: &str) -> bool {
    row.reactions.iter().any(|reaction| {
        reaction.chosen
            && reaction.emoji.trim_end_matches('\u{fe0f}') == emoji.trim_end_matches('\u{fe0f}')
    })
}

pub(crate) fn message_menu_bounds(workspace: Rect, cursor: DVec2, requested: DVec2) -> Rect {
    let size = dvec2(
        requested.x.min(workspace.size.x),
        requested.y.min(workspace.size.y),
    );
    let end = workspace.pos + workspace.size;
    let origin = cursor + dvec2(4.0, 4.0);
    let x = if origin.x + size.x > end.x {
        cursor.x - size.x - 4.0
    } else {
        origin.x
    };
    let y = if origin.y + size.y > end.y {
        cursor.y - size.y - 4.0
    } else {
        origin.y
    };
    Rect {
        pos: dvec2(
            x.clamp(workspace.pos.x, end.x - size.x),
            y.clamp(workspace.pos.y, end.y - size.y),
        ),
        size,
    }
}

/// The selection while a right drag runs from `from` to `to`: what was picked before plus
/// every message between them in chat order.
fn drag_range(rows: &[ChatMessage], from: &EntityId, to: &EntityId, base: &HashSet<EntityId>) -> HashSet<EntityId> {
    let index = |id: &EntityId| rows.iter().position(|row| &row.message.id == id);
    let mut selected = base.clone();
    if let (Some(a), Some(b)) = (index(from), index(to)) {
        selected.extend(rows[a.min(b)..=a.max(b)].iter().map(|row| row.message.id.clone()));
    }
    selected
}

#[cfg(test)]
#[test]
fn a_right_drag_selects_the_range_on_top_of_the_earlier_pick() {
    use napas_core::model::{ServiceId, UnifiedMessage};
    let id = |n: usize| EntityId { service: ServiceId("telegram".into()), remote: format!("m{n}") };
    let rows: Vec<_> = (0..5)
        .map(|n| ChatMessage {
            grouped_id: None,
            voice_waveform: None,
            voice_duration: None,
            message: UnifiedMessage { id: id(n), channel: id(99), author: id(98), sent_at_unix_ms: 0, body: String::new(), attachments: vec![] },
            reply_to: None,
            reply_preview: None,
            edited_at_ms: None,
            deleted_at_ms: None,
            has_edits: false,
            reactions: vec![],
            comments: None,
            extras: Default::default(),
        })
        .collect();
    let base = HashSet::from([id(0)]);
    // Upwards from 3 to 2, then the drag shrinks back to 3 only.
    assert_eq!(
        drag_range(&rows, &id(3), &id(2), &base),
        HashSet::from([id(0), id(2), id(3)])
    );
    assert_eq!(
        drag_range(&rows, &id(3), &id(3), &base),
        HashSet::from([id(0), id(3)])
    );
}

fn quote_fragment(original: &str, anchor: usize, cursor: usize) -> Option<(String, i32)> {
    let start = anchor.min(cursor);
    let selected = original.get(start..anchor.max(cursor))?;
    if selected.trim().is_empty() {
        return None;
    }
    Some((
        selected.to_owned(),
        original[..start].encode_utf16().count().try_into().ok()?,
    ))
}

#[test]
fn quote_uses_utf16_and_the_selected_occurrence() {
    let text = "да 😀 да";
    assert_eq!(
        quote_fragment(text, text.len(), text.rfind("да").unwrap()),
        Some(("да".into(), 6))
    );
    assert_eq!(quote_fragment(text, 0, 1), None);
    assert_eq!(quote_fragment(text, 0, 0), None);
}

/// Service fields of a message for bug reports: no text, only lengths, kinds and flags.
fn debug_dump(row: &ChatMessage) -> String {
    let extras = &row.extras;
    let attachments: Vec<String> = row
        .message
        .attachments
        .iter()
        .map(|file| {
            let scheme = file.url.split(':').next().unwrap_or("");
            format!("{{type: {:?}, size: {}, url: {scheme}:…}}", file.content_type, file.size_bytes)
        })
        .collect();
    format!(
        "id: {}\nchannel: {}\nbody: {} chars, empty: {}\ngrouped_id: {:?}\nvoice: {}\nreply_to: {}\n\
         attachments: [{}]\noriginal_text: {:?}\nquote: {}\npoll: {}\nbuttons: {}\n\
         forwarded: {}\ncomments: {:?}\ndeleted: {}\nedited: {}",
        row.message.id.remote,
        row.message.channel.remote,
        row.message.body.chars().count(),
        row.message.body.trim().is_empty(),
        row.grouped_id,
        row.voice_waveform.is_some(),
        row.reply_to.is_some(),
        attachments.join(", "),
        extras.original_text.as_ref().map(|text| text.chars().count()),
        extras.quote.is_some(),
        extras.poll.is_some(),
        extras.buttons.len(),
        extras.forwarded.as_ref().map_or("нет".to_owned(), |origin| format!(
            "name: {}, peer: {}",
            origin.name.is_some(),
            origin.peer.is_some()
        )),
        row.comments,
        row.deleted_at_ms.is_some(),
        row.edited_at_ms.is_some(),
    )
}
