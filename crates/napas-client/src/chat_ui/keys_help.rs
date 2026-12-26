//! The list of shortcuts, Ctrl+/. Its rows are markup only (`keys_help` in lib.rs): a new shortcut
//! needs a row there.

use super::*;

impl App {
    /// Ctrl+/ opens and closes the list; while open it takes the keyboard and the mouse like a modal.
    pub(crate) fn keys_help_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.vault.is_none() {
            return false;
        }
        let open = self.ui.view(cx, ids!(keys_help)).visible();
        match event {
            Event::KeyDown(key) if key.key_code == KeyCode::Slash && key.modifiers.control => {
                self.show_keys_help(cx, !open);
                true
            }
            Event::KeyDown(key) if open => {
                if key.key_code == KeyCode::Escape {
                    self.show_keys_help(cx, false);
                }
                true
            }
            Event::MouseDown(mouse) if open => {
                if !area_contains(cx, self.ui.view(cx, ids!(keys_card)).area(), mouse.abs) {
                    self.show_keys_help(cx, false);
                }
                true
            }
            Event::MouseUp(_)
            | Event::MouseMove(_)
            | Event::Scroll(_)
            | Event::KeyUp(_)
            | Event::TextInput(_)
            | Event::TextCopy(_)
            | Event::TextCut(_) => open,
            _ => false,
        }
    }

    pub(crate) fn show_keys_help(&mut self, cx: &mut Cx, visible: bool) {
        self.ui.view(cx, ids!(keys_help)).set_visible(cx, visible);
        self.ui.redraw(cx);
    }
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn ctrl_slash_opens_the_list_and_escape_closes_it() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let press = |key_code, control| {
        Event::KeyDown(KeyEvent {
            key_code,
            is_repeat: false,
            modifiers: KeyModifiers { control, ..Default::default() },
            time: 0.0,
        })
    };
    let shown = |app: &App, cx: &Cx| app.ui.view(cx, ids!(keys_help)).visible();
    assert!(!app.keys_help_event(&mut cx, &press(KeyCode::Slash, false)), "a plain slash is text");
    app.handle_event(&mut cx, &press(KeyCode::Slash, true));
    assert!(!shown(&app, &cx), "the lock screen has no list");
    let profile = tempfile::tempdir().unwrap();
    app.vault = Some(napas_core::vault::create(profile.path(), b"password").unwrap());
    app.handle_event(&mut cx, &press(KeyCode::Slash, true));
    assert!(shown(&app, &cx));
    crate::tests::assert_draws(&mut app, &mut cx);
    assert!(app.keys_help_event(&mut cx, &press(KeyCode::KeyP, true)), "nothing opens under the list");
    app.handle_event(&mut cx, &press(KeyCode::Escape, false));
    assert!(!shown(&app, &cx));
}
