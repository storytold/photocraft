//! Kerning, case, position, Roman alignment, the scales, the language and the OpenType features of a paragraph style
//! on the character pages of its options (#29170): every control shows what the style results in.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::text::{Caps, FontBaseline, Kerning};
use serde_json::{Value, json};

use crate::character_style_options_advanced_tests::{enter, language, shown};
use crate::character_style_options_basic_tests::{ROMAN, Window, choose, click, control, open_kerning_list, pick, text_style, window};
use crate::character_style_options_opentype_tests::ticked;
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

const PAGES: [&str; 3] = ["Basic Character Formats", "Advanced Character Formats", "OpenType Features"];

fn open(h: &mut Window, style: u32) {
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(4);
}

fn page(h: &mut Window, page: &str) {
    click(h, Role::ListItem, page);
}

/// The character attributes the stored style sets.
fn stored(h: &Window) -> Value {
    json!(h.state().session.active().unwrap().doc.text_styles.paragraph[0].char_attrs)
}

/// What the three pages show: the values, whether the Roman alignment is on, and the ticked features.
fn seen(h: &mut Window) -> ([Option<String>; 5], bool, Vec<&'static str>) {
    page(h, PAGES[0]);
    let value = |h: &Window, role: Role, label: &str| control(h, role, label).1;
    let basic = [value(h, Role::SpinButton, "Kerning"), value(h, Role::ComboBox, "Case"), value(h, Role::ComboBox, "Position")];
    let roman = control(h, Role::CheckBox, ROMAN);
    let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
    assert!(dialog.contains_rect(roman.0), "the page fits its dialog: {dialog} {}", roman.0);
    page(h, PAGES[1]);
    let [kerning, case, position] = basic;
    let scales = ["Vertical scale", "Horizontal scale"].map(|label| Some(shown(h, label)));
    let [vertical, horizontal] = scales;
    page(h, PAGES[2]);
    ([kerning, case, position, vertical, horizontal], roman.2 == Some(Toggled::True), ticked(h))
}

fn texts(values: [&str; 5]) -> [Option<String>; 5] {
    values.map(|value| Some(value.to_owned()))
}

#[test]
fn a_style_that_sets_nothing_shows_full_values_and_ok_stores_none() {
    let (mut h, _, style) = window(true, json!({"size": 20}));
    open(&mut h, style);
    assert_eq!(seen(&mut h), (texts(["Metrics", "Normal", "Normal", "100", "100"]), true, vec!["liga", "calt"]));
    page(&mut h, PAGES[1]);
    assert_eq!(language(&h).as_deref(), Some("—"), "no language is claimed, as in the Character panel");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"size_pt": 20.0}));
}

/// The style inherits a stylistic set from Basic Paragraph, whose list a change replaces.
#[test]
fn changes_reach_every_layer_keep_other_tags_and_show_again() {
    let (mut h, layers, style) = window(true, json!({"kerning": 35}));
    let base = json!({"id": 0, "attrs": {"features": [{"tag": "ss01", "value": 1}, {"tag": "cv01", "value": 3}]}});
    h.state_mut().run("type.paragraphStyle.set", base).unwrap();
    open(&mut h, style);
    assert_eq!(shown(&h, "Kerning"), "35", "a typed number is shown");
    open_kerning_list(&mut h);
    pick(&mut h, "Metrics");
    choose(&mut h, "Case", "Small Caps");
    choose(&mut h, "Position", "Superscript");
    click(&mut h, Role::CheckBox, ROMAN);
    page(&mut h, PAGES[1]);
    enter(&mut h, "Vertical scale", "120");
    enter(&mut h, "Horizontal scale", "80");
    choose(&mut h, "Language", "Arabic");
    page(&mut h, PAGES[2]);
    for name in ["Standard Ligatures", "Contextual Alternates", "Fractions"] {
        click(&mut h, Role::CheckBox, name);
    }
    click(&mut h, Role::Button, "OK");
    let attrs = stored(&h);
    let features = json!([{"tag": "ss01", "value": 1}, {"tag": "cv01", "value": 3}, {"tag": "calt", "value": 0}, {"tag": "frac", "value": 1}]);
    assert_eq!((&attrs["features"], &attrs["rotate_roman"]), (&features, &json!(true)));
    for layer in layers {
        let text = text_style(&h, layer);
        assert_eq!((text.kerning, text.kern, text.caps, text.baseline), (Kerning::Metrics, 0.0, Caps::SmallCaps, FontBaseline::Superscript));
        assert_eq!((text.vertical_scale, text.horizontal_scale, text.language.as_deref()), (1.2, 0.8, Some("ar")));
        assert!(text.rotate_roman && !text.ligatures);
        assert_eq!(json!(text.features), features);
    }
    open(&mut h, style);
    assert_eq!(seen(&mut h), (texts(["Metrics", "Small Caps", "Superscript", "120", "80"]), false, vec!["frac"]));
    page(&mut h, PAGES[1]);
    assert_eq!(language(&h).as_deref(), Some("Arabic"));
}

