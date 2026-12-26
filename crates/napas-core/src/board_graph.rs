//! The board as a graph: paths, neighbours, filters and arranging. Nothing here changes a board;
//! the same input always gives the same answer.
use std::collections::{HashMap, HashSet, VecDeque};

use crate::board::{Board, Card, Content, Role};

/// Card positions stay within this distance of the origin, as `board.rs` demands on loading.
const EXTENT: f64 = 100_000.0;
const GRID: f64 = 28.0;
/// Between cards of one column.
const GAP: f64 = 40.0;
/// Between columns, where link labels lie.
const COLUMN_GAP: f64 = 120.0;
/// Between parts that no link joins.
const PART_GAP: f64 = 200.0;
/// A card with hundreds of neighbours would otherwise make one endless column.
const COLUMN_CARDS: usize = 12;
/// Rows of columns wrap no earlier than this.
const ROW_WIDTH: f64 = 6_000.0;

/// `(id, x, y, width, height)`
pub type Place = (u64, f64, f64, f64, f64);

/// Neighbours in the order of `links`, so equal paths always give the same answer.
fn neighbours(board: &Board) -> HashMap<u64, Vec<u64>> {
    let mut near: HashMap<u64, Vec<u64>> = HashMap::new();
    for link in &board.links {
        near.entry(link.from).or_default().push(link.to);
        near.entry(link.to).or_default().push(link.from);
    }
    near
}

/// The shortest way between two cards, both included. Arrows do not matter.
pub fn path(board: &Board, from: u64, to: u64) -> Option<Vec<u64>> {
    let near = neighbours(board);
    let mut before = HashMap::from([(from, from)]);
    let mut queue = VecDeque::from([from]);
    while let Some(id) = queue.pop_front() {
        if id == to {
            let mut way = vec![to];
            let mut at = to;
            while at != from {
                at = before[&at];
                way.push(at);
            }
            way.reverse();
            return Some(way);
        }
        for &next in near.get(&id).into_iter().flatten() {
            before.entry(next).or_insert_with(|| {
                queue.push_back(next);
                id
            });
        }
    }
    None
}

/// `from` and every card at most `steps` links away.
pub fn around(board: &Board, from: u64, steps: usize) -> HashSet<u64> {
    let near = neighbours(board);
    let mut found = HashSet::from([from]);
    let mut edge = vec![from];
    for _ in 0..steps {
        let next = edge.iter().filter_map(|id| near.get(id)).flatten().copied();
        edge = next.filter(|id| found.insert(*id)).collect();
        if edge.is_empty() {
            break;
        }
    }
    found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Note,
    Message,
    Person,
    Entity,
    File,
}

/// Which cards to show; the default shows all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub hidden: Vec<Shape>,
    pub color: Option<u8>,
    pub role: Option<Role>,
    /// About links, so the canvas applies it: `shows` does not look at it.
    pub no_guesses: bool,
    pub text: String,
}

impl Filter {
    pub fn shows(&self, card: &Card) -> bool {
        let (shape, texts) = match &card.content {
            Content::Note { text } => (Shape::Note, vec![text]),
            Content::Message { chat, author, text, context, .. } => {
                (Shape::Message, vec![chat, author, text, &context.forwarded, &context.reply])
            }
            Content::Person { name, about, .. } => (Shape::Person, vec![name, about]),
            Content::Entity { value, about, .. } => (Shape::Entity, vec![value, about]),
            Content::File { name, .. } => (Shape::File, vec![name]),
        };
        let wanted = self.text.trim().to_lowercase();
        !self.hidden.contains(&shape)
            && self.color.is_none_or(|color| card.color == color)
            && self.role.is_none_or(|role| card.role() == role)
            && (wanted.is_empty() || texts.iter().any(|text| text.to_lowercase().contains(&wanted)))
    }
}

/// Cards placed together, from their own top left corner; numbers are indexes into the places.
struct Block {
    width: f64,
    height: f64,
    spots: Vec<(usize, f64, f64)>,
}

/// Puts blocks side by side, starting a new row where the picture would get much wider than high.
fn flow(blocks: Vec<Block>, gap: f64, centred: bool) -> Block {
    let area: f64 = blocks.iter().map(|block| (block.width + gap) * (block.height + gap)).sum();
    let limit = (area * 1.6).sqrt().max(ROW_WIDTH);
    let mut rows: Vec<(f64, f64, Vec<Block>)> = Vec::new();
    for block in blocks {
        match rows.last_mut() {
            Some((width, height, row)) if *width + gap + block.width <= limit => {
                *width += gap + block.width;
                *height = height.max(block.height);
                row.push(block);
            }
            _ => rows.push((block.width, block.height, vec![block])),
        }
    }
    let mut all = Block { width: 0.0, height: 0.0, spots: Vec::new() };
    let mut top = 0.0;
    for (width, height, row) in rows {
        let mut left = 0.0;
        for block in row {
            let down = top + if centred { (height - block.height) / 2.0 } else { 0.0 };
            all.spots.extend(block.spots.iter().map(|&(card, x, y)| (card, left + x, down + y)));
            left += block.width + gap;
        }
        all.width = all.width.max(width);
        all.height = top + height;
        top += height + gap;
    }
    all
}

