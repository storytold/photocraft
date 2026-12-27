//! The two scales and the language on the second page of Character Style Options (#28053).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::character_style_options_basic_tests::{Window, choose, click, control, listed, opened, pending, stored, text_style, window};
use crate::panels::type_panels_ui::options_dialog;

const SCALES: [(&str, &str); 2] = [("Vertical scale", "vertical_scale"), ("Horizontal scale", "horizontal_scale")];

/// [`opened`], on the page Advanced Character Formats.
fn advanced(attrs: Value) -> (Window, [u64; 2]) {
    let (mut h, layers) = opened(attrs);
    click(&mut h, Role::ListItem, "Advanced Character Formats");
    (h, layers)
}

/// Types `text` over what the field `label` holds, or empties it, and commits with Tab.
fn enter(h: &mut Window, label: &str, text: &str) {
    click(h, Role::SpinButton, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    if text.is_empty() {
        h.key_press(Key::Delete);
    } else {
        h.event(Event::Text(text.to_owned()));
    }
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// The text the field `label` shows, without its unit.
fn shown(h: &Window, label: &str) -> String {
    control(h, Role::SpinButton, label).1.unwrap_or_default().trim_end_matches('%').trim().to_owned()
}

fn language(h: &Window) -> Option<String> {
    control(h, Role::ComboBox, "Language").1
}

#[test]
fn the_second_page_places_the_three_controls_beside_and_below_baseline_shift() {
    let (h, _) = advanced(json!({}));
    let rect = |label: &str| -> Rect { control(&h, Role::SpinButton, label).0 };
    let line = [rect("Vertical scale"), rect("Horizontal scale"), rect("Baseline shift")];
    assert!(line.windows(2).all(|pair| pair[0].right() <= pair[1].left() && pair[0].y_range().contains(pair[1].center().y)), "{line:?}");
    let language = control(&h, Role::ComboBox, "Language").0;
    assert!(line.iter().all(|field| field.bottom() <= language.top()), "{line:?} {language}");
    let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
    assert!(dialog.contains_rect(line[2]) && dialog.contains_rect(language), "the page fits its dialog: {dialog}");
}

#[test]
fn an_unset_scale_is_blank_and_an_unset_language_reads_multiple() {
    let (mut h, _) = advanced(json!({"size": 20}));
    for (label, _) in SCALES {
        assert_eq!(shown(&h, label), "", "{label}");
        enter(&mut h, label, "");
    }
    assert_eq!(language(&h).as_deref(), Some("Multiple"));
    click(&mut h, Role::ComboBox, "Language");
    // A long list only has the rows it draws, so the top of it is compared.
    let names = crate::type_tool::language_entries().into_iter().map(|(_, name)| name);
    let (rows, expected) = (listed(&h), std::iter::once("Multiple".to_owned()).chain(names).collect::<Vec<_>>());
    assert!(rows.len() > 5 && expected.starts_with(&rows), "the Character panel's list: {rows:?}");
    let greyed = |h: &Window, name: &str| {
        let row = h.query_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some(name));
        row.expect("the row").accesskit_node().is_disabled()
    };
    assert!(greyed(&h, "Multiple") && !greyed(&h, "Arabic"));
    h.key_press(Key::Escape);
    h.run_steps(5);
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"size_pt": 20.0}), "passing the controls sets nothing");
}

#[test]
fn a_scale_ends_at_its_limits_keeps_zero_and_is_unset_when_emptied() {
    let (mut h, _) = advanced(json!({"size": 20}));
    let fraction = format!("150{}4", craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator());
    for (label, attr) in SCALES {
        for (typed, share) in [(fraction.as_str(), 1.5), ("5000", 10.0), ("-20", 0.0), ("80", 0.8), ("0", 0.0)] {
            enter(&mut h, label, typed);
            assert_eq!(pending(&h), json!({"size_pt": 20.0, attr: share}), "{label}: {typed}");
        }
        assert_eq!(shown(&h, label), "0", "{label}");
        enter(&mut h, label, "");
        assert_eq!((pending(&h), shown(&h, label)), (json!({"size_pt": 20.0}), String::new()), "{label}");
    }
    enter(&mut h, "Vertical scale", "0");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"size_pt": 20.0, "vertical_scale": 0.0}));
}

#[test]
fn the_values_reach_every_layer_of_the_style_in_one_step() {
    let (mut h, layers) = advanced(json!({"size": 20}));
    let steps = |h: &Window| h.state().session.active().unwrap().history.past_len();
    let before = steps(&h);
    enter(&mut h, "Vertical scale", "120");
    enter(&mut h, "Horizontal scale", "80");
    choose(&mut h, "Language", "Arabic");
    assert_eq!(language(&h).as_deref(), Some("Arabic"));
    click(&mut h, Role::Button, "OK");
    for layer in layers {
        let style = text_style(&h, layer);
        assert_eq!((style.vertical_scale, style.horizontal_scale, style.language.as_deref()), (1.2, 0.8, Some("ar")), "{:?}", LayerId(layer));
    }
    assert_eq!(steps(&h), before + 1);
}

#[test]
fn a_style_that_holds_the_values_shows_them_and_loses_only_the_emptied_one() {
    let (mut h, layers) = advanced(json!({"verticalScale": 120, "horizontalScale": 80, "language": "ar"}));
    assert_eq!(SCALES.map(|(label, _)| shown(&h, label)), ["120", "80"]);
    assert_eq!(language(&h).as_deref(), Some("Arabic"));
    enter(&mut h, "Horizontal scale", "");
    click(&mut h, Role::Button, "OK");
    let attrs = stored(&h);
    assert!(
        attrs.get("horizontal_scale").is_none() && attrs["vertical_scale"].as_f64().is_some_and(|v| (v - 1.2).abs() < 1e-6) && attrs["language"] == "ar",
        "{attrs}"
    );
    assert_eq!(text_style(&h, layers[0]).horizontal_scale, 1.0, "the text is back at its own width");
}

#[test]
fn a_language_the_list_lacks_is_shown_by_its_tag() {
    let (h, _) = advanced(json!({"language": "en-AU"}));
    assert_eq!(language(&h).as_deref(), Some("en-AU"));
}

#[test]
fn paragraph_style_options_do_not_offer_the_scales_or_the_language() {
    let (mut h, _, style) = window(true, json!({"size": 20}));
    h.state_mut().ui.type_panels.options = Some((true, style));
    h.run_steps(4);
    assert!(h.query_all_by_label("Include Tracking").next().is_some(), "the form is open");
    assert!(!["Vertical scale", "Horizontal scale", "Language"].into_iter().any(|row| h.query_all_by_label(row).next().is_some()));
    assert!(options_dialog::current(h.state()).is_none(), "it is no dialog");
}
