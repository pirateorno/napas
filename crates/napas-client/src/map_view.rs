//! A map of picture tiles (Web Mercator, OpenStreetMap numbering) to pick a place on: drag moves,
//! the wheel zooms, a click sets the pin. It only draws; `map_worker` brings the tiles.
use std::collections::HashMap;

use makepad_widgets::{image_cache::ImageBuffer, *};

/// Side of a tile on the screen at a whole zoom.
/// shortcut: one picture pixel per logical pixel, so soft on a scaled display; take a level deeper if that matters.
const TILE: f64 = 256.0;
const MAX_ZOOM: f64 = 19.0;
/// The projection ends here: the map is a square.
const MAX_LATITUDE: f64 = 85.051_128;
/// Zoom for a place typed by hand, when the map still shows a whole country.
const PLACE_ZOOM: f64 = 14.0;
/// Pictures kept at once; those out of sight go first.
const MAX_PICTURES: usize = 256;
const PIN: f64 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum MapAction {
    #[default]
    None,
    /// Latitude and longitude of a click.
    Picked(f64, f64),
    /// Tiles in sight without a picture, the middle of the map first. Replaces the previous list.
    Wanted(Vec<Tile>),
}

/// The world is a unit square: x grows to the east, y to the south.
fn project(latitude: f64, longitude: f64) -> DVec2 {
    let latitude = latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians();
    dvec2(longitude / 360.0 + 0.5, 0.5 - latitude.tan().asinh() / std::f64::consts::TAU)
}

fn unproject(world: DVec2) -> (f64, f64) {
    let latitude = ((0.5 - world.y) * std::f64::consts::TAU).sinh().atan().to_degrees();
    (latitude, (world.x.rem_euclid(1.0) - 0.5) * 360.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    center: DVec2,
    zoom: f64,
}

impl Default for View {
    fn default() -> Self {
        Self { center: project(35.0, 20.0), zoom: 2.0 }
    }
}

impl View {
    /// Pixels in the side of the world.
    fn scale(&self) -> f64 {
        TILE * self.zoom.exp2()
    }

    /// Keeps the poles at the edges of the map; the east and the west go round.
    fn within(mut self, size: DVec2) -> Self {
        self.zoom = self.zoom.clamp((size.y / TILE).log2().clamp(0.0, MAX_ZOOM), MAX_ZOOM);
        let half = (size.y * 0.5 / self.scale()).min(0.5);
        self.center = dvec2(self.center.x.rem_euclid(1.0), self.center.y.clamp(half, 1.0 - half));
        self
    }

    fn world(&self, size: DVec2, at: DVec2) -> DVec2 {
        self.center + (at - size * 0.5) * (1.0 / self.scale())
    }

    /// Where a point of the world is on the map: the copy of it nearest to the middle.
    fn place(&self, size: DVec2, world: DVec2) -> DVec2 {
        let mut far = world - self.center;
        far.x -= far.x.round();
        size * 0.5 + far * self.scale()
    }

    /// The point under `at` stays there.
    fn zoomed(self, size: DVec2, at: DVec2, by: f64) -> Self {
        let held = self.world(size, at);
        let mut view = Self { zoom: self.zoom + by, ..self }.within(size);
        view.center = held - (at - size * 0.5) * (1.0 / view.scale());
        view.within(size)
    }

    /// Tiles in sight with their places, the middle first.
    fn tiles(&self, size: DVec2) -> Vec<(Tile, Rect)> {
        let z = self.zoom.round() as u8;
        let count = 1_i64 << z;
        let side = self.scale() / count as f64;
        let (from, to) = (self.world(size, DVec2::default()), self.world(size, size));
        let index = |at: f64| (at * count as f64).floor() as i64;
        let mut tiles = Vec::new();
        for y in index(from.y).max(0)..=index(to.y).min(count - 1) {
            for x in index(from.x)..=index(to.x) {
                let pos = size * 0.5 + (dvec2(x as f64, y as f64) * (1.0 / count as f64) - self.center) * self.scale();
                let tile = Tile { z, x: x.rem_euclid(count) as u32, y: y as u32 };
                tiles.push((tile, Rect { pos, size: dvec2(side, side) }));
            }
        }
        let far = |rect: &Rect| (rect.pos + rect.size * 0.5 - size * 0.5).length();
        tiles.sort_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)));
        tiles
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MapView {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawQuad,
    #[live]
    draw_tile: DrawQuad,
    #[live]
    draw_pin: DrawSvg,
    #[rust]
    rect: Rect,
    #[rust]
    view: View,
    /// The view a drag started from.
    #[rust]
    held: Option<View>,
    #[rust]
    pin: Option<DVec2>,
    #[rust]
    pictures: HashMap<Tile, Texture>,
    /// Tiles in sight when the last list was sent.
    #[rust]
    asked: Vec<Tile>,
    /// A tile did not arrive: the next move asks again.
    #[rust]
    failed: bool,
}

