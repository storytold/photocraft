//! #25704: Lock All on a layer greys the ten effect entries of Layer › Layer Style and refuses
//! their `layer.layerStyle.<effect>` commands and `layer.layerStyle.replace`, leaving the layer's
//! effects and the history as they were. Lock transparent pixels, Lock image pixels and Lock
//! position each still allow an effect, and Copy Layer Style and Hide All Effects stay enabled.

use super::*;
use serde_json::json;

const EFFECTS: [&str; 10] =
    ["bevelEmboss", "stroke", "innerShadow", "innerGlow", "satin", "colorOverlay", "gradientOverlay", "patternOverlay", "outerGlow", "dropShadow"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn active(s: &Session) -> photocraft_doc::LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn effects(s: &Session, id: photocraft_doc::LayerId) -> Vec<Effect> {
    s.active().unwrap().doc.layer(id).unwrap().effects.items.clone()
}

fn history(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn assert_refused(s: &mut Session, cmd: &str, params: Value, id: photocraft_doc::LayerId) {
    let (before, past) = (effects(s, id), history(s));
    let err = s.execute(cmd, params).expect_err(&format!("{cmd} must be refused on a Lock All layer"));
    assert!(err.to_string().contains("locked"), "{cmd}: {err}");
    assert_eq!(effects(s, id), before, "{cmd} leaves the effects as they were");
    assert_eq!(history(s), past, "{cmd} adds no history state");
}

#[test]
fn lock_all_greys_and_refuses_every_effect_command() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    let id = active(&s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for kind in EFFECTS {
        let cmd = format!("layer.layerStyle.{kind}");
        assert!(!s.is_enabled(&cmd), "{cmd} is greyed under Lock All");
        assert_refused(&mut s, &cmd, json!({}), id);
    }
    // The layer keeps its stroke, so the menu's check mark (which reads the effects) stays.
    assert_eq!(effects(&s, id).len(), 1);
}

#[test]
fn lock_all_refuses_replace() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    let id = active(&s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!s.is_enabled("layer.layerStyle.replace"));
    let params = json!({"layer": id.0, "effects": [{"kind": "stroke", "params": {"size": 4}}]});
    assert_refused(&mut s, "layer.layerStyle.replace", params, id);
}

#[test]
fn a_lock_all_layer_named_by_id_is_refused_while_another_layer_is_active() {
    let mut s = session();
    let locked = active(&s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_ne!(active(&s), locked);
    assert!(s.is_enabled("layer.layerStyle.stroke"), "the unlocked active layer keeps the entry live");
    assert_refused(&mut s, "layer.layerStyle.stroke", json!({"layer": locked.0}), locked);
    let params = json!({"layer": locked.0, "effects": [{"kind": "stroke", "params": {}}]});
    assert_refused(&mut s, "layer.layerStyle.replace", params, locked);
}

#[test]
fn copy_layer_style_and_hide_all_effects_stay_enabled_under_lock_all() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for cmd in ["layer.layerStyle.copyLayerStyle", "layer.layerStyle.hideAllEffects"] {
        assert!(s.is_enabled(cmd), "{cmd} stays enabled under Lock All");
    }
}

#[test]
fn partial_locks_still_allow_a_stroke() {
    for lock in ["transparency", "pixels", "position"] {
        let mut s = session();
        let id = active(&s);
        s.execute("layer.lockLayers", json!({lock: true})).unwrap();
        assert!(s.is_enabled("layer.layerStyle.stroke"), "{lock}");
        s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap_or_else(|e| panic!("{lock}: {e}"));
        let params = json!({"layer": id.0, "effects": [{"kind": "dropShadow", "params": {}}]});
        s.execute("layer.layerStyle.replace", params).unwrap_or_else(|e| panic!("{lock}: {e}"));
        assert_eq!(effects(&s, id).len(), 1, "{lock}: replace set one drop shadow");
    }
}

/// #36299: Lock All also greys and refuses `layer.layerStyle.blendingOptions` (active and by id).
#[test]
fn lock_all_greys_and_refuses_blending_options() {
    let mut s = session();
    let id = active(&s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!s.is_enabled("layer.layerStyle.blendingOptions"), "blendingOptions is greyed under Lock All");
    assert_refused(&mut s, "layer.layerStyle.blendingOptions", json!({"opacity": 50}), id);
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().opacity, 1.0, "opacity unchanged");

    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled("layer.layerStyle.blendingOptions"), "unlocked active layer stays enabled");
    assert_refused(&mut s, "layer.layerStyle.blendingOptions", json!({"layer": id.0, "opacity": 40}), id);
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().opacity, 1.0, "named layer opacity unchanged");
}
