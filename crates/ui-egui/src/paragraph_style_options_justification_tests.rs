//! The Justification page of Paragraph Style Options (#29173): typed percents are held to the row's present limits, and
//! OK stores only what changed.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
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

/// Types into a field, closes the alerts it opened and answers how many there were.
fn enter(h: &mut Window, field: &str, text: &str) -> usize {
    type_number(h, field, text);
    let alerts = h.query_all_by_role(Role::AlertDialog).count();
    close_alert(h);
    h.run_steps(SETTLE);
    alerts
}

#[test]
fn typed_percents_keep_the_row_in_order_and_ok_stores_only_the_changes() {
    let (mut h, layer, style) = window(true);
    let own = window(true).0.state().session.active().unwrap().doc.text_styles.paragraph[0].para_attrs.clone();
    open(&mut h, style);
    let before = state(&h, layer);
    let (minimum, maximum) = ("Word Spacing: Minimum", "Word Spacing: Maximum");
    assert_eq!(enter(&mut h, minimum, "200"), 1, "past the row's maximum");
    assert_eq!(word(&h), [133, 133, 133], "the nearest limit, and Desired follows");
    assert_eq!(enter(&mut h, minimum, "0"), 0);
    assert_eq!(word(&h), [0, 133, 133], "Desired does not go back");
    assert_eq!(enter(&mut h, maximum, "110"), 0);
    assert_eq!(word(&h), [0, 110, 110]);

    // An emptied field is reported and never becomes 0 %.
    assert_eq!(enter(&mut h, "Auto Leading", "150"), 0);
    for (field, text) in [("Auto Leading", ""), ("Letter Spacing: Desired", "")] {
        assert_eq!(enter(&mut h, field, text), 1, "{field} emptied");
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
}
