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

const FILES: [&[LiveId]; 9] = [
    ids!(file_1),
    ids!(file_2),
    ids!(file_3),
    ids!(file_4),
    ids!(file_5),
    ids!(file_6),
    ids!(file_7),
    ids!(file_8),
    ids!(file_9),
];

pub(super) fn photo(row: &ChatMessage) -> bool {
    label(row) == Some("[Фото]")
}

/// What an album of such rows holds, as the text of a row without a caption.
fn label(row: &ChatMessage) -> Option<&'static str> {
    if row.grouped_id.is_none() || row.deleted_at_ms.is_some() || spoiler_id(&row.message).is_some() {
        return None;
    }
    if row.message.attachments.iter().any(|file| file.id.remote.ends_with(":photo")) {
        return Some("[Фото]");
    }
    let file = telegram_document(row).is_some() && row.voice_waveform.is_none() && video_kind(&row.message).is_none();
    file.then_some("[Файл]")
}

// Keep the original history indices for scroll anchors, replies and lightbox actions.
pub(super) fn span(rows: &[ChatMessage], index: usize) -> std::ops::Range<usize> {
    let single = index..index + 1;
    let Some(row) = rows.get(index) else {
        return single;
    };
    let Some(kind) = label(row) else {
        return single;
    };
    let belongs = |other: &ChatMessage| label(other) == Some(kind) && grouped_rows(row, other);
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
            .any(|r| !(r.message.body.is_empty() || r.message.body == kind) || !r.reactions.is_empty())
    {
        return single;
    }
    start..end
}

/// Tile sizes and the free space right of each. Photos keep their shape, so nothing is cut off:
/// a line's tiles share a height, and the lines are split so that heights stay near the target.
fn layout(aspects: &[f64], width: f64) -> Vec<(f64, f64, f64)> {
    const TALLEST: f64 = 400.0;
    let count = aspects.len();
    let mean = aspects.iter().sum::<f64>() / count.max(1) as f64;
    // Tall photos get tall lines.
    let target = 220.0 / mean.max(0.1).sqrt();
    let height = |line: &[f64]| (width - ALBUM_GAP * (line.len() - 1) as f64) / line.iter().sum::<f64>();
    // The cheapest split of the first `end` photos: its cost and where its last line starts.
    let mut best = vec![(0.0, 0)];
    for end in 1..=count {
        let split = (0..end)
            .map(|start| (best[start].0 + (height(&aspects[start..end]) / target).ln().powi(2), start))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        best.extend(split);
    }
    let mut tiles = Vec::with_capacity(count);
    let mut end = count;
    while end > 0 {
        let start = best[end].1;
        let height = height(&aspects[start..end]).min(TALLEST).floor().max(1.0);
        let widths: Vec<f64> = aspects[start..end].iter().map(|aspect| (aspect * height).floor().max(1.0)).collect();
        let used = widths.iter().sum::<f64>() + ALBUM_GAP * (widths.len() - 1) as f64;
        // The last tile fills its line, or the next line's first one could slip into it.
        for (i, &tile) in widths.iter().enumerate().rev() {
            tiles.push((tile, height, if i + 1 == widths.len() { (width - used - 0.5).max(0.0) } else { 0.0 }));
        }
        end = start;
    }
    tiles.reverse();
    tiles
}

const ALBUM_GAP: f64 = 2.0;

/// The files after the first one, which has the bubble's own card.
pub(super) fn draw_files(cx: &mut Cx, item: &WidgetRef, chat: &ChatUi, range: std::ops::Range<usize>, width: f64) {
    for (key, index) in FILES.iter().zip(range.start + 1..) {
        let line = item.widget(cx, key);
        let file = range.contains(&index).then(|| telegram_document(&chat.rows[index])).flatten();
        set_visibility(cx, line.clone(), file.is_some());
        let Some(file) = file else { continue };
        let name = shorten_label(&file.filename, ((width - rows::FILE_ROOM) / rows::NAME_BOLD).max(60.0) as u32);
        set_content(cx, line.widget(cx, ids!(file_name)), &name);
        set_content(cx, line.widget(cx, ids!(file_size)), &file_size(file.size_bytes));
        let free = !chat.saving.contains(&chat.rows[index].message.id);
        set_visibility(cx, line.widget(cx, ids!(file_save)), cfg!(not(target_os = "android")) && free);
    }
}

/// The message whose file was asked for in a row of joined files.
#[cfg(not(target_os = "android"))]
pub(super) fn file_clicked(cx: &Cx, chat: &ChatUi, row: &ChatMessage, widget: &WidgetRef, actions: &Actions) -> Option<ChatMessage> {
    let at = FILES.iter().position(|key| widget.widget(cx, key).button(cx, ids!(file_save)).clicked(actions))?;
    let index = chat.rows.iter().position(|r| r.message.id == row.message.id)?;
    let range = span(&chat.rows, index);
    (range.start == index && at + 1 < range.len()).then(|| chat.rows[index + at + 1].clone())
}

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
    let picture = |i: usize| {
        let preview = chat.post_previews.get(&chat.rows[range.start + i].message.id);
        preview.and_then(Option::as_ref).and_then(|preview| preview.photo.as_ref())
    };
    let aspects: Vec<f64> = (0..range.len()).map(|i| picture(i).map_or(1.0, |photo| photo.aspect.clamp(0.1, 10.0))).collect();
    let sizes = layout(&aspects, width);
    for (i, key) in TILES.iter().enumerate() {
        let tile = grid.view(cx, key);
        tile.set_visible(cx, i < range.len());
        if i >= range.len() {
            continue;
        }
        let (w, h, free) = sizes[i];
        if let Some(mut view) = tile.borrow_mut() {
            view.walk.width = Size::Fixed(w);
            view.walk.height = Size::Fixed(h);
            view.walk.margin.right = free;
        }
        let id = &chat.rows[range.start + i].message.id;
        let image = picture(i);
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
fn photos_keep_their_shape_and_fill_the_line() {
    for count in 2..=10 {
        for aspect in [0.45, 0.5625, 1.0, 1.5, 3.0] {
            let tiles = layout(&vec![aspect; count], 408.0);
            assert_eq!(tiles.len(), count);
            for (w, h, free) in tiles {
                assert!((w / h - aspect).abs() < 0.05 && w + free <= 408.0, "{count} × {aspect}: {w}×{h}+{free}");
            }
        }
    }
    // Two tall photos stand side by side and stay tall; the next line never slips up.
    let pair = layout(&[0.5625, 0.5625], 408.0);
    assert!(pair[0].1 > 350.0 && pair[0].1 == pair[1].1);
    let lines = layout(&[0.5625; 5], 408.0);
    assert!(lines.iter().all(|tile| tile.1 > 200.0), "{lines:?}");
}
