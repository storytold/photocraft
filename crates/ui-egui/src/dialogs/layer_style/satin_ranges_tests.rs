//! #14987: on the Satin page the Distance runs 1..250 px, so a typed 0 becomes 1, and the colour swatch opens the
//! picker titled "Color Picker (Satin Color)".
use craft::imaging::layer_style::EffectKind;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::open;
use super::tests::{FieldKind, app_with_layer, harness};

#[test]
fn the_satin_distance_starts_at_one() {
    let specs = super::specs(&super::blend_keys(), &serde_json::Map::new(), 120.0);
    let satin = specs.iter().find(|spec| spec.kind == EffectKind::Satin).unwrap();
    let distance = satin.fields.iter().find(|field| field.key == "distance").map(|field| &field.kind);
    assert!(matches!(distance, Some(FieldKind::Slider { min: 1.0, .. })), "the field clamps a typed 0 to its lowest value: {distance:?}");
}

const SATIN: &str = "Color Picker (Satin Color)";

#[test]
fn the_satin_swatch_opens_the_satin_color_picker() {
    let mut app = app_with_layer(64);
    app.run("layer.layerStyle.satin", json!({})).unwrap();
    open(&mut app, Some(EffectKind::Satin.key())).unwrap();
    let mut h = harness(app);
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(4);
    assert!(h.query_all_by_label(SATIN).next().is_some(), "the Satin's picker names the Satin");
}
