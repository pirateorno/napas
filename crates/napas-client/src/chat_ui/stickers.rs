use super::*;
use napas_telegram::{PackSticker, StickerPack};

const TILES: [&[LiveId]; 3] = [ids!(sticker_a), ids!(sticker_b), ids!(sticker_c)];
enum GridRow {
    Heading(usize),
    Tiles(std::ops::Range<usize>),
}

const EMOJI: &str = "😀😃😄😁😆😅😂🤣😊😇🙂🙃😉😌😍🥰😘😗😙😚😋😛😝😜🤪🤨🧐🤓😎🥸🤩🥳😏😒😞😔😟😕🙁😣😖😫😩🥺😢😭😤😠😡🤬🤯😳🥵🥶😱😨😰😥😓🤗🤔🫣🤭🤫🤥😶😐😑😬🙄😯😦😧😮😲🥱😴🤤😪😵🤐🥴🤢🤮🤧😷🤒🤕🤑🤠😈👿🤡💩👻💀👽🤖🎃😺😸😹😻😼😽🙀😿😾👋🤚🖐✋👌🤌🤏🤞🤟🤘🤙👈👉👆👇👍👎✊👊🤛🤜👏🙌👐🤲🤝🙏💪🫶👀🧠💋💘💝💖💗💓💞💕💟❤🧡💛💚💙💜🖤🤍🤎💔🔥✨🌟🎉🎊🎁💯💢💥💫💦💨🐶🐱🐭🐹🐰🦊🐻🐼🐨🐯🦁🐮🐷🐸🐵🙈🙉🙊🐔🐧🐦🐤🦄🐝🌻🌹🌈🌞🌙🍎🍉🍒🍓🍕🍔🍟🍿🎂🍻🥂🎮🚀🚗✈🏠🏆⚽🎵💎✅❌❓";
const KEYS: [&[LiveId]; 7] = [
    ids!(emoji_0),
    ids!(emoji_1),
    ids!(emoji_2),
    ids!(emoji_3),
    ids!(emoji_4),
    ids!(emoji_5),
    ids!(emoji_6),
];

#[derive(Default, PartialEq, Copy, Clone)]
pub(super) enum Tab {
    #[default]
    Packs,
    Emoji,
    Gifs,
}

#[derive(Default)]
pub(super) struct Picker {
    pub(super) open: bool,
    pub(super) tab: Tab,
    revision: u64,
    packs: Vec<StickerPack>,
    pack: usize,
    items: Vec<PackSticker>,
    rows: Vec<GridRow>,
    next_pack: usize,
    loading: bool,
    pending: HashSet<i64>,
    previews: HashMap<i64, Option<Texture>>,
    order: std::collections::VecDeque<i64>,
}

impl Picker {
    // Reuse decoded textures across panel toggles, but retry failed loads.
    fn reset(&mut self) -> Self {
        let mut previews = std::mem::take(&mut self.previews);
        previews.retain(|_, texture| texture.is_some());
        let mut order = std::mem::take(&mut self.order);
        order.retain(|id| previews.contains_key(id));
        Self {
            revision: self.revision + 1,
            previews,
            order,
            ..Default::default()
        }
    }

    fn append_rows(&mut self, pack: usize, first: usize, end: usize) {
        if first == end {
            return;
        }
        if pack != self.pack {
            self.rows.push(GridRow::Heading(pack));
        }
        for start in (first..end).step_by(3) {
            self.rows.push(GridRow::Tiles(start..end.min(start + 3)));
        }
    }
    fn accepts(&self, revision: u64) -> bool {
        self.open && self.revision == revision
    }
}

