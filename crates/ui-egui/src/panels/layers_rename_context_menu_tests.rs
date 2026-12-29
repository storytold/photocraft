//! #28447: a right-click in the Layers panel's name field opens the text menu, not the row's, and keeps the field and
//! its text; Escape closes only the menu. The real window, pointer and keys.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, menu_item, right_click};

/// The text and the centre of the open name field.
fn field(h: &H) -> Option<(String, Pos2)> {
    let node = h.query_all_by_role(Role::TextInput).find(|node| node.is_focused())?;
    Some((node.accesskit_node().value().unwrap_or_default(), node.rect().center()))
}

fn text(h: &H) -> Option<String> {
    field(h).map(|(text, _)| text)
}

/// Picks `label` in the name field's right-click menu, well after any other click: egui counts presses of any button
/// into one click run, and a second press of a run selects the word under it, which disables Select All.
fn pick(h: &mut H, label: &str) {
    h.run_steps(60);
    let at = field(h).expect("the name field is open").1;
    right_click(h, at);
    let item = menu_item(h, label).unwrap_or_else(|| panic!("the text menu has {label}"));
    h.event(Event::PointerMoved(item));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: item, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(6);
}

#[test]
fn a_right_click_in_the_name_field_opens_the_text_menu_and_keeps_the_field() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    let mut h = harness(s);
    h.state_mut().layers_rename = h.state().session.active().unwrap().active_layer;
    h.run_steps(4);
    h.event(Event::Text("New".into()));
    h.run_steps(2);
    let steps = |h: &H| h.state().session.active().unwrap().history.entries().len();
    let before = steps(&h);

    let at = field(&h).expect("the name field is open").1;
    right_click(&mut h, at);
    assert!(menu_item(&h, "Select All").is_some(), "the text menu is open");
    assert!(menu_item(&h, "Blending Options…").is_none(), "the row's menu is not");
    h.key_press_modifiers(Modifiers::NONE, Key::Escape);
    h.run_steps(6);
    assert!(menu_item(&h, "Select All").is_none(), "Escape closes the menu");
    assert_eq!(text(&h).as_deref(), Some("New"), "and leaves the field with its text");

    pick(&mut h, "Select All");
    pick(&mut h, "Cut");
    assert_eq!(text(&h).as_deref(), Some(""), "Select All and Cut act on the field's text");
    pick(&mut h, "Undo");
    assert_eq!(text(&h).as_deref(), Some("New"), "Undo brings the text back");
    assert_eq!(steps(&h), before, "the document's history is not touched");

    h.key_press_modifiers(Modifiers::NONE, Key::Escape);
    h.run_steps(6);
    assert_eq!(text(&h), None, "with no menu open Escape cancels the rename");
    assert_eq!(steps(&h), before);
}
