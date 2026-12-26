//! Premium custom emoji: in message text (`<cemoji doc="id">😀</cemoji>` from `markdown::render`) and in reactions.
//! Text shows the fallback emoji until the picture arrives, then the picture for the rest of the session.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use makepad_widgets::makepad_html::HtmlDoc;
use makepad_widgets::*;

thread_local! {
    /// Loaded pictures; `None` once a picture is known to be missing or undecodable.
    static PICTURES: RefCell<HashMap<i64, Option<Texture>>> = RefCell::default();
    static ASKED: RefCell<HashMap<i64, Instant>> = RefCell::default();
    static WANTED: RefCell<Vec<i64>> = RefCell::default();
}

/// Pictures kept in memory; past this the visible ones are simply loaded again.
#[cfg(feature = "telegram")]
const MAX_PICTURES: usize = 1024;
/// A request may be lost with the connection: a picture still missing is asked for again.
const ASK_AGAIN: Duration = Duration::from_secs(30);

/// The session ended: another account loads its own pictures.
pub(crate) fn clear() {
    PICTURES.with_borrow_mut(HashMap::clear);
    ASKED.with_borrow_mut(HashMap::clear);
    WANTED.with_borrow_mut(Vec::clear);
}

/// Ids that were drawn without a picture and not asked for yet.
#[cfg(feature = "telegram")]
pub(crate) fn take_wanted() -> Vec<i64> {
    WANTED.with_borrow_mut(std::mem::take)
}

#[cfg(feature = "telegram")]
pub(crate) fn store(cx: &mut Cx, pictures: Vec<(i64, Option<image_cache::ImageBuffer>)>) {
    if PICTURES.with_borrow(HashMap::len) + pictures.len() > MAX_PICTURES {
        clear();
    }
    PICTURES.with_borrow_mut(|known| {
        for (id, image) in pictures {
            known.insert(id, image.map(|image| image.into_new_texture(cx)));
        }
    });
}

fn wanted(id: i64) -> Option<Texture> {
    if let Some(picture) = PICTURES.with_borrow(|known| known.get(&id).cloned()) {
        return picture;
    }
    let now = Instant::now();
    let due = |asked: &mut HashMap<i64, Instant>| {
        let due = asked.get(&id).is_none_or(|at| now.duration_since(*at) >= ASK_AGAIN);
        if due {
            asked.insert(id, now);
        }
        due
    };
    if ASKED.with_borrow_mut(due) {
        WANTED.with_borrow_mut(|wanted| wanted.push(id));
    }
    None
}

/// Draws the picture, or asks for it and returns `false`.
pub(crate) fn draw_picture(cx: &mut Cx2d, scope: &mut Scope, image: &WidgetRef, document: i64) -> bool {
    let Some(texture) = wanted(document) else {
        if !WANTED.with_borrow(Vec::is_empty) {
            cx.new_next_frame();
        }
        return false;
    };
    image.as_image().set_texture(cx, Some(texture));
    image.draw_all(cx, scope);
    true
}

#[derive(Script, Widget)]
pub struct CustomEmoji {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[rust]
    #[redraw]
    #[area]
    area: Area,
    #[live]
    image: ScriptObjectRef,
    #[live]
    fallback: ScriptObjectRef,
    #[rust]
    document: i64,
    #[rust]
    text: String,
    #[rust]
    parts: Option<(WidgetRef, WidgetRef)>,
}

impl ScriptHook for CustomEmoji {
    fn on_after_new_scoped(&mut self, _vm: &mut ScriptVm, scope: &mut Scope) {
        if let Some(doc) = scope.props().get::<HtmlDoc>() {
            let mut walker = doc.new_walker_with_index(scope.index() + 1);
            while let Some((name, value)) = walker.while_attr_lc() {
                if name == live_id!(doc) {
                    self.document = value.parse().unwrap_or(0);
                }
            }
        }
    }
}

impl Widget for CustomEmoji {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, _walk: Walk) -> DrawStep {
        let (image, fallback) = self.parts.get_or_insert_with(|| {
            cx.with_vm(|vm| {
                (
                    WidgetRef::script_from_value(vm, self.image.as_object().into()),
                    WidgetRef::script_from_value(vm, self.fallback.as_object().into()),
                )
            })
        });
        if !draw_picture(cx, scope, image, self.document) {
            fallback.set_text(cx, &self.text);
            fallback.draw_all(cx, scope);
        }
        DrawStep::done()
    }

    fn set_text(&mut self, _cx: &mut Cx, text: &str) {
        self.text = text.to_owned();
    }

    fn text(&self) -> String {
        self.text.clone()
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn a_picture_is_asked_for_once_until_the_session_ends() {
    clear();
    assert!(wanted(7).is_none() && wanted(7).is_none());
    assert_eq!(take_wanted(), [7]);
    assert!(wanted(7).is_none());
    assert!(take_wanted().is_empty(), "already on its way");
    clear();
    assert!(wanted(7).is_none());
    assert_eq!(take_wanted(), [7], "a new session asks for itself");
}
