//! #29171: the Composition page of Paragraph Style Options sets the style's line composer.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::character_style_options_dialog_tests::{SETTLE, Window, click, fields, key, pointer, set, window};
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

fn open(h: &mut Window, style: u32) {
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(SETTLE);
    set(h, "page", json!("composition")).unwrap();
    h.run_steps(SETTLE);
}

/// Picks `choice` in the Composer list, which shows `shown`.
fn pick(h: &mut Window, shown: &str, choice: &str) {
    let list = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Composer"))
        .expect("the Composer list");
    assert_eq!(list.accesskit_node().value().as_deref(), Some(shown));
    let at = list.rect().center();
    pointer(h, at, Modifiers::NONE, 1);
    click(h, choice);
}

#[test]
fn the_composer_list_sets_the_style_and_shows_it_again() {
    let (mut h, _, style) = window(true);
    let stored = |h: &Window| h.state().session.active().unwrap().doc.text_styles.paragraph[0].para_attrs.get("every_line_composer").cloned();
    open(&mut h, style);
    pick(&mut h, "Single-line Composer", "Single-line Composer");
    assert_eq!(fields(&h)["attrs"].get("every_line_composer"), None, "the shown value is no change");
    pick(&mut h, "Single-line Composer", "Every-line Composer");
    assert_eq!(stored(&h), None, "nothing reaches the style before OK");
    click(&mut h, "OK");
    assert_eq!(stored(&h), Some(json!(true)));
    open(&mut h, style);
    pick(&mut h, "Every-line Composer", "Single-line Composer");
    assert_eq!(fields(&h)["attrs"]["every_line_composer"], json!(false));
    key(&mut h, Key::Escape);
    assert!(options_dialog::current(h.state()).is_none(), "Escape closes the dialog");
    assert_eq!(stored(&h), Some(json!(true)), "Cancel leaves the style");
}
