//! The Justification page of Paragraph Style Options (#29173): typed percents are held to the row's present limits, and
//! OK stores only what changed.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use crate::character_style_options_basic_tests::{close_alert, type_number};
use crate::character_style_options_dialog_tests::{SETTLE, Window, click, fields, set, state, window};
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

fn open(h: &mut Window, style: u32) {
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(SETTLE);
    set(h, "page", json!("justification")).unwrap();
}

/// The minimum, desired and maximum of a spacing in whole percent.
fn percents(range: &Value) -> [i64; 3] {
    ["minimum", "desired", "maximum"].map(|key| (range[key].as_f64().unwrap_or(f64::NAN) * 100.0).round() as i64)
}

/// The pending style's word spacing.
fn word(h: &Window) -> [i64; 3] {
    percents(&fields(h)["attrs"]["word_spacing"])
}

/// Types into a field and answers the message of the alert it opened, which it closes; empty when there was none.
fn enter(h: &mut Window, field: &str, text: &str) -> String {
    type_number(h, field, text);
    let open = h.state().framework.dialogs.open_dialogs();
    let messages: Vec<&str> = open.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
    assert!(messages.len() < 2, "{messages:?}");
    let message = messages.concat();
    close_alert(h);
    h.run_steps(SETTLE);
    message
}

/// The number a field shows.
fn shown(h: &Window, field: &str) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, field).accesskit_node().numeric_value().unwrap_or(f64::NAN)
}

#[test]
fn typed_percents_keep_the_row_in_order_and_ok_stores_only_the_changes() {
    let (mut h, layer, style) = window(true);
    let own = window(true).0.state().session.active().unwrap().doc.text_styles.paragraph[0].para_attrs.clone();
    open(&mut h, style);
    let before = state(&h, layer);
    let (minimum, maximum) = ("Word Spacing: Minimum", "Word Spacing: Maximum");
    for (row, percents) in [("Word Spacing:", [80.0, 100.0, 133.0]), ("Letter Spacing:", [0.0; 3]), ("Glyph Scaling:", [100.0; 3])] {
        assert_eq!(["Minimum", "Desired", "Maximum"].map(|column| shown(&h, &format!("{row} {column}"))), percents, "{row}");
    }
    assert_eq!(shown(&h, "Auto Leading"), 120.0);

    let alert = enter(&mut h, minimum, "200");
    assert!(alert.contains("133") && !alert.contains("1000"), "names the row's present limit: {alert}");
    assert_eq!(word(&h), [133, 133, 133], "the nearest limit, and Desired follows");
    assert_eq!(enter(&mut h, minimum, "0"), "");
    assert_eq!(word(&h), [0, 133, 133], "Desired does not go back");
    assert_eq!(enter(&mut h, maximum, "110"), "");
    assert_eq!(word(&h), [0, 110, 110]);

    // The other rows have limits of their own, letter spacing also below zero.
    let alert = enter(&mut h, "Letter Spacing: Minimum", "-150");
    assert!(alert.contains("100") && shown(&h, "Letter Spacing: Minimum") == -100.0, "{alert}");
    enter(&mut h, "Letter Spacing: Minimum", "0");
    assert!(enter(&mut h, "Glyph Scaling: Maximum", "300").contains("200"));
    assert_eq!(shown(&h, "Glyph Scaling: Maximum"), 200.0);

    // An emptied field and a lone minus are reported and never become 0 %. A unit ends the number.
    assert_eq!(enter(&mut h, "Auto Leading", "150%5"), "");
    for (field, text, kept) in [("Auto Leading", "", 150.0), ("Letter Spacing: Desired", "", 0.0), ("Word Spacing: Desired", "-", 110.0)] {
        assert_ne!(enter(&mut h, field, text), "", "{field} {text:?}");
        assert_eq!(shown(&h, field), kept, "{field} {text:?}");
    }
    let attrs = fields(&h)["attrs"].clone();
    assert!((attrs["auto_leading"].as_f64().unwrap() - 1.5).abs() < 1e-6, "{attrs}");
    // A value back at the one it opened with is no attribute of the style.
    enter(&mut h, "Glyph Scaling: Maximum", "120");
    assert!(fields(&h)["attrs"].get("glyph_scaling").is_some());
    enter(&mut h, "Glyph Scaling: Maximum", "100");
    assert_eq!(state(&h, layer), before, "nothing reaches the document before OK");

    click(&mut h, "OK");
    assert_eq!(state(&h, layer).2, before.2 + 1);
    let st = h.state().session.active().unwrap();
    let stored = &st.doc.text_styles.paragraph[0].para_attrs;
    let mut keys: Vec<&str> = own.keys().map(String::as_str).chain(["auto_leading", "word_spacing"]).collect();
    keys.sort_unstable();
    let mut now: Vec<&str> = stored.keys().map(String::as_str).collect();
    now.sort_unstable();
    assert_eq!(now, keys);
    let photocraft_doc::LayerContent::Text(text) = &st.doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("a type layer") };
    let used = json!(text.paragraph_runs()[0].style);
    assert_eq!(percents(&used["word_spacing"]), [0, 110, 110], "the text using the style has the change");
    assert!((used["auto_leading"].as_f64().unwrap() - 1.5).abs() < 1e-6, "{used}");
}

#[test]
fn a_label_drag_that_comes_back_leaves_desired_where_it_was() {
    let (mut h, _, style) = window(true);
    open(&mut h, style);
    let start = h.get_all_by_label("Word Spacing:").next().expect("the row's label").rect().center();
    h.event(Event::PointerMoved(start));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for step in 1..=4 {
        h.event(Event::PointerMoved(start + egui::vec2(100.0 * step as f32, 0.0)));
        h.run_steps(2);
    }
    let [minimum, desired, _] = word(&h);
    assert!(minimum > 100 && desired == minimum, "Desired follows the drag: {:?}", word(&h));
    h.event(Event::PointerMoved(start));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(SETTLE);
    assert_eq!([shown(&h, "Word Spacing: Minimum"), shown(&h, "Word Spacing: Desired")], [80.0, 100.0]);
}
