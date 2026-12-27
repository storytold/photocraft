//! What a character style does not set looks blank in Character Style Options, an edit alone sets it, and an emptied
//! field unsets it (#28095).

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::character_style_options_basic_tests::{Window, choose, click, control, opened, pending, stored, text_style};
use crate::panels::type_panels_ui::color_picker::{self, Kind};

const SWITCHES: [(&str, &str); 4] =
    [("Strikethrough", "strikethrough"), ("Underline", "underline"), ("Faux Bold", "faux_bold"), ("Faux Italic", "faux_italic")];

/// Types `text` over what the field `label` holds, or empties it, and leaves it with Tab.
fn enter(h: &mut Window, label: &str, text: &str) {
    click(h, Role::SpinButton, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.key_press(Key::Delete);
    if !text.is_empty() {
        h.event(Event::Text(text.to_owned()));
    }
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// The value the control of `role` named `label` reads.
fn read(h: &Window, role: Role, label: &str) -> String {
    control(h, role, label).1.unwrap_or_default()
}

/// The well of the Color row.
fn well(h: &Window) -> String {
    read(h, Role::ColorWell, "Text color")
}

/// The family the Font family field shows.
fn family(h: &Window) -> String {
    let shown: Vec<String> = h.query_all_by_label("Font family").map(|n| n.accesskit_node().value().unwrap_or_default()).collect();
    assert!(!shown.is_empty(), "the family field is there");
    shown.into_iter().find(|shown| !shown.is_empty()).unwrap_or_default()
}

fn style_is_greyed(h: &Window) -> bool {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Style");
    h.query_all_by_role(Role::ComboBox).find(named).expect("the Style list").accesskit_node().is_disabled()
}

fn advanced(h: &mut Window) {
    click(h, Role::ListItem, "Advanced Character Formats");
}

#[test]
fn an_empty_style_shows_blank_controls_and_ok_stores_nothing() {
    let (mut h, _) = opened(json!({}));
    for field in ["Font size", "Leading", "Kerning", "Tracking"] {
        assert_eq!(read(&h, Role::SpinButton, field), "", "{field}");
    }
    assert_eq!((family(&h), read(&h, Role::ComboBox, "Style")), (String::new(), String::new()));
    assert!(style_is_greyed(&h), "no family, no style");
    assert_eq!(well(&h), "Not set");
    let boxes = SWITCHES.map(|(name, _)| control(&h, Role::CheckBox, name));
    assert!(boxes.windows(2).all(|pair| pair[0].0.bottom() <= pair[1].0.top()), "one below the other in this order");
    assert!(boxes.windows(2).all(|pair| (pair[0].0.left() - pair[1].0.left()).abs() < 1.0), "in one column");
    assert!(boxes.iter().all(|(_, _, on)| *on == Some(Toggled::False)));
    assert!(!h.query_all_by_role(Role::CheckBox).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Include"))));
    advanced(&mut h);
    assert_eq!(read(&h, Role::SpinButton, "Baseline shift"), "");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({}));
}

#[test]
fn typing_sets_only_that_attribute_and_emptying_it_unsets_it() {
    let (mut h, layers) = opened(json!({}));
    let inherited = text_style(&h, layers[0]);
    for (page, field, typed, attr) in
        [(false, "Font size", "33", "size_pt"), (false, "Tracking", "50", "tracking"), (true, "Baseline shift", "4", "baseline_shift_pt")]
    {
        if page {
            advanced(&mut h);
        }
        enter(&mut h, field, typed);
        assert_eq!(pending(&h), json!({attr: typed.parse::<f64>().unwrap()}), "{field}: nothing inherited comes along");
        enter(&mut h, field, "");
        assert_eq!((pending(&h), read(&h, Role::SpinButton, field)), (json!({}), String::new()), "{field}");
    }
    enter(&mut h, "Baseline shift", "4");
    click(&mut h, Role::Button, "OK");
    let style = text_style(&h, layers[0]);
    assert_eq!((style.baseline_shift_pt, style.size_pt), (4.0, inherited.size_pt), "the rest is inherited as before");
}

#[test]
fn an_emptied_or_passed_leading_is_automatic() {
    for attrs in [json!({}), json!({"leading_pt": 30.0})] {
        let (mut h, _) = opened(attrs.clone());
        if attrs == json!({}) {
            enter(&mut h, "Font size", "20");
            // Tab from Size goes into its neighbour, and one more passes Leading.
            let on_leading = |h: &Window| h.get_by_role_and_label(Role::SpinButton, "Leading").accesskit_node().is_focused();
            for _ in 0..4 {
                if !on_leading(&h) {
                    h.key_press(Key::Tab);
                    h.run_steps(4);
                }
            }
            assert!(on_leading(&h), "Tab reaches Leading");
            assert!(pending(&h).get("leading_pt").is_none());
            h.key_press(Key::Tab);
            h.run_steps(4);
        } else {
            enter(&mut h, "Leading", "");
        }
        assert_eq!(pending(&h).get("leading_pt"), Some(&Value::Null), "{attrs}");
        assert_ne!(read(&h, Role::SpinButton, "Leading"), "", "{attrs}: it no longer reads as unset");
    }
}

/// Types `text` over what the Font family field holds and takes it with Enter.
fn pick_family(h: &mut Window, text: &str) {
    h.query_all_by_label("Font family").next().expect("the family field").click();
    h.run_steps(8);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.query_all_by_label("Font family").next().expect("the family field").type_text(text);
    h.run_steps(8);
    h.key_press(Key::Enter);
    h.run_steps(8);
}

#[test]
fn a_picked_family_brings_nothing_inherited_and_makes_its_styles_available() {
    // Part of a name takes the first result, a face of the family: its style comes along.
    let (mut h, _) = opened(json!({}));
    pick_family(&mut h, "JetBrains");
    let (set, face) = (pending(&h), read(&h, Role::ComboBox, "Style"));
    assert_eq!((&set["font_family"], &set["font_style"]), (&json!("JetBrains Mono"), &json!(face)));
    assert!(crate::type_tool::styles("JetBrains Mono").contains(&face), "{face}");
    assert!(["size_pt", "leading_pt", "tracking", "color"].iter().all(|key| set.get(key).is_none()), "{set}");

    // The whole name sets the family alone.
    let (mut h, _) = opened(json!({}));
    pick_family(&mut h, "Inter");
    assert_eq!((pending(&h), family(&h)), (json!({"font_family": "Inter"}), "Inter".to_owned()));
    assert!(!style_is_greyed(&h));
    let shown = read(&h, Role::ComboBox, "Style");
    let styles = crate::type_tool::styles("Inter");
    assert!(styles.contains(&shown), "{shown}");
    let other = styles.iter().find(|style| **style != shown).expect("another style of the family");
    choose(&mut h, "Style", other);
    assert_eq!((&pending(&h)["font_style"], read(&h, Role::ComboBox, "Style")), (&json!(other), other.clone()));
}

#[test]
fn the_switches_store_off_once_touched_and_show_what_is_stored() {
    let (mut h, _) = opened(json!({"underline": false, "faux_italic": true}));
    let ticked = |h: &Window, name| control(h, Role::CheckBox, name).2 == Some(Toggled::True);
    assert_eq!((ticked(&h, "Underline"), ticked(&h, "Faux Italic")), (false, true), "what the style stores");
    for (name, attr) in SWITCHES {
        let first = !ticked(&h, name);
        for on in [first, !first] {
            click(&mut h, Role::CheckBox, name);
            assert_eq!((&pending(&h)[attr], ticked(&h, name)), (&json!(on), on), "{name}");
        }
    }
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"underline": false, "faux_italic": true, "strikethrough": false, "faux_bold": false}));
}

