//! #19893: a single click into the Layers panel's Opacity or Fill value puts a caret there and selects nothing; a
//! double-click still selects the whole value, as in the reference application. The real pointer on
//! the Layers panel alone.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, panel_harness};

/// A layer at 70 % opacity and fill.
fn harness() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.setProps", json!({"opacity": 0.7, "fill": 0.7})).unwrap();
    panel_harness(s)
}

/// The text the focused field reports selected to assistive technology: empty for a caret.
fn selected_text(h: &H, name: &str) -> Option<String> {
    let node = h.get_by_role_and_label(Role::SpinButton, name);
    assert!(node.is_focused(), "{name} has the focus");
    node.accesskit_node().text_selection().map(|range| if range.is_degenerate() { String::new() } else { range.text() })
}

fn click_field(h: &mut H, name: &str, times: usize) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    for _ in 0..times {
        crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
    }
}

#[test]
fn a_single_click_places_a_caret() {
    let mut h = harness();
    for name in ["Opacity", "Fill"] {
        click_field(&mut h, name, 1);
        let selected = selected_text(&h, name).expect("the focused field reports its caret");
        assert_eq!(selected, "", "a single click in {name} selects nothing");
    }
}

#[test]
fn a_double_click_selects_the_whole_value() {
    let mut h = harness();
    for name in ["Opacity", "Fill"] {
        click_field(&mut h, name, 2);
        let selected = selected_text(&h, name).expect("the focused field reports its selection");
        assert!(selected.starts_with("70"), "a double-click in {name} selects the value: {selected:?}");
    }
}
