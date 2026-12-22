use super::*;
use napas_telegram::{GalleryPage, GalleryTab};

const TABS: [(&[LiveId], Option<GalleryTab>); 4] = [
    (ids!(gallery_info), None),
    (ids!(gallery_media), Some(GalleryTab::Media)),
    (ids!(gallery_files), Some(GalleryTab::Files)),
    (ids!(gallery_links), Some(GalleryTab::Links)),
];

#[derive(Default)]
pub(super) struct Gallery {
    pub(super) tab: Option<GalleryTab>,
    revision: u64,
    next: Option<i32>,
    rows: Vec<Entry>,
}

enum Entry {
    Message(ChatMessage),
    Link(String),
}

impl App {
    pub(super) fn select_gallery(&mut self, cx: &mut Cx, tab: Option<GalleryTab>) {
        for (key, mode) in TABS {
            set_selected(cx, self.ui.button(cx, key), mode == tab, Animate::No);
        }
        self.chat.gallery = Gallery {
            revision: self.chat.gallery.revision + 1,
            tab,
            next: Some(0),
            rows: Vec::new(),
        };
        self.ui
            .view(cx, ids!(profile_scroll))
            .set_visible(cx, tab.is_none());
        self.ui
            .view(cx, ids!(gallery_panel))
            .set_visible(cx, tab.is_some());
        let list = self.ui.portal_list(cx, ids!(gallery_list));
        list.set_first_id_and_scroll(0, 0.0);
        list.redraw(cx);
        self.load_gallery(cx);
    }

    fn load_gallery(&mut self, cx: &mut Cx) {
        let Some(channel) = self.profile_channel() else {
            return;
        };
        let g = &mut self.chat.gallery;
        let Some(tab) = g.tab else { return };
        let Some(offset) = g.next.take() else { return };
        let request = Request::Gallery(g.revision, channel, tab, offset);
        let status = if self.chat.send(request) {
            "Загрузка…"
        } else {
            "Очередь занята"
        };
        self.ui.label(cx, ids!(gallery_status)).set_text(cx, status);
    }

    pub(super) fn gallery_response(
        &mut self,
        cx: &mut Cx,
        revision: u64,
        page: Option<GalleryPage>,
    ) {
        if self.profile_channel().is_none() || self.chat.gallery.revision != revision {
            return;
        }
        let g = &mut self.chat.gallery;
        let status = self.ui.label(cx, ids!(gallery_status));
        let Some(page) = page else {
            status.set_text(cx, "Не удалось загрузить. Выберите вкладку ещё раз.");
            return;
        };
        g.next = page.next;
        for row in page.rows {
            match g.tab {
                Some(GalleryTab::Links) => g
                    .rows
                    .extend(markdown::web_links(&row.message.body).map(Entry::Link)),
                Some(GalleryTab::Files) if telegram_document(&row).is_some() => {
                    g.rows.push(Entry::Message(row))
                }
                Some(GalleryTab::Media)
                    if video_kind(&row.message).is_some()
                        || row
                            .message
                            .attachments
                            .iter()
                            .any(|file| file.id.remote.ends_with(":photo")) =>
                {
                    g.rows.push(Entry::Message(row))
                }
                _ => {}
            }
        }
        status.set_text(
            cx,
            if g.rows.is_empty() && g.next.is_none() {
                "Пока ничего нет"
            } else {
                ""
            },
        );
        self.ui.portal_list(cx, ids!(gallery_list)).redraw(cx);
    }

    pub(super) fn draw_gallery(&mut self, cx: &mut Cx2d, scope: &mut Scope, list: &mut PortalList) {
        let g = &self.chat.gallery;
        let count = g.rows.len();
        list.set_item_range(cx, 0, count);
        let mut end = count == 0;
        while let Some(i) = list.next_visible_item(cx) {
            let Some(entry) = g.rows.get(i) else { continue };
            end |= i + 1 == count;
            let item = list.item(cx, i, id!(GalleryRow));
            let mut image = None;
            let title = match entry {
                Entry::Link(url) => url.as_str(),
                Entry::Message(row) => {
                    let m = &row.message;
                    if self.chat.media_hidden(m) {
                        "Показать спойлер"
                    } else if g.tab == Some(GalleryTab::Files) {
                        telegram_document(row).map_or("Файл", |f| f.filename.as_str())
                    } else {
                        if !self.chat.post_previews.contains_key(&m.id)
                            && self.chat.pending_previews.len() < 6
                            && !self.chat.pending_previews.contains(&m.id)
                            && self.chat.send(Request::PostPreview(
                                self.chat.photo_generation,
                                m.channel.clone(),
                                m.id.clone(),
                                None,
                                spoiler_id(m),
                                Some(super::rows::autoload_media(row)),
                            ))
                        {
                            self.chat.pending_previews.insert(m.id.clone());
                        }
                        image = self
                            .chat
                            .post_previews
                            .get(&m.id)
                            .and_then(Option::as_ref)
                            .and_then(|p| p.photo.as_ref())
                            .map(|p| &p.texture);
                        if video_kind(m).is_some() {
                            "Видео"
                        } else {
                            "Фото"
                        }
                    }
                }
            };
            post_image(cx, &item, ids!(gallery_thumb), image);
            let label = item.widget(cx, ids!(gallery_title));
            set_content(cx, label, &title.chars().take(96).collect::<String>());
            item.draw_all(cx, scope);
        }
        if end && g.next.is_some() {
            self.load_gallery(cx);
        }
    }

    pub(super) fn gallery_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        for (key, tab) in TABS {
            if self.ui.button(cx, key).clicked(actions) {
                self.select_gallery(cx, tab);
                return true;
            }
        }
        for (i, item) in self
            .ui
            .portal_list(cx, ids!(gallery_list))
            .items_with_actions(actions)
        {
            if !item.button(cx, ids!(gallery_open)).clicked(actions) {
                continue;
            }
            match self.chat.gallery.rows.get(i) {
                Some(Entry::Link(url)) => {
                    let url = url.clone();
                    self.close_modal(cx);
                    self.open_web_link(cx, &url);
                }
                Some(Entry::Message(row)) => {
                    let row = row.clone();
                    let m = &row.message;
                    let revealed = spoiler_id(m);
                    if let Some(media) = revealed
                        && self.chat.media_hidden(m)
                    {
                        self.chat.media_reveals.insert(m.id.clone(), media);
                        self.chat.post_previews.remove(&m.id);
                        self.chat.preview_order.retain(|id| id != &m.id);
                        self.ui.portal_list(cx, ids!(gallery_list)).redraw(cx);
                    } else if self.chat.gallery.tab == Some(GalleryTab::Files) {
                        #[cfg(not(target_os = "android"))]
                        if let Some(file) = telegram_document(&row) {
                            self.save_telegram_file(
                                cx,
                                &m.channel,
                                &m.id,
                                &file.filename,
                                revealed,
                            );
                        }
                        #[cfg(target_os = "android")]
                        self.ui
                            .label(cx, ids!(gallery_status))
                            .set_text(cx, "Сохранение файлов недоступно");
                    } else {
                        let texture = self
                            .chat
                            .post_previews
                            .get(&m.id)
                            .and_then(Option::as_ref)
                            .and_then(|p| p.photo.as_ref())
                            .map(|p| p.texture.clone());
                        if let Some(kind) = video_kind(m) {
                            self.open_video(cx, &row, kind, texture, revealed);
                        } else {
                            self.show_photo(cx, &row, texture, revealed, Vec::new());
                        }
                    }
                }
                None => continue,
            }
            return true;
        }
        false
    }
}
