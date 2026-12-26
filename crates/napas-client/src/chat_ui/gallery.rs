use super::*;
use napas_telegram::{GalleryPage, GalleryTab};

/// The lines of the profile that open a list, with the word for one, a few and many.
const TABS: [(&[LiveId], GalleryTab, [&str; 3]); 8] = [
    (ids!(count_photos), GalleryTab::Photos, ["фотография", "фотографии", "фотографий"]),
    (ids!(count_videos), GalleryTab::Videos, ["видео"; 3]),
    (ids!(count_files), GalleryTab::Files, ["файл", "файла", "файлов"]),
    (ids!(count_audio), GalleryTab::Audio, ["аудиофайл", "аудиофайла", "аудиофайлов"]),
    (ids!(count_links), GalleryTab::Links, ["ссылка", "ссылки", "ссылок"]),
    (ids!(count_polls), GalleryTab::Polls, ["опрос", "опроса", "опросов"]),
    (ids!(count_voice), GalleryTab::Voice, ["голосовое", "голосовых", "голосовых"]),
    (ids!(count_gifs), GalleryTab::Gifs, ["GIF"; 3]),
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

fn count_text(tab: GalleryTab, count: i32) -> String {
    let [one, few, many] = TABS.iter().find(|(_, of, _)| *of == tab).map_or([""; 3], |(.., words)| *words);
    format!("{count} {}", super::rows::plural(count.unsigned_abs(), one, few, many))
}

#[test]
fn counts_read_as_people_say_them() {
    let text = |tab, count| count_text(tab, count);
    assert_eq!(text(GalleryTab::Photos, 3080), "3080 фотографий");
    assert_eq!([text(GalleryTab::Links, 1), text(GalleryTab::Polls, 22), text(GalleryTab::Gifs, 5)], ["1 ссылка", "22 опроса", "5 GIF"]);
}

impl App {
    pub(super) fn render_counts(&self, cx: &mut Cx) {
        let counts = self.chat.profile_card.as_ref().map_or(&[][..], |card| &card.counts);
        self.ui.view(cx, ids!(profile_counts)).set_visible(cx, !counts.is_empty());
        for (line, tab, _) in TABS {
            let count = counts.iter().find(|(of, _)| *of == tab);
            let line = self.ui.button(cx, line);
            line.set_visible(cx, count.is_some());
            if let Some(&(_, count)) = count {
                line.set_text(cx, &count_text(tab, count));
            }
        }
    }

    pub(super) fn select_gallery(&mut self, cx: &mut Cx, tab: Option<GalleryTab>) {
        let count = tab.and_then(|tab| {
            let &(_, count) = self.chat.profile_card.as_ref()?.counts.iter().find(|(of, _)| *of == tab)?;
            Some(count_text(tab, count))
        });
        self.ui.label(cx, ids!(profile_title)).set_text(cx, count.as_deref().unwrap_or("Информация"));
        self.ui.button(cx, ids!(gallery_back)).set_visible(cx, tab.is_some());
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
                Some(GalleryTab::Files) | None => {}
                Some(_) => g.rows.push(Entry::Message(row)),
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
            let sent;
            let title = match entry {
                Entry::Link(url) => url.as_str(),
                Entry::Message(row) => {
                    let m = &row.message;
                    if self.chat.media_hidden(m) {
                        "Показать спойлер"
                    } else if matches!(g.tab, Some(GalleryTab::Files | GalleryTab::Audio)) {
                        telegram_document(row).map_or("Файл", |f| f.filename.as_str())
                    } else if g.tab == Some(GalleryTab::Polls) {
                        row.extras.poll.as_ref().map_or("Опрос", |poll| poll.question.as_str())
                    } else if g.tab == Some(GalleryTab::Voice) {
                        sent = format!("Голосовое · {}", dialog_time(m.sent_at_unix_ms));
                        &sent
                    } else {
                        if self.chat.wants_preview(&m.id, true)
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
                        if g.tab == Some(GalleryTab::Gifs) {
                            "GIF"
                        } else if video_kind(m).is_some() {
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
        if self.ui.button(cx, ids!(gallery_back)).clicked(actions) {
            self.select_gallery(cx, None);
            return true;
        }
        for (key, tab, _) in TABS {
            if self.ui.button(cx, key).clicked(actions) {
                self.select_gallery(cx, Some(tab));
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
                    } else if let Some(GalleryTab::Audio | GalleryTab::Polls | GalleryTab::Voice | GalleryTab::Gifs) = self.chat.gallery.tab {
                        // These play and answer in the chat itself.
                        self.open_chat(cx, m.channel.clone(), Some(m.id.clone()));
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
