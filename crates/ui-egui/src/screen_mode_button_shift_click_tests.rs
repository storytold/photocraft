//! #16845: the toolbar's primary Shift click takes the existing reverse command.
//! The mapping lives in craft-libs' `ScreenModeButton` (storytold/craft-libs#4809).

use crate::PhotocraftApp;
use craft::ui::shell::ScreenMode;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn toolbar_shift_click_cycles_backwards_without_document_edits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.view.screen_mode = ScreenMode::FullScreenWithMenuBar;
    let before = app.session.active().unwrap().history.past_len();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let at = h.query_by_label("Cycle Screen Mode").expect("toolbar's screen mode button").rect().center();
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT });
    h.run_steps(2);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::SHIFT });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before, "screen mode does not edit the document");
}