impl App {
    pub(super) fn draw_emoji(&self, cx: &mut Cx2d, scope: &mut Scope, list: &mut PortalList) {
        let symbols: Vec<_> = EMOJI.chars().collect();
        list.set_item_range(cx, 0, symbols.len().div_ceil(KEYS.len()));
        while let Some(i) = list.next_visible_item(cx) {
            let row = list.item(cx, i, id!(EmojiRow));
            for (j, key) in KEYS.iter().enumerate() {
                let button = row.button(cx, key);
                let symbol = symbols.get(i * KEYS.len() + j);
                button.set_text(cx, &symbol.map(char::to_string).unwrap_or_default());
                button.set_enabled(cx, symbol.is_some());
            }
            row.draw_all(cx, scope);
        }
    }

    fn picker_tab(&mut self, cx: &mut Cx, tab: Tab) {
        self.clear_tiles(cx);
        let rev = self.chat.picker.revision + 1;
        self.chat.picker = Picker {
            open: true,
            tab,
            ..self.chat.picker.reset()
        };
        self.ui.view(cx, ids!(stickers)).set_visible(cx, true);
        self.ui
            .view(cx, ids!(emoji_panel))
            .set_visible(cx, tab == Tab::Emoji);
        self.ui
            .view(cx, ids!(picker_media))
            .set_visible(cx, tab != Tab::Emoji);
        for (key, mode) in [
            (ids!(tab_emoji), Tab::Emoji),
            (ids!(tab_packs), Tab::Packs),
            (ids!(tab_gifs), Tab::Gifs),
        ] {
            set_selected(cx, self.ui.button(cx, key), mode == tab, Animate::No);
        }
        self.refresh_chat(cx);
        let (title, request) = match tab {
            Tab::Emoji => return,
            Tab::Packs => ("Стикеры", Request::StickerPacks(rev)),
            Tab::Gifs => ("Сохранённые GIF", Request::SavedGifs(rev)),
        };
        self.ui.label(cx, ids!(pack_title)).set_text(cx, title);
        self.picker_status(
            cx,
            if self.chat.send(request) {
                "Загружаю…"
            } else {
                "Очередь занята"
            },
        );
    }

    pub(super) fn can_pick_sticker(&self) -> bool {
        self.can_compose_telegram() && !self.chat.schedule_open
    }

    pub(super) fn can_compose_telegram(&self) -> bool {
        self.chat.is_telegram()
            && !self.chat.home
            && self.chat.channel.is_some()
            && !self.chat.read_only()
            && self.chat.query.is_empty()
            && !matches!(self.chat.compose, Some(Compose::Edit(_)))
    }

    pub(super) fn close_stickers(&mut self, cx: &mut Cx) {
        if !self.chat.picker.open {
            return;
        }
        self.chat.picker = self.chat.picker.reset();
        self.ui.view(cx, ids!(stickers)).set_visible(cx, false);
        self.clear_tiles(cx);
    }

    fn clear_tiles(&mut self, cx: &mut Cx) {
        let list = self.ui.portal_list(cx, ids!(sticker_tiles));
        list.set_first_id_and_scroll(0, 0.0);
        list.redraw(cx);
    }

    fn picker_status(&self, cx: &mut Cx, text: &str) {
        let label = self.ui.label(cx, ids!(sticker_info));
        label.set_text(cx, text);
        label.set_visible(cx, !text.is_empty());
        for key in [ids!(pack_prev), ids!(pack_next)] {
            self.ui
                .button(cx, key)
                .set_visible(cx, self.chat.picker.packs.len() > 1);
        }
        self.ui.portal_list(cx, ids!(sticker_tiles)).redraw(cx);
        self.ui.view(cx, ids!(stickers)).redraw(cx);
    }

    fn load_pack(&mut self, cx: &mut Cx, index: usize) {
        self.clear_tiles(cx);
        let picker = &mut self.chat.picker;
        *picker = Picker {
            open: true,
            pack: index,
            next_pack: index,
            packs: std::mem::take(&mut picker.packs),
            ..picker.reset()
        };
        self.ui.label(cx, ids!(pack_title)).set_text(
            cx,
            &format!(
                "{} / {} · {}",
                index + 1,
                picker.packs.len(),
                picker.packs[index].title
            ),
        );
        self.fetch_next_pack(cx);
    }

