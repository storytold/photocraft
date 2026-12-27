//! #14987: on the Satin page the Distance runs 1..250 px, so a typed 0 becomes 1, and the colour swatch opens the
//! picker titled "Color Picker (Satin Color)". The other effects' swatches keep the dialog's shared title.
use craft::imaging::layer_style::EffectKind;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::open;
use super::tests::{app_with_layer, draft, first_of, harness};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog open on the page of `kind`, which the layer already has.
fn page(command: &str, kind: EffectKind) -> (H, craft::ui::dialog::DialogId) {
    let mut app = app_with_layer(64);
    app.run(command, json!({})).unwrap();
    let id = open(&mut app, Some(kind.key())).unwrap();
    (harness(app), id)
}

#[test]
fn a_typed_satin_distance_of_zero_becomes_one() {
    let (mut h, id) = page("layer.layerStyle.satin", EffectKind::Satin);
    let fx = first_of(h.state(), id, EffectKind::Satin);
    h.get_by_role_and_label(Role::SpinButton, "Distance").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("0".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    let distance = draft(h.state(), id).style.effect(fx).and_then(|e| e.params.number("distance"));
    assert_eq!(distance, Some(1.0), "a typed 0 is below the range and becomes its lowest value");
}

const SATIN: &str = "Color Picker (Satin Color)";
const SHARED: &str = "Color Picker (Layer Style Color)";

/// Which of `titles` show after a click on the page's Color swatch.
fn titles_after_click<'a>(command: &str, kind: EffectKind, titles: &[&'a str]) -> Vec<&'a str> {
    let (mut h, _) = page(command, kind);
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(4);
    titles.iter().copied().filter(|title| h.query_all_by_label(title).next().is_some()).collect()
}

#[test]
fn the_satin_swatch_opens_the_satin_color_picker() {
    assert_eq!(titles_after_click("layer.layerStyle.satin", EffectKind::Satin, &[SATIN, SHARED]), [SATIN], "the Satin's picker names the Satin");
    assert_eq!(
        titles_after_click("layer.layerStyle.colorOverlay", EffectKind::ColorOverlay, &[SATIN, SHARED]),
        [SHARED],
        "other effects keep the shared title"
    );
}
