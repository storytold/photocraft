//! The Bevel & Emboss page's ranges (#14842) on the command side: Depth 1..1000 %, Size
//! 0..250 px, Soften 0..16 px, Angle -180..180 and Altitude 0..90. The dialog clamps a typed
//! value to the closest end; `layer.layerStyle.bevelEmboss` and `layer.layerStyle.replace` keep
//! the stored values inside the same ranges, as the shadow and Satin commands do. Values a PSD
//! already stores, and a style preset's, stay as they are.

use super::{Bevel, Effect};
use crate::Session;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn bevel(s: &Session) -> &Bevel {
    let state = s.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let [Effect::BevelEmboss(bevel)] = layer.effects.items.as_slice() else { panic!("expected one Bevel & Emboss") };
    bevel
}

/// Depth (stored as a fraction), Size, Soften, Angle and Altitude.
fn values(bevel: &Bevel) -> (f32, f32, f32, f32, f32) {
    (bevel.depth, bevel.size, bevel.soften, bevel.angle, bevel.altitude)
}

#[test]
fn bevel_clamps_command_values_to_the_page_ranges() {
    for (params, expected) in [
        (json!({"depth": 5000, "size": 300, "soften": 20, "angle": 200, "altitude": 95}), (10.0, 250.0, 16.0, 180.0, 90.0)),
        (json!({"depth": 0, "size": -3, "soften": -1, "angle": -200, "altitude": -5}), (0.01, 0.0, 0.0, -180.0, 0.0)),
        (json!({"depth": -50, "size": 1e9, "soften": 1e9, "angle": 1e9, "altitude": 1e9}), (0.01, 250.0, 16.0, 180.0, 90.0)),
    ] {
        let mut s = session();
        s.execute("layer.layerStyle.bevelEmboss", params).unwrap();
        assert_eq!(values(bevel(&s)), expected);
    }
}

#[test]
fn in_range_bevel_values_are_kept_exactly() {
    let mut s = session();
    s.execute("layer.layerStyle.bevelEmboss", json!({"depth": 42, "size": 20.5, "soften": 3, "angle": -45.5, "altitude": 30})).unwrap();
    assert_eq!(values(bevel(&s)), (0.42, 20.5, 3.0, -45.5, 30.0));
}

#[test]
fn bevel_replace_clamps_a_new_effect() {
    let mut s = session();
    s.execute(
        "layer.layerStyle.replace",
        json!({"effects": [{"kind": "bevelEmboss", "params": {"depth": 5000, "size": -3, "soften": 20, "angle": 200, "altitude": 95}}]}),
    )
    .unwrap();
    assert_eq!(values(bevel(&s)), (10.0, 0.0, 16.0, 180.0, 90.0));
}

/// A snapshot carrying values outside the page's ranges (as a PSD can) keeps them while an edit
/// sends them back unchanged; changing one clamps only that one.
#[test]
fn bevel_keeps_the_values_a_snapshot_already_stores_when_they_are_unchanged() {
    let mut s = session();
    s.execute("layer.layerStyle.bevelEmboss", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Set stored Bevel", |doc, _| {
        let layer = doc.layer_mut(id).unwrap();
        let [Effect::BevelEmboss(bevel)] = layer.effects.items.as_mut_slice() else { panic!("expected one Bevel & Emboss") };
        (bevel.depth, bevel.size, bevel.soften, bevel.angle, bevel.altitude) = (50.0, 300.0, 20.0, 200.0, 95.0);
        Ok(())
    })
    .unwrap();
    let snapshot = serde_json::to_value(Effect::BevelEmboss(bevel(&s).clone())).unwrap();

    s.execute(
        "layer.layerStyle.replace",
        json!({"effects": [{"kind": "bevelEmboss", "fx": &snapshot, "params": {"depth": 5000, "size": 300, "soften": 20, "angle": 200, "altitude": 95}}]}),
    )
    .unwrap();
    assert_eq!(values(bevel(&s)), (50.0, 300.0, 20.0, 200.0, 95.0));

    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "bevelEmboss", "fx": snapshot, "params": {"size": 301}}]})).unwrap();
    assert_eq!(values(bevel(&s)), (50.0, 250.0, 20.0, 200.0, 95.0));
}

#[test]
fn a_style_preset_keeps_the_existing_bevel_values() {
    let mut s = session();
    s.execute(
        "style.presets.new",
        json!({"name": "Stored Bevel", "effects": [["bevelEmboss", {"depth": 5000, "size": 300, "soften": 20, "angle": 200, "altitude": 95}]]}),
    )
    .unwrap();
    s.execute("style.presets.apply", json!({"preset": "Stored Bevel"})).unwrap();
    assert_eq!(values(bevel(&s)), (50.0, 300.0, 20.0, 200.0, 95.0));
}