fn column(cards: &[usize], places: &[Place]) -> Block {
    let mut block = Block { width: 0.0, height: 0.0, spots: Vec::new() };
    for &card in cards {
        let (_, _, _, width, height) = places[card];
        let top = if block.spots.is_empty() { 0.0 } else { block.height + GAP };
        block.spots.push((card, 0.0, top));
        block.width = block.width.max(width);
        block.height = top + height;
    }
    block
}

/// Cards of one linked part by their distance from its best linked card.
fn layers(part: &[usize], near: &[Vec<usize>], places: &[Place]) -> Vec<Vec<usize>> {
    let Some(&root) = part.iter().min_by_key(|&&card| (std::cmp::Reverse(near[card].len()), places[card].0)) else {
        return Vec::new();
    };
    // Where a card stands in its layer.
    let mut rank = HashMap::from([(root, 0.0)]);
    let mut layers = vec![vec![root]];
    loop {
        // The mean rank of the neighbours already placed keeps links from crossing.
        let mut sums: HashMap<usize, (f64, f64)> = HashMap::new();
        for &card in &layers[layers.len() - 1] {
            for &next in near[card].iter().filter(|next| !rank.contains_key(*next)) {
                let sum = sums.entry(next).or_default();
                *sum = (sum.0 + rank[&card], sum.1 + 1.0);
            }
        }
        if sums.is_empty() {
            return layers;
        }
        let mut layer: Vec<_> = sums.into_iter().map(|(card, (sum, count))| (sum / count, places[card].0, card)).collect();
        layer.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let layer: Vec<usize> = layer.into_iter().map(|(_, _, card)| card).collect();
        rank.extend(layer.iter().enumerate().map(|(at, &card)| (card, at as f64)));
        layers.push(layer);
    }
}

/// Moves everything together back onto the board; empty when it is larger than the board, as
/// clamping would pile cards on each other.
fn fitted(mut moved: Vec<(u64, f64, f64)>) -> Vec<(u64, f64, f64)> {
    fn shift(values: impl Iterator<Item = f64>) -> Option<f64> {
        let (low, high) = values.fold((f64::MAX, f64::MIN), |(low, high), value| (low.min(value), high.max(value)));
        (high - low <= 2.0 * EXTENT).then(|| (-EXTENT - low).max(0.0) + (EXTENT - high).min(0.0))
    }
    let by = (shift(moved.iter().map(|card| card.1)), shift(moved.iter().map(|card| card.2)));
    let (Some(right), Some(down)) = by else { return Vec::new() };
    for (_, x, y) in &mut moved {
        // Adding the shift may round a hair past the edge.
        *x = (*x + right).clamp(-EXTENT, EXTENT);
        *y = (*y + down).clamp(-EXTENT, EXTENT);
    }
    moved
}

fn corner(places: &[Place]) -> (f64, f64) {
    places.iter().fold((f64::MAX, f64::MAX), |(x, y), place| (x.min(place.1), y.min(place.2)))
}

