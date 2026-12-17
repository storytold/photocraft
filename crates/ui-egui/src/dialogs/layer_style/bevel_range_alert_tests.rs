//! #14842: a value typed outside a Bevel & Emboss field's range is clamped to the closest end, and
//! the reference application says so in a "Layer Style" alert ("An integer between MIN and MAX is
//! required. Closest value inserted.") whose OK gives the keyboard focus back to the field.
//! In-range values show no alert. These drive PhotoCraft's own dialog, with the pages `open` builds.
use craft::imaging::layer_style::EffectKind;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::open;
use super::tests::{app_with_layer, draft, first_of, harness};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog open on the Bevel & Emboss page of a layer that has the effect.
fn bevel_page() -> (H, craft::ui::dialog::DialogId) {
    let mut app = app_with_layer(64);
    app.run("layer.layerStyle.bevelEmboss", json!({})).unwrap();
    let id = open(&mut app, Some(EffectKind::BevelEmboss.key())).unwrap();
    (harness(app), id)
}

/// Types `text` over the number field `label` and leaves it with Tab.
fn type_and_tab(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// `text` with every grouping mark between two digits removed (`1.000`, `1,000`, `1 000`, `1’000`), whatever
/// the machine's number format, and the minus sign made plain. The full stop that ends a sentence stays.
fn plain_digits(text: &str) -> String {
    const GROUPING: [char; 7] = [',', '.', ' ', '\u{a0}', '\u{202f}', '\u{2019}', '\''];
    let chars: Vec<char> = text.chars().map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    let mut plain = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let between_digits = i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if !(GROUPING.contains(&c) && between_digits) {
            plain.push(c);
        }
    }
    plain
}

/// The messages of the alerts on screen, with the digit grouping and minus sign made plain.
fn alerts(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::AlertDialog).map(|alert| plain_digits(&alert.accesskit_node().description().unwrap_or_default())).collect()
}

fn value(h: &H, id: craft::ui::dialog::DialogId, key: &str) -> Option<f64> {
    let fx = first_of(h.state(), id, EffectKind::BevelEmboss);
    draft(h.state(), id).style.effect(fx).and_then(|e| e.params.number(key))
}

#[test]
fn an_out_of_range_bevel_value_is_clamped_with_an_alert_and_ok_returns_the_focus() {
    // Field, typed text, the range the alert names, the value the field keeps. The Contour Range
    // runs 1..100 on today's page; the reference's 0..100 is its own item of the epic.
    for (label, key, typed, low, high, kept) in [
        ("Depth", "depth", "5000", 1, 1000, 1000.0),
        ("Depth", "depth", "0", 1, 1000, 1.0),
        ("Size", "size", "300", 0, 250, 250.0),
        ("Size", "size", "-3", 0, 250, 0.0),
        ("Soften", "soften", "20", 0, 16, 16.0),
        ("Angle", "angle", "200", -180, 180, 180.0),
        ("Angle", "angle", "-200", -180, 180, -180.0),
        ("Altitude", "altitude", "95", 0, 90, 90.0),
        ("Altitude", "altitude", "-5", 0, 90, 0.0),
        ("Highlight Opacity", "highlightOpacity", "150", 0, 100, 100.0),
        ("Shadow Opacity", "shadowOpacity", "-10", 0, 100, 0.0),
        ("Range", "contourRange", "150", 1, 100, 100.0),
    ] {
        let (mut h, id) = bevel_page();
        type_and_tab(&mut h, label, typed);
        assert_eq!(value(&h, id, key), Some(kept), "{label} {typed} keeps the closest end of its range");
        let shown = alerts(&h);
        let [message] = shown.as_slice() else { panic!("{label} {typed} shows one alert, got {shown:?}") };
        let want = format!("An integer between {low} and {high} is required. Closest value inserted.");
        assert!(message.contains(&want), "{label} {typed}: {message}");
        assert_eq!(h.get_by_role(Role::AlertDialog).accesskit_node().label().as_deref(), Some("Layer Style"), "the alert is titled after the dialog");

        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(alerts(&h).is_empty(), "OK closes {label}'s alert");
        assert!(h.state().framework.dialogs.get_by_id::<super::tests::HostedLayerStyle>(id).is_some(), "the Layer Style dialog stays open");
        assert!(h.get_by_role_and_label(Role::SpinButton, label).is_focused(), "{label} has the focus back after OK");
        assert_eq!(value(&h, id, key), Some(kept), "{label} still holds the clamped value after OK");
    }
}

#[test]
fn an_in_range_bevel_value_shows_no_alert() {
    let (mut h, id) = bevel_page();
    type_and_tab(&mut h, "Depth", "42");
    assert_eq!(value(&h, id, "depth"), Some(42.0), "the typed Depth is stored");
    assert!(alerts(&h).is_empty(), "an in-range value is taken without an alert");
}