#[test]
fn the_picker_of_an_unset_colour_starts_at_white_and_cancel_leaves_it_unset() {
    let (mut h, layers) = opened(json!({}));
    let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
    let color = |h: &Window| {
        let open = h.state().framework.dialogs.open_dialogs().into_iter().rev().find_map(|open| open.fields.and_then(|f| f.get("color").cloned()));
        open.expect("the picker is open").as_str().unwrap_or_default().trim_start_matches('#').to_ascii_lowercase()
    };
    click(&mut h, Role::ColorWell, "Text color");
    assert_eq!(color(&h), "ffffff");
    let picker = h.state().framework.dialogs.stack().top().unwrap();
    crate::dialogs::testing::cancel(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    assert_eq!((pending(&h), well(&h)), (json!({}), "Not set".to_owned()));

    let picker = color_picker::open(h.state_mut(), Kind::Character, id).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, picker, "color", json!("#00ff00")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    assert_ne!(well(&h), "Not set");
    click(&mut h, Role::Button, "OK");
    let rgba = text_style(&h, layers[0]).color.to_rgba8();
    assert_eq!(rgba, [0, 255, 0, 255]);
}

#[test]
fn a_colour_picked_after_the_style_dropped_its_own_shows_on_the_canvas() {
    let (mut h, layers) = opened(json!({"color": "#ff0000"}));
    let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
    let ctx = h.ctx.clone();
    let options = h.state().framework.dialogs.stack().top().unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, options, "attrs", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!((pending(&h), well(&h)), (json!({}), "Not set".to_owned()), "the style dropped its red");
    let picker = color_picker::open(h.state_mut(), Kind::Character, id).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, picker, "color", json!("#00ff00")).unwrap();
    let (doc, _) = color_picker::display_doc(h.state_mut(), 0).expect("the canvas shows the picked colour");
    let LayerContent::Text(text) = &doc.layer(LayerId(layers[0])).unwrap().content else { panic!("a type layer") };
    assert_eq!(text.char_runs()[0].style.color.to_rgba8(), [0, 255, 0, 255]);
}