/// Arranges the given cards by their links: linked parts in columns away from their best linked
/// card, then the cards without links. The top left corner stays. Empty when the board is too
/// small for them.
pub fn layout(board: &Board, places: &[Place]) -> Vec<(u64, f64, f64)> {
    let index: HashMap<u64, usize> = places.iter().enumerate().map(|(at, place)| (place.0, at)).collect();
    let mut near = vec![Vec::new(); places.len()];
    for link in &board.links {
        if let (Some(&a), Some(&b)) = (index.get(&link.from), index.get(&link.to))
            && a != b
        {
            near[a].push(b);
            near[b].push(a);
        }
    }

    let mut parts: Vec<Vec<usize>> = Vec::new();
    let mut alone = Vec::new();
    let mut seen = vec![false; places.len()];
    for start in 0..places.len() {
        if near[start].is_empty() {
            alone.push(start);
        } else if !seen[start] {
            seen[start] = true;
            let mut part = vec![start];
            let mut at = 0;
            while at < part.len() {
                for &next in &near[part[at]] {
                    if !std::mem::replace(&mut seen[next], true) {
                        part.push(next);
                    }
                }
                at += 1;
            }
            parts.push(part);
        }
    }
    parts.sort_by_key(|part| (std::cmp::Reverse(part.len()), part.iter().map(|&card| places[card].0).min()));
    alone.sort_by_key(|&card| places[card].0);

    let mut blocks: Vec<Block> = parts
        .iter()
        .map(|part| {
            let layers = layers(part, &near, places);
            let columns = layers.iter().flat_map(|layer| layer.chunks(COLUMN_CARDS)).map(|cards| column(cards, places));
            flow(columns.collect(), COLUMN_GAP, true)
        })
        .collect();
    if !alone.is_empty() {
        let high = (alone.len() as f64).sqrt().ceil() as usize;
        let columns = alone.chunks(high.min(COLUMN_CARDS)).map(|cards| column(cards, places));
        blocks.push(flow(columns.collect(), GAP, false));
    }
    let (left, top) = corner(places);
    let spots = flow(blocks, PART_GAP, false).spots;
    fitted(spots.into_iter().map(|(card, x, y)| (places[card].0, left + x, top + y)).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Row,
    Column,
    Grid,
}

/// Lines cards up from their common top left corner, in the order they lie now. Empty when the
/// board is too small for the line.
pub fn align(places: &[Place], how: Align) -> Vec<(u64, f64, f64)> {
    let (left, top) = corner(places);
    let mut cards = places.to_vec();
    let by_x = |a: &Place, b: &Place| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)).then(a.0.cmp(&b.0));
    let by_y = |a: &Place, b: &Place| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)).then(a.0.cmp(&b.0));
    let columns = match how {
        Align::Row => cards.len(),
        Align::Column => 1,
        Align::Grid => (cards.len() as f64).sqrt().ceil() as usize,
    };
    let widest = cards.iter().fold(0.0, |widest: f64, card| widest.max(card.3));
    cards.sort_by(by_y);
    let mut moved = Vec::with_capacity(cards.len());
    let mut y = top;
    for row in cards.chunks_mut(columns.max(1)) {
        row.sort_by(by_x);
        let mut x = left;
        for card in row.iter() {
            moved.push((card.0, x, y));
            x += GRID + if how == Align::Grid { widest } else { card.3 };
        }
        y += GRID + row.iter().fold(0.0, |tallest: f64, card| tallest.max(card.4));
    }
    fitted(moved)
}

