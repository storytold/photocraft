//! The ten OpenType features on the third page of Character Style Options (#28093).

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use crate::character_style_options_basic_tests::{Window, click, control, opened, stored, text_style, window};
use crate::panels::type_panels_ui::options_dialog;

/// The boxes, column by column, and their tags.
const BOXES: [(&str, &str); 10] = [
    ("Standard Ligatures", "liga"),
    ("Contextual Alternates", "calt"),
    ("Discretionary Ligatures", "dlig"),
    ("Swash", "swsh"),
    ("Oldstyle", "onum"),
    ("Stylistic Alternates", "salt"),
    ("Titling Alternates", "titl"),
    ("Ornaments", "ornm"),
    ("Ordinals", "ordn"),
    ("Fractions", "frac"),
];

/// [`opened`], on the page OpenType Features.
fn opentype(attrs: Value) -> (Window, [u64; 2]) {
    let (mut h, layers) = opened(attrs);
    click(&mut h, Role::ListItem, "OpenType Features");
    (h, layers)
}

/// The tags of the ticked boxes.
fn ticked(h: &Window) -> Vec<&'static str> {
    BOXES.into_iter().filter(|(name, _)| control(h, Role::CheckBox, name).2 == Some(Toggled::True)).map(|(_, tag)| tag).collect()
}

#[test]
fn ten_boxes_are_off_in_an_empty_style_and_ticking_all_reaches_every_layer() {
    let (mut h, layers) = opentype(json!({}));
    assert_eq!(ticked(&h), [""; 0], "Standard Ligatures and Contextual Alternates too");
    for (name, _) in BOXES {
        let node = h.query_all_by_role(Role::CheckBox).find(|n| n.accesskit_node().label().as_deref() == Some(name)).expect(name);
        assert!(!node.accesskit_node().is_disabled(), "{name}");
    }
    let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
    assert!(BOXES.iter().all(|(name, _)| dialog.contains_rect(control(&h, Role::CheckBox, name).0)), "the page fits its dialog: {dialog}");
    for (name, _) in BOXES {
        click(&mut h, Role::CheckBox, name);
    }
    assert_eq!(ticked(&h), BOXES.map(|(_, tag)| tag));
    click(&mut h, Role::Button, "OK");
    let attrs = stored(&h);
    assert_eq!(attrs["ligatures"], json!(true), "stored, not only the default of text");
    assert!(attrs["features"].as_array().unwrap().contains(&json!({"tag": "calt", "value": 1})), "stored, not only the default of text: {attrs}");
    for layer in layers {
        let style = text_style(&h, layer);
        assert!(BOXES.iter().all(|(_, tag)| photocraft_engine::type_extra_cmds::feature_on(&style, tag)), "{style:?}");
    }
}

#[test]
fn a_box_ticked_and_unticked_stores_off_and_the_others_store_nothing() {
    let (mut h, layers) = opentype(json!({"size": 20}));
    for name in ["Standard Ligatures", "Contextual Alternates", "Fractions"] {
        click(&mut h, Role::CheckBox, name);
        click(&mut h, Role::CheckBox, name);
    }
    click(&mut h, Role::Button, "OK");
    let features = json!([{"tag": "calt", "value": 0}, {"tag": "frac", "value": 0}]);
    assert_eq!(stored(&h), json!({"size_pt": 20.0, "ligatures": false, "features": features}));
    assert!(layers.iter().all(|layer| !text_style(&h, *layer).ligatures), "off reaches the text, which has ligatures by default");
}

#[test]
fn a_style_shows_the_features_it_holds_and_keeps_the_tags_the_page_lacks() {
    let held = json!([{"tag": "ss01", "value": 1}, {"tag": "onum", "value": 1}, {"tag": "cv01", "value": 3}, {"tag": "swsh", "value": 0}]);
    let (mut h, _) = opentype(json!({"discretionary_ligatures": true, "features": held}));
    assert_eq!(ticked(&h), ["dlig", "onum"]);
    click(&mut h, Role::CheckBox, "Oldstyle");
    click(&mut h, Role::CheckBox, "Swash");
    click(&mut h, Role::Button, "OK");
    let features = json!([{"tag": "ss01", "value": 1}, {"tag": "onum", "value": 0}, {"tag": "cv01", "value": 3}, {"tag": "swsh", "value": 1}]);
    assert_eq!(stored(&h), json!({"discretionary_ligatures": true, "features": features}));
}

/// A newer file's style can hold an entry this build cannot read, which the command refuses.
#[test]
fn a_box_switches_in_a_style_with_an_unreadable_entry() {
    let (mut h, _, style) = window(false, json!({}));
    let held = json!([{"tag": "onum", "value": "future"}, {"tag": "ss01", "value": 1}]);
    h.state_mut()
        .session
        .edit("Newer file", |doc, _| {
            doc.text_styles.char_style_mut(style).unwrap().attrs.insert("features".into(), held);
            Ok(())
        })
        .unwrap();
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    click(&mut h, Role::ListItem, "OpenType Features");
    click(&mut h, Role::CheckBox, "Oldstyle");
    assert_eq!(ticked(&h), ["onum"]);
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"features": [{"tag": "ss01", "value": 1}, {"tag": "onum", "value": 1}]}));
}

#[test]
fn two_boxes_switched_in_one_pass_are_both_stored() {
    let (mut h, _) = opentype(json!({}));
    for name in ["Swash", "Fractions"] {
        let node = h.query_all_by_role(Role::CheckBox).find(|n| n.accesskit_node().label().as_deref() == Some(name)).expect(name);
        node.click_accesskit();
    }
    h.run_steps(2);
    assert_eq!(ticked(&h), ["swsh", "frac"]);
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"features": [{"tag": "swsh", "value": 1}, {"tag": "frac", "value": 1}]}));
}