    pub(super) fn fetch_next_pack(&mut self, cx: &mut Cx) {
        let p = &self.chat.picker;
        if p.loading || p.next_pack >= p.packs.len() {
            return;
        }
        let queued = self.chat.send(Request::PackStickers(
            p.revision,
            p.packs[p.next_pack].short_name.clone(),
        ));
        self.chat.picker.loading = queued;
        self.picker_status(
            cx,
            if queued {
                "Загружаю набор…"
            } else {
                "Очередь занята"
            },
        );
    }

    pub(super) fn draw_stickers(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        list: &mut PortalList,
    ) -> bool {
        let count = self.chat.picker.rows.len();
        list.set_item_range(cx, 0, count);
        let mut near_end = false;
        while let Some(i) = list.next_visible_item(cx) {
            let Some(entry) = self.chat.picker.rows.get(i) else {
                continue;
            };
            near_end |= i + 2 >= count;
            match entry {
                GridRow::Heading(pack) => {
                    let row = list.item(cx, i, id!(PackHeading));
                    let target = row.widget(cx, ids!(title));
                    set_content(cx, target, &self.chat.picker.packs[*pack].title);
                    row.draw_all(cx, scope);
                }
                GridRow::Tiles(range) => {
                    let range = range.clone();
                    let row = list.item(cx, i, id!(StickerRow));
                    for (j, key) in TILES.iter().enumerate() {
                        let tile = row.widget(cx, key);
                        let p = &self.chat.picker;
                        let Some(item) = p.items.get(range.clone()).and_then(|items| items.get(j))
                        else {
                            set_visibility(cx, tile, false);
                            continue;
                        };
                        set_visibility(cx, tile.clone(), true);
                        let id = item.id();
                        let preview = p.previews.get(&id);
                        post_image(
                            cx,
                            &tile,
                            ids!(sticker_art),
                            preview.and_then(Option::as_ref),
                        );
                        let target = tile.widget(cx, ids!(sticker_send));
                        set_content(
                            cx,
                            target,
                            match preview {
                                None => "…",
                                Some(None) => "×",
                                Some(Some(_)) => "",
                            },
                        );
                        if preview.is_none()
                            && p.pending.len() < 2
                            && !p.pending.contains(&id)
                            && self
                                .chat
                                .send(Request::PackPreview(p.revision, item.clone()))
                        {
                            self.chat.picker.pending.insert(id);
                        }
                    }
                    row.draw_all(cx, scope);
                }
            }
        }
        near_end
    }

    pub(super) fn sticker_response(&mut self, cx: &mut Cx, response: Response) {
        let picker = &mut self.chat.picker;
        match response {
            Response::StickerPacks(rev, result) if picker.accepts(rev) => match result {
                Ok(packs) if !packs.is_empty() => {
                    picker.packs = packs;
                    self.load_pack(cx, 0);
                }
                Ok(_) => self.picker_status(cx, "Нет установленных наборов"),
                Err(_) => self.picker_status(cx, "Не удалось получить наборы"),
            },
            Response::PackStickers(rev, result) if picker.accepts(rev) => {
                picker.loading = false;
                let pack = picker.next_pack;
                picker.next_pack += 1;
                let failed = result.is_err();
                let first = picker.items.len();
                picker.items.extend(result.unwrap_or_default());
                picker.append_rows(pack, first, picker.items.len());
                if first == picker.items.len() && picker.next_pack < picker.packs.len() {
                    self.fetch_next_pack(cx);
                } else {
                    let status = if !picker.items.is_empty() {
                        ""
                    } else if failed {
                        "Не удалось открыть набор"
                    } else if picker.tab == Tab::Gifs {
                        "Нет сохранённых GIF"
                    } else {
                        "Нет поддерживаемых стикеров"
                    };
                    self.picker_status(cx, status);
                }
            }
            Response::PackPreview(rev, id, image) if picker.accepts(rev) => {
                picker.pending.remove(&id);
                if picker
                    .previews
                    .insert(id, image.map(|im| im.into_new_texture(cx)))
                    .is_none()
                {
                    picker.order.push_back(id);
                }
                if picker.order.len() > 64
                    && let Some(old) = picker.order.pop_front()
                {
                    picker.previews.remove(&old);
                }
                self.ui.portal_list(cx, ids!(sticker_tiles)).redraw(cx);
            }
            _ => {}
        }
    }