/// The nearest line of the canvas grid.
pub fn snapped(value: f64) -> f64 {
    (value / GRID).round() * GRID
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(links: &[(u64, u64)]) -> Board {
        let links: Vec<_> = links.iter().map(|(from, to)| serde_json::json!({ "from": from, "to": to, "label": "" })).collect();
        serde_json::from_value(serde_json::json!({ "cards": [], "links": links })).unwrap()
    }

    fn places(count: u64) -> Vec<Place> {
        (1..=count).map(|id| (id, 50.0, -70.0, 240.0 + (id % 3) as f64 * 90.0, 60.0 + (id * 37 % 400) as f64)).collect()
    }

    /// The moved cards with their sizes, after checking that none overlap or leave the board.
    fn sound(places: &[Place], moved: &[(u64, f64, f64)]) -> HashMap<u64, Place> {
        let sizes: HashMap<u64, (f64, f64)> = places.iter().map(|place| (place.0, (place.3, place.4))).collect();
        let all: Vec<Place> = moved.iter().map(|&(id, x, y)| (id, x, y, sizes[&id].0, sizes[&id].1)).collect();
        for (at, a) in all.iter().enumerate() {
            assert!(a.1.abs() <= EXTENT && a.2.abs() <= EXTENT, "{a:?}");
            for b in &all[at + 1..] {
                let apart = a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1 || a.2 + a.4 <= b.2 || b.2 + b.4 <= a.2;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
        let by_id: HashMap<u64, Place> = all.into_iter().map(|place| (place.0, place)).collect();
        assert_eq!(by_id.len(), places.len());
        by_id
    }

    #[test]
    fn the_shortest_path_ignores_arrows() {
        let board = board(&[(1, 2), (3, 2), (3, 4), (1, 5), (5, 6), (6, 7), (7, 4), (8, 9)]);
        assert_eq!(path(&board, 1, 4), Some(vec![1, 2, 3, 4]));
        assert_eq!(path(&board, 4, 1), Some(vec![4, 3, 2, 1]));
        assert_eq!(path(&board, 1, 1), Some(vec![1]));
        assert_eq!(path(&board, 1, 9), None);
        assert_eq!(around(&board, 1, 0), HashSet::from([1]));
        assert_eq!(around(&board, 1, 1), HashSet::from([1, 2, 5]));
        assert_eq!(around(&board, 1, 2), HashSet::from([1, 2, 5, 3, 6]));
    }

    #[test]
    fn a_filter_shows_what_was_asked() {
        let card: Card = serde_json::from_value(serde_json::json!({
            "id": 1, "x": 0.0, "y": 0.0, "color": 2, "content": { "Note": { "text": "Привет, Мир" } }
        }))
        .unwrap();
        let all = Filter::default;
        assert!(all().shows(&card));
        assert!(Filter { text: " мир ".into(), color: Some(2), role: Some(Role::Note), ..all() }.shows(&card));
        assert!(!Filter { text: "нет".into(), ..all() }.shows(&card));
        assert!(!Filter { color: Some(0), ..all() }.shows(&card));
        assert!(!Filter { role: Some(Role::Fact), ..all() }.shows(&card));
        assert!(!Filter { hidden: vec![Shape::Note], ..all() }.shows(&card));
    }

    #[test]
    fn parts_without_links_stay_apart() {
        let board = board(&[(1, 2), (1, 3), (4, 5)]);
        let places = places(8);
        let moved = layout(&board, &places);
        let at = sound(&places, &moved);
        assert!(at[&2].1 > at[&1].1 && at[&2].1 == at[&3].1);
        assert_eq!(corner(&at.values().copied().collect::<Vec<_>>()), (50.0, -70.0));
        let part = |id: u64| match id {
            1..=3 => 0,
            4 | 5 => 1,
            _ => 2,
        };
        for a in at.values() {
            for b in at.values().filter(|b| part(b.0) != part(a.0)) {
                let across = (b.1 - a.1 - a.3).max(a.1 - b.1 - b.3);
                let down = (b.2 - a.2 - a.4).max(a.2 - b.2 - b.4);
                assert!(across.max(down) >= PART_GAP, "{a:?} {b:?}");
            }
        }
        // The order the cards are given in does not matter.
        let turned: Vec<Place> = places.iter().rev().copied().collect();
        assert_eq!(sound(&turned, &layout(&board, &turned)), at);
        assert!(layout(&board, &[]).is_empty());
    }

    #[test]
    fn a_full_board_is_laid_out_without_overlaps() {
        let places = places(1500);
        let mixed: Vec<_> = (0..3000).map(|at| (at * 7919 % 1400 + 1, at * at * 31 % 1400 + 1)).collect();
        let chain: Vec<_> = (1..1500).map(|id| (id, id + 1)).collect();
        let hub: Vec<_> = (2..=1500).map(|id| (1, id)).collect();
        let pairs: Vec<_> = (1..=750).map(|id| (id * 2 - 1, id * 2)).collect();
        for links in [mixed, chain, hub, pairs, Vec::new()] {
            let board = board(&links);
            let start = std::time::Instant::now();
            let moved = layout(&board, &places);
            // Far above the expected few milliseconds, so a busy computer does not fail it.
            assert!(start.elapsed().as_millis() < 1000);
            sound(&places, &moved);
            assert_eq!(moved, layout(&board, &places));
        }
    }

    #[test]
    fn a_layout_at_the_edge_moves_back_onto_the_board() {
        let mut places = places(40);
        places.iter_mut().for_each(|place| (place.1, place.2) = (EXTENT, EXTENT));
        sound(&places, &layout(&board(&[(1, 2)]), &places));
        let huge = [(1, 0.0, 0.0, 9.0, 3.0 * EXTENT), (2, 0.0, 9.0, 9.0, 9.0)];
        assert!(align(&huge, Align::Column).is_empty());
    }

    #[test]
    fn cards_line_up_in_the_order_they_lie() {
        let places = [(1, 300.0, 5.0, 100.0, 50.0), (2, 0.0, 0.0, 200.0, 80.0), (3, 10.0, 90.0, 100.0, 60.0)];
        assert_eq!(align(&places, Align::Row), [(2, 0.0, 0.0), (3, 228.0, 0.0), (1, 356.0, 0.0)]);
        assert_eq!(align(&places, Align::Column), [(2, 0.0, 0.0), (1, 0.0, 108.0), (3, 0.0, 186.0)]);
        assert_eq!(align(&places, Align::Grid), [(2, 0.0, 0.0), (1, 228.0, 0.0), (3, 0.0, 108.0)]);
        for how in [Align::Row, Align::Column, Align::Grid] {
            sound(&places, &align(&places, how));
            assert!(align(&[], how).is_empty());
        }
        assert_eq!((snapped(15.0), snapped(-15.0), snapped(13.0)), (28.0, -28.0, 0.0));
    }
}