impl MapView {
    fn set_view(&mut self, cx: &mut Cx, view: View) {
        if std::mem::take(&mut self.failed) {
            self.asked.clear();
        }
        self.view = view.within(self.rect.size);
        self.draw_bg.redraw(cx);
    }

    fn draw_picture(&mut self, cx: &mut Cx2d, tile: Tile, place: Rect) {
        let Some(picture) = self.pictures.get(&tile) else { return };
        self.draw_tile.draw_vars.set_texture(0, picture);
        // Half a pixel over the neighbour, else a seam shows between them.
        let size = place.size + dvec2(0.5, 0.5);
        self.draw_tile.draw_abs(cx, Rect { pos: self.rect.pos + place.pos, size });
    }
}

impl Widget for MapView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        // Asked now: the layout may move the map after it was drawn, so `self.rect.pos` is too early.
        let corner = self.draw_bg.area().rect(cx).pos;
        match event.hits(cx, self.draw_bg.area()) {
            Hit::FingerDown(down) if down.is_primary_hit() => {
                self.held = Some(self.view);
                cx.set_cursor(MouseCursor::Grabbing);
            }
            Hit::FingerMove(finger) => {
                if let Some(held) = self.held {
                    let center = held.center - (finger.abs - finger.abs_start) * (1.0 / held.scale());
                    self.set_view(cx, View { center, ..held });
                }
            }
            Hit::FingerUp(up) if up.is_primary_hit() => {
                let held = self.held.take();
                cx.set_cursor(MouseCursor::Default);
                if up.was_tap() && let Some(held) = held {
                    self.set_view(cx, held);
                    let world = held.world(self.rect.size, up.abs - corner);
                    self.pin = Some(world);
                    let (latitude, longitude) = unproject(world);
                    cx.widget_action(self.uid, MapAction::Picked(latitude, longitude));
                }
            }
            Hit::FingerHoverIn(_) => cx.set_cursor(MouseCursor::Default),
            Hit::FingerScroll(wheel) if self.held.is_none() => {
                let view = self.view.zoomed(self.rect.size, wheel.abs - corner, -wheel.scroll.y * 0.004);
                self.set_view(cx, view);
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.draw_bg.begin(cx, walk, Layout { clip_x: true, clip_y: true, ..self.layout });
        self.rect = cx.turtle().rect();
        let size = self.rect.size;
        // Before the first layout there is no size to keep the view in.
        self.view = self.view.within(size);
        let tiles = self.view.tiles(size);
        let level = self.view.zoom.round() as u8;
        // Pictures of other levels first: they fill the place until the right ones arrive.
        let mut others: Vec<Tile> = self.pictures.keys().filter(|tile| tile.z != level).copied().collect();
        others.sort_by_key(|tile| (tile.z, tile.x, tile.y));
        for tile in others {
            let side = 1.0 / (1_u64 << tile.z) as f64;
            let middle = dvec2(f64::from(tile.x) + 0.5, f64::from(tile.y) + 0.5) * side;
            let side = side * self.view.scale();
            let pos = self.view.place(size, middle) - dvec2(side, side) * 0.5;
            if pos.x < size.x && pos.y < size.y && pos.x + side > 0.0 && pos.y + side > 0.0 {
                self.draw_picture(cx, tile, Rect { pos, size: dvec2(side, side) });
            }
        }
        for (tile, place) in &tiles {
            self.draw_picture(cx, *tile, *place);
        }
        if let Some(pin) = self.pin {
            // The tip of the pin is at the place.
            let at = self.rect.pos + self.view.place(size, pin) - dvec2(PIN * 0.5, PIN * 22.0 / 24.0);
            self.draw_pin.draw_abs(cx, Rect { pos: at, size: dvec2(PIN, PIN) });
        }
        self.draw_bg.end(cx);

        let seen: Vec<Tile> = tiles.into_iter().map(|(tile, _)| tile).collect();
        if size.x > 0.0 && seen != self.asked {
            if self.pictures.len() > MAX_PICTURES {
                self.pictures.retain(|tile, _| seen.contains(tile));
            }
            let mut wanted: Vec<Tile> = Vec::new();
            for tile in &seen {
                // Zoomed out, one tile can be in sight twice.
                if !self.pictures.contains_key(tile) && !wanted.contains(tile) {
                    wanted.push(*tile);
                }
            }
            self.asked = seen;
            cx.widget_action(self.uid, MapAction::Wanted(wanted));
        }
        DrawStep::done()
    }
}

