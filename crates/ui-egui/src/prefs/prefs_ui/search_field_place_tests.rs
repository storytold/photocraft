//! #18243: Edit › Preferences' search field sits in the dialog's title bar, on the right, left of the close button,
//! about 275 points wide (the reference application's measure), reading "Search Preferences"; it has the focus when
//! the window opens and is its first Tab stop.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::shortcut_capture_tests::tap;
use crate::PhotocraftApp;

/// The window on a fresh app, open on General.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        super::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(4);
    h
}

/// The name of the node that has the focus.
fn focused(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|node| node.is_focused()).and_then(|node| node.accesskit_node().label())
}

#[test]
fn the_search_field_sits_in_the_title_bar_left_of_close() {
    let h = harness();
    let field = super::search_suggestion_keys_tests::search_field(&h);
    let rect = field.rect();
    let close = h.get_by_role_and_label(Role::Button, "Close").rect();
    let pages = h.get_by_label("Pages").rect();
    assert!(rect.right() <= close.left(), "left of the close button: {rect:?} vs {close:?}");
    assert!(close.y_range().contains(rect.center().y), "on the close button's line, the title bar: {rect:?} vs {close:?}");
    assert!(rect.bottom() <= pages.top(), "no longer a row of its own over the page list: {rect:?} vs {pages:?}");
    assert!((rect.width() - 275.0).abs() <= 2.0, "about 275 points wide, as measured: {}", rect.width());
    let shown = painted(&h).into_iter().any(|(text, at, clip)| text == "Search Preferences" && rect.contains(at.center()) && clip.contains(at.center()));
    assert!(shown, "the placeholder reads Search Preferences, inside the field and not clipped away");
}

/// The texts the last frame painted: each with its rect and the clip rect it was painted under.
fn painted(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<(String, egui::Rect, egui::Rect)> {
    fn collect(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()), clip)),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, clip, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|inner| collect(&inner.shape, inner.clip_rect.intersect(clip), out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, clipped.clip_rect, &mut out));
    out
}

#[test]
fn the_field_has_the_focus_on_open_and_is_the_first_tab_stop() {
    let mut h = harness();
    assert_eq!(focused(&h).as_deref(), Some("Search settings"), "the field has the focus when the window opens");
    tap(&mut h, Key::Tab, Modifiers::SHIFT);
    let back = focused(&h);
    assert_ne!(back.as_deref(), Some("Close"), "Shift+Tab from the field does not land on Close: the field is the first stop");
    assert_ne!(back.as_deref(), Some("Search settings"), "Shift+Tab leaves the field");
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert_eq!(focused(&h).as_deref(), Some("Search settings"), "Tab from the last stop comes back to the field");
}
