use super::*;

const TILES: [&[LiveId]; 10] = [
    ids!(photo_0),
    ids!(photo_1),
    ids!(photo_2),
    ids!(photo_3),
    ids!(photo_4),
    ids!(photo_5),
    ids!(photo_6),
    ids!(photo_7),
    ids!(photo_8),
    ids!(photo_9),
];

fn photo(row: &ChatMessage) -> bool {
    row.grouped_id.is_some()
        && row.deleted_at_ms.is_none()
        && spoiler_id(&row.message).is_none()
        && row
            .message
            .attachments
            .iter()
            .any(|f| f.id.remote.ends_with(":photo"))
}

// Keep the original history indices for scroll anchors, replies and lightbox actions.
pub(super) fn span(rows: &[ChatMessage], index: usize) -> std::ops::Range<usize> {
    let single = index..index + 1;
    let Some(row) = rows.get(index).filter(|r| photo(r)) else {
        return single;
    };
    let belongs = |other: &ChatMessage| photo(other) && grouped_rows(row, other);
    let mut start = index;
    while start > 0 && index - start < 10 && belongs(&rows[start - 1]) {
        start -= 1;
    }
    let end = start
        + rows[start..]
            .iter()
            .take(11)
            .take_while(|r| belongs(r))
            .count();
    if end - start > 10
        || rows[start + 1..end]
            .iter()
            .any(|r| !matches!(r.message.body.as_str(), "" | "[Фото]") || !r.reactions.is_empty())
    {
        return single;
    }
    start..end
}

fn columns(count: usize, i: usize) -> usize {
    match count {
        3 if i == 0 => 1,
        2..=4 => 2,
        5 if i < 2 => 2,
        7 | 10 if i < 4 => 2,
        8 if i < 2 => 2,
        _ => 3,
    }
}

const ALBUM_GAP: f64 = 2.0;

pub(super) fn draw(
    cx: &mut Cx,
    item: &WidgetRef,
    chat: &ChatUi,
    range: std::ops::Range<usize>,
    width: f64,
) {
    let grid = item.view(cx, ids!(mosaic));
    grid.set_visible(cx, range.len() > 1);
    if range.len() < 2 {
        return;
    }
    let width = width.max(12.0);
    if let Some(mut view) = grid.borrow_mut() {
        view.walk.width = Size::Fixed(width);
    }
    for (i, key) in TILES.iter().enumerate() {
        let tile = grid.view(cx, key);
        tile.set_visible(cx, i < range.len());
        if i >= range.len() {
            continue;
        }
        let cols = columns(range.len(), i) as f64;
        // Must match the mosaic spacing, or a row overflows the bubble.
        let w = ((width - ALBUM_GAP * (cols - 1.0)) / cols).floor();
        if let Some(mut view) = tile.borrow_mut() {
            view.walk.width = Size::Fixed(w);
            view.walk.height = Size::Fixed((w * 0.66).round().max(1.0));
        }
        let id = &chat.rows[range.start + i].message.id;
        let image = chat
            .post_previews
            .get(id)
            .and_then(Option::as_ref)
            .and_then(|p| p.photo.as_ref());
        let widget = grid.widget(cx, key);
        post_image(cx, &widget, ids!(art), image.map(|im| &im.texture));
        set_content(
            cx,
            widget.widget(cx, ids!(open_photo)),
            if image.is_some() {
                ""
            } else if chat.post_previews.contains_key(id) {
                "↻"
            } else {
                "…"
            },
        );
    }
}

#[cfg(feature = "telegram")]
pub(super) fn clicked(
    cx: &Cx,
    chat: &ChatUi,
    row: &ChatMessage,
    widget: &WidgetRef,
    actions: &Actions,
) -> Option<ChatMessage> {
    let grid = widget.view(cx, ids!(mosaic));
    if !grid.visible() {
        return None;
    }
    let offset = TILES.iter().position(|key| {
        grid.widget(cx, key)
            .button(cx, ids!(open_photo))
            .clicked(actions)
    })?;
    let index = chat
        .rows
        .iter()
        .position(|r| r.message.id == row.message.id)?;
    let range = span(&chat.rows, index);
    (range.start == index && offset < range.len()).then(|| chat.rows[index + offset].clone())
}

#[test]
fn complete_rows_for_every_album_size() {
    assert_eq!((0..3).map(|i| columns(3, i)).collect::<Vec<_>>(), [1, 2, 2]);
    for n in 2..=10 {
        let mut i = 0;
        while i < n {
            let len = columns(n, i);
            assert!((i..i + len).all(|j| columns(n, j) == len));
            i += len;
        }
        assert_eq!(i, n);
    }
}