    pub(super) fn sticker_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.can_pick_sticker() {
            return false;
        }
        if self.ui.button(cx, ids!(choose_sticker)).clicked(actions) {
            if self.chat.picker.open {
                self.close_stickers(cx);
            } else {
                self.picker_tab(cx, Tab::Packs);
            }
            return true;
        }
        let picker = &self.chat.picker;
        if !picker.open {
            return false;
        }
        for (key, tab) in [
            (ids!(tab_emoji), Tab::Emoji),
            (ids!(tab_packs), Tab::Packs),
            (ids!(tab_gifs), Tab::Gifs),
        ] {
            if self.ui.button(cx, key).clicked(actions) {
                self.picker_tab(cx, tab);
                return true;
            }
        }
        if picker.tab == Tab::Emoji {
            for (_, row) in self
                .ui
                .portal_list(cx, ids!(emoji_grid))
                .items_with_actions(actions)
            {
                for key in KEYS {
                    let button = row.button(cx, key);
                    if button.clicked(actions) {
                        let draft = self.ui.text_input(cx, ids!(draft));
                        let mut text = draft.text();
                        let selection = draft.selection();
                        let mut cursor = selection.start();
                        let symbol = button.text();
                        text.replace_range(cursor.index..selection.end().index, &symbol);
                        cursor.index += symbol.len();
                        draft.set_text(cx, &text);
                        draft.set_cursor(cx, cursor, false);
                        self.ui.widget(cx, ids!(draft)).set_key_focus(cx);
                        self.draft_changed(cx, &text);
                        return true;
                    }
                }
            }
        }
        let count = picker.packs.len();
        if self.ui.button(cx, ids!(stickers_close)).clicked(actions) {
            self.close_stickers(cx);
        } else if count > 1 && self.ui.button(cx, ids!(pack_prev)).clicked(actions) {
            self.load_pack(cx, (picker.pack + count - 1) % count);
        } else if count > 1 && self.ui.button(cx, ids!(pack_next)).clicked(actions) {
            self.load_pack(cx, (picker.pack + 1) % count);
        } else {
            for (i, row) in self
                .ui
                .portal_list(cx, ids!(sticker_tiles))
                .items_with_actions(actions)
            {
                let Some(GridRow::Tiles(range)) = picker.rows.get(i) else {
                    continue;
                };
                for (item, key) in picker.items[range.clone()].iter().zip(TILES) {
                    if row
                        .widget(cx, key)
                        .button(cx, ids!(sticker_send))
                        .clicked(actions)
                        && picker.previews.get(&item.id()).is_some_and(Option::is_some)
                    {
                        self.submit_message(
                            cx,
                            if item.is_gif() {
                                "[GIF]"
                            } else {
                                "[Стикер]"
                            },
                            Some(item.clone()),
                        );
                        return true;
                    }
                }
            }
            return false;
        }
        true
    }
}

#[test]
fn partial_row_does_not_steal_next_pack() {
    let mut p = Picker::default();
    p.append_rows(0, 0, 28);
    p.append_rows(1, 28, 32);
    assert!(matches!(&p.rows[9],GridRow::Tiles(r) if r.clone()==(27..28)));
    assert!(matches!(p.rows[10], GridRow::Heading(1)));
    assert!(matches!(&p.rows[11],GridRow::Tiles(r) if r.clone()==(28..31)));
}