/// Basic Paragraph's alternate 3 is on, and switching its box off and on again does not make it alternate 1.
#[test]
fn boxes_switched_back_store_nothing_and_kerning_is_stored_with_its_number() {
    let (mut h, _, style) = window(true, json!({"size": 20}));
    let base = json!({"id": 0, "attrs": {"features": [{"tag": "salt", "value": 3}]}});
    h.state_mut().run("type.paragraphStyle.set", base).unwrap();
    open(&mut h, style);
    page(&mut h, PAGES[2]);
    let opening = ticked(&h);
    assert!(opening.contains(&"salt"), "{opening:?}");
    for name in ["Fractions", "Contextual Alternates", "Stylistic Alternates"] {
        click(&mut h, Role::CheckBox, name);
        assert_ne!(ticked(&h), opening, "{name}");
        click(&mut h, Role::CheckBox, name);
    }
    assert_eq!(ticked(&h), opening);
    page(&mut h, PAGES[0]);
    open_kerning_list(&mut h);
    pick(&mut h, "Optical");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"size_pt": 20.0, "kerning": "Optical", "kern": 0.0}));

    // A number over another number, and a list a command set, which edits of another field and box leave alone.
    let base = json!({"id": 0, "attrs": {"kerning": 50}});
    h.state_mut().run("type.paragraphStyle.set", base).unwrap();
    h.state_mut().run("type.paragraphStyle.set", json!({"id": style, "clear": ["kerning", "kern"]})).unwrap();
    open(&mut h, style);
    let (ctx, id) = (h.ctx.clone(), h.state().framework.dialogs.stack().top().expect("the dialog"));
    let set = json!({"size_pt": 20.0, "features": [{"tag": "salt", "value": 2}, {"tag": "calt", "value": 1}]});
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "attrs", set.clone()).unwrap();
    h.run_steps(4);
    page(&mut h, PAGES[2]);
    click(&mut h, Role::CheckBox, "Fractions");
    click(&mut h, Role::CheckBox, "Fractions");
    page(&mut h, PAGES[0]);
    enter(&mut h, "Kerning", "60");
    click(&mut h, Role::Button, "OK");
    let stored = stored(&h);
    assert_eq!((&stored["kerning"], &stored["kern"]), (&json!("Off"), &json!(60.0)));
    assert_eq!(stored["features"], set["features"]);
}

/// A command sets features while the options are open, on the style itself or on Basic Paragraph: a box switched before
/// or after it changes its own feature only.
#[test]
fn a_box_keeps_the_features_a_command_set_meanwhile() {
    for on_basic in [false, true] {
        for box_first in [false, true] {
            let (mut h, _, style) = window(true, json!({"size": 20}));
            open(&mut h, style);
            page(&mut h, PAGES[2]);
            if box_first {
                click(&mut h, Role::CheckBox, "Fractions");
            }
            let id = if on_basic { 0 } else { style };
            h.state_mut().run("type.paragraphStyle.set", json!({"id": id, "attrs": {"features": [{"tag": "ss01", "value": 1}]}})).unwrap();
            h.run_steps(4);
            if !box_first {
                click(&mut h, Role::CheckBox, "Fractions");
            }
            click(&mut h, Role::Button, "OK");
            let expected = json!([{"tag": "ss01", "value": 1}, {"tag": "frac", "value": 1}]);
            assert_eq!(stored(&h)["features"], expected, "on Basic Paragraph: {on_basic}, box first: {box_first}");
        }
    }
}

/// A tag the style lists twice: the first entry is the switch, so an edit of it stays one when a command changes the style.
#[test]
fn a_box_of_a_tag_the_style_lists_twice_keeps_its_edit_through_a_command() {
    let (mut h, _, style) = window(true, json!({"size": 20, "features": [{"tag": "frac", "value": 0}, {"tag": "frac", "value": 1}]}));
    open(&mut h, style);
    page(&mut h, PAGES[2]);
    click(&mut h, Role::CheckBox, "Fractions");
    h.state_mut().run("type.paragraphStyle.set", json!({"id": style, "attrs": {"size": 30}})).unwrap();
    h.run_steps(4);
    assert!(ticked(&h).contains(&"frac"), "Fractions is still ticked");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h)["features"][0], json!({"tag": "frac", "value": 1}));
}
