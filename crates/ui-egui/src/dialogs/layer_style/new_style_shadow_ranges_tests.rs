//! #21668: New Style… saves an imported Inner Shadow's Distance and Size as the layer has them when
//! the user did not touch them, as OK keeps them (#14940); a value the user types is still clamped.

use photocraft_doc::Effect;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::tests::{EffectKind, LayerStyleDraft, StyleValue};
use super::*;

/// A document whose active layer has an Inner Shadow with values a file can carry outside the
/// page's typed ranges (Distance 40000 past 30000, Size 300 past 250).
fn imported_inner_shadow() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.innerShadow", json!({})).unwrap();
    s.edit("imported out-of-range values", |doc, active| {
        let Effect::InnerShadow(sh) = &mut doc.layer_mut(active.unwrap()).unwrap().effects.items[0] else { panic!("inner shadow") };
        sh.distance = 40_000.0;
        sh.size = 300.0;
        Ok(())
    })
    .unwrap();
    s
}

/// Runs New Style… on the active layer's style with `edit` applied to the draft, and returns the
/// saved style's Inner Shadow.
fn saved_inner_shadow(edit: impl FnOnce(&mut LayerStyleDraft)) -> photocraft_doc::effects::Shadow {
    let mut s = imported_inner_shadow();
    let (layer, light, style) = {
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        (id, st.doc.global_light.angle, draft_of(st.doc.layer(id).unwrap(), st.doc.global_light.angle, st.doc.mode))
    };
    let mut draft = LayerStyleDraft::new(style);
    edit(&mut draft);
    let entries: Vec<Value> = new_style_entries(&draft.style, light);
    s.execute("style.presets.new", json!({"layer": layer.0, "effects": entries, "name": "Saved"})).unwrap();
    let saved = s.presets().styles.iter().flat_map(|g| &g.items).find(|p| p.name == "Saved").expect("saved style");
    match &saved.effects[..] {
        [Effect::InnerShadow(sh)] => sh.clone(),
        other => panic!("one inner shadow, got {other:?}"),
    }
}

#[test]
fn new_style_keeps_an_untouched_imported_inner_shadow_distance_and_size() {
    let sh = saved_inner_shadow(|_| {});
    assert_eq!(f64::from(sh.distance), 40_000.0, "an untouched Distance keeps what the file imported");
    assert_eq!(f64::from(sh.size), 300.0, "an untouched Size keeps what the file imported");
}

/// OK keeps an untouched Drop Shadow's values too (#17445), so New Style does.
#[test]
fn new_style_keeps_an_untouched_imported_drop_shadow_distance_and_size() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.edit("imported out-of-range values", |doc, active| {
        let Effect::DropShadow(sh) = &mut doc.layer_mut(active.unwrap()).unwrap().effects.items[0] else { panic!("drop shadow") };
        (sh.distance, sh.size) = (40_000.0, 300.0);
        Ok(())
    })
    .unwrap();
    let st = s.active().unwrap();
    let (layer, light) = (st.active_layer.unwrap(), st.doc.global_light.angle);
    let draft = LayerStyleDraft::new(draft_of(st.doc.layer(layer).unwrap(), light, st.doc.mode));
    let entries = new_style_entries(&draft.style, light);
    s.execute("style.presets.new", json!({"layer": layer.0, "effects": entries, "name": "Saved"})).unwrap();
    let saved = s.presets().styles.iter().flat_map(|g| &g.items).find(|p| p.name == "Saved").expect("saved style");
    let [Effect::DropShadow(sh)] = &saved.effects[..] else { panic!("one drop shadow") };
    assert_eq!((f64::from(sh.distance), f64::from(sh.size)), (40_000.0, 300.0));
}

#[test]
fn new_style_still_clamps_a_distance_or_size_the_user_typed() {
    let sh = saved_inner_shadow(|d| {
        let shadow = d.style.instances(EffectKind::InnerShadow).next().unwrap();
        d.set_param(shadow, "distance", StyleValue::Number(40_001.0));
        d.set_param(shadow, "size", StyleValue::Number(260.0));
    });
    assert_eq!(f64::from(sh.distance), 30_000.0, "a typed Distance past the page's range is clamped");
    assert_eq!(f64::from(sh.size), 250.0, "a typed Size past the page's range is clamped");
}

#[test]
fn new_style_saves_in_range_edits_as_before() {
    let sh = saved_inner_shadow(|d| {
        let shadow = d.style.instances(EffectKind::InnerShadow).next().unwrap();
        d.set_param(shadow, "distance", StyleValue::Number(12.0));
        d.set_param(shadow, "size", StyleValue::Number(7.0));
    });
    assert_eq!((f64::from(sh.distance), f64::from(sh.size)), (12.0, 7.0));
}

/// An imported Inner Shadow the file had switched off, switched on in the dialog, is saved on.
#[test]
fn new_style_saves_an_inner_shadow_switched_on_in_the_dialog_as_on() {
    let mut s = imported_inner_shadow();
    s.edit("switched off in the file", |doc, active| {
        let Effect::InnerShadow(sh) = &mut doc.layer_mut(active.unwrap()).unwrap().effects.items[0] else { panic!("inner shadow") };
        sh.common.enabled = false;
        Ok(())
    })
    .unwrap();
    let (layer, light, style) = {
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        (id, st.doc.global_light.angle, draft_of(st.doc.layer(id).unwrap(), st.doc.global_light.angle, st.doc.mode))
    };
    let mut draft = LayerStyleDraft::new(style);
    let shadow = draft.style.instances(EffectKind::InnerShadow).next().unwrap();
    assert!(!draft.style.effect(shadow).unwrap().on, "the dialog opens it switched off");
    draft.toggle(shadow);
    let entries = new_style_entries(&draft.style, light);
    s.execute("style.presets.new", json!({"layer": layer.0, "effects": entries, "name": "On"})).unwrap();
    let saved = s.presets().styles.iter().flat_map(|g| &g.items).find(|p| p.name == "On").expect("saved style");
    let [Effect::InnerShadow(sh)] = &saved.effects[..] else { panic!("one inner shadow") };
    assert!(sh.common.enabled, "switched on in the dialog");
    assert_eq!((f64::from(sh.distance), f64::from(sh.size)), (40_000.0, 300.0));
}

/// A number past f32 in a snapshot entry is refused, not dropped while the save reports success.
#[test]
fn new_style_refuses_a_value_past_f32_over_a_snapshot() {
    let mut s = imported_inner_shadow();
    let (layer, fx) = {
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        (id, serde_json::to_value(&st.doc.layer(id).unwrap().effects.items[0]).unwrap())
    };
    let entries = json!([["innerShadow", {"size": 1e39}, fx]]);
    assert!(s.execute("style.presets.new", json!({"layer": layer.0, "effects": entries, "name": "Huge"})).is_err());
}

/// A number past f32 inside the snapshot itself is refused too, not saved as infinity.
#[test]
fn new_style_refuses_a_snapshot_value_past_f32() {
    let mut s = imported_inner_shadow();
    let (layer, mut fx) = {
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        (id, serde_json::to_value(&st.doc.layer(id).unwrap().effects.items[0]).unwrap())
    };
    fx["InnerShadow"]["size"] = json!(1e39);
    let entries = json!([["innerShadow", {}, fx]]);
    assert!(s.execute("style.presets.new", json!({"layer": layer.0, "effects": entries, "name": "Huge"})).is_err());
}
