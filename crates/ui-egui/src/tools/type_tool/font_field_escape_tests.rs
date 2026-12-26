//! #19863: Escape in the Type tool's font family field, after typing a filter, closes the list and puts the current
//! font name back in the field, as in the reference application; the tool font is unchanged. Choosing a list entry
//! still sets the font. #19861: Escape also gives the keys back, with the list open or closed, so the next Q toggles
//! Quick Mask with no click elsewhere; Tab still moves on to the font style. The real window and keys.

use egui::vec2;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The desktop window over a document with no type layer, the Type tool picked with Inter.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.ui.tool_options.type_font = "Inter".into();
        app
    });
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_label("Font family").next().expect("the family field")
}

/// The text the family field shows.
fn shown(h: &H) -> String {
    field(h).accesskit_node().value().unwrap_or_default().to_string()
}

fn tool_font(h: &H) -> String {
    h.state().ui.tool_options.type_font.clone()
}

/// Clicks the family field and types `typed` over its name.
fn type_filter(h: &mut H, typed: &str) {
    field(h).click();
    h.run();
    field(h).type_text(typed);
    h.run();
}

#[test]
fn escape_after_a_typed_filter_puts_the_font_name_back() {
    let mut h = harness();
    type_filter(&mut h, "q");
    assert_eq!(shown(&h), "q", "the typed filter replaces the name");
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(shown(&h), "Inter", "Escape puts the current font name back");
    assert_eq!(tool_font(&h), "Inter", "the tool font is unchanged");
}

#[test]
fn choosing_a_list_entry_still_sets_the_font() {
    let mut h = harness();
    type_filter(&mut h, "JetBrains");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(tool_font(&h), "JetBrains Mono", "Enter on the filtered list picks its entry");
    assert_eq!(shown(&h), "JetBrains Mono");
}

fn quick_mask_on(h: &H) -> bool {
    h.state().session.active().unwrap().doc.quick_mask.is_some()
}

/// A press of Q, the Quick Mask key.
fn press_q(h: &mut H) {
    crate::input::shortcut_dispatch::tests::tap(h, Key::Q, Modifiers::NONE);
}

#[test]
fn escape_over_the_open_list_leaves_the_field_so_q_toggles_quick_mask() {
    let mut h = harness();
    type_filter(&mut h, "q");
    assert!(field(&h).is_focused(), "typing keeps the focus in the field");
    h.key_press(Key::Escape);
    h.run();
    assert!(!field(&h).is_focused(), "Escape leaves the field");
    assert_eq!(shown(&h), "Inter", "the current font name is back");
    press_q(&mut h);
    assert!(quick_mask_on(&h), "the next Q toggles Quick Mask");
    assert_eq!(tool_font(&h), "Inter", "the Q reached no font field");
}

#[test]
fn escape_after_a_pick_leaves_the_field_so_q_toggles_quick_mask() {
    let mut h = harness();
    type_filter(&mut h, "JetBrains");
    h.key_press(Key::Enter);
    h.run();
    assert!(field(&h).is_focused(), "a pick with Enter keeps the field focused");
    h.key_press(Key::Escape);
    h.run();
    assert!(!field(&h).is_focused(), "Escape leaves the closed field");
    assert_eq!(tool_font(&h), "JetBrains Mono", "Escape keeps the picked font");
    press_q(&mut h);
    assert!(quick_mask_on(&h), "the next Q toggles Quick Mask");
}

#[test]
fn tab_still_moves_on_to_the_font_style() {
    let mut h = harness();
    type_filter(&mut h, "JetBrains");
    h.key_press(Key::Enter);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert!(!field(&h).is_focused(), "Tab moves the focus on");
    assert!(h.query_by_label("Set font style").is_some_and(|style| style.is_focused()), "Tab moves to the font style");
}