impl MapViewRef {
    /// Puts the pin on typed coordinates and goes there.
    pub(crate) fn show(&self, cx: &mut Cx, latitude: f64, longitude: f64) {
        if let Some(mut map) = self.borrow_mut() {
            let center = project(latitude, longitude);
            map.pin = Some(center);
            let zoom = if map.view.zoom < PLACE_ZOOM - 4.0 { PLACE_ZOOM } else { map.view.zoom };
            map.set_view(cx, View { center, zoom });
        }
    }

    /// Zooms to the pin when it is in sight, else to the middle.
    pub(crate) fn zoom(&self, cx: &mut Cx, by: f64) {
        if let Some(mut map) = self.borrow_mut() {
            let size = map.rect.size;
            let whole = Rect { pos: DVec2::default(), size };
            let pin = map.pin.map(|pin| map.view.place(size, pin)).filter(|at| whole.contains(*at));
            let view = map.view.zoomed(size, pin.unwrap_or(size * 0.5), by);
            map.set_view(cx, view);
        }
    }

    pub(crate) fn set_picture(&self, cx: &mut Cx, tile: Tile, picture: ImageBuffer) {
        if let Some(mut map) = self.borrow_mut() {
            map.pictures.insert(tile, picture.into_new_texture(cx));
            map.draw_bg.redraw(cx);
        }
    }

    pub(crate) fn set_failed(&self) {
        if let Some(mut map) = self.borrow_mut() {
            map.failed = true;
        }
    }

    /// Forgets the place and the pictures.
    pub(crate) fn clear(&self, cx: &mut Cx) {
        if let Some(mut map) = self.borrow_mut() {
            map.pin = None;
            map.view = View::default();
            map.held = None;
            map.pictures.clear();
            map.asked.clear();
            map.failed = false;
            map.draw_bg.redraw(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: DVec2 = DVec2 { x: 700.0, y: 260.0 };

    fn near(a: DVec2, b: DVec2) -> bool {
        (a - b).length() < 1e-6
    }

    #[test]
    fn a_place_keeps_its_tile_and_its_coordinates() {
        // The tile of the Brandenburg Gate in the OpenStreetMap numbering.
        let gate = project(52.516_28, 13.377_71);
        let tile = |at: f64| (at * f64::from(1 << 14)) as u32;
        assert_eq!((tile(gate.x), tile(gate.y)), (8800, 5373));
        let (latitude, longitude) = unproject(gate);
        assert!((latitude - 52.516_28).abs() < 1e-9 && (longitude - 13.377_71).abs() < 1e-9);
    }

    #[test]
    fn zooming_holds_the_point_under_the_cursor() {
        let view = View { center: project(48.0, 11.0), zoom: 9.0 }.within(SIZE);
        let at = dvec2(120.0, 200.0);
        let closer = view.zoomed(SIZE, at, 1.3);
        assert!(near(view.world(SIZE, at), closer.world(SIZE, at)));
        assert!(near(closer.place(SIZE, view.world(SIZE, at)), at));
        assert_eq!(view.zoomed(SIZE, at, 99.0).zoom, MAX_ZOOM);
    }

    #[test]
    fn tiles_cover_the_map_even_over_the_date_line_and_at_the_pole() {
        for (latitude, longitude, zoom) in [(0.0, 180.0, 5.4), (89.0, 0.0, 3.0), (35.0, 20.0, 0.0), (-20.0, -179.9, 19.0)] {
            let view = View { center: project(latitude, longitude), zoom }.within(SIZE);
            let tiles = view.tiles(SIZE);
            let count = 1_u32 << tiles[0].0.z;
            assert!(tiles.iter().all(|(tile, _)| tile.x < count && tile.y < count));
            for corner in [dvec2(0.5, 0.5), dvec2(699.5, 0.5), dvec2(0.5, 259.5), dvec2(699.5, 259.5), SIZE * 0.5] {
                assert!(tiles.iter().any(|(_, rect)| rect.contains(corner)), "{corner:?} at {latitude} {longitude}");
            }
        }
    }
}
