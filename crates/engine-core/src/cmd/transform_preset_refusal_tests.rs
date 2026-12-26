//! #26493: Edit › Transform's flips and rotations (and Free Transform) refuse a `target` they don't know and a layer the
//! document doesn't have as parameter errors, before anything changes. #26504: a flip or rotation of a hidden smart
//! object or pixel layer, or of a smart object locked in place, is refused as a disabled command, as the menu greys it
//! (#25418, #25417, #28115).

use std::sync::Arc;

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::error::AutomationErrorCode;
use crate::transform_cmds::PRESETS;

/// A pixel layer with a red block off-centre, so every preset moves pixels; and an alpha channel.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("fill", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(0, 0, 50, 20), &px);
        Ok(())
    })
    .unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    (s, layer)
}

/// Runs `id` with `p`, expects it refused with `code`, and checks the document (pixels, History) is the one before.
fn refused(s: &mut Session, id: &str, p: Value, code: AutomationErrorCode) -> String {
    let doc = Arc::clone(&s.active().unwrap().doc);
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(id, p.clone()).expect_err(&format!("{id} {p} is refused"));
    assert_eq!(err.automation_code(), code, "{id} {p}: {err}");
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {p}: the document is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {p}: no History step");
    err.to_string()
}

#[test]
fn an_unknown_target_is_a_parameter_error_and_turns_nothing() {
    let (mut s, layer) = session();
    for id in PRESETS.into_iter().chain(["edit.transform"]) {
        for target in [json!("nonsense"), json!("mask "), json!(5), json!({"foo": 1}), json!({"channel": -1}), json!({"channel": 0, "x": 1}), json!([])] {
            let mut p = json!({"layer": layer.0, "target": target});
            if id == "edit.transform" {
                p["scaleX"] = json!(50);
            }
            let err = refused(&mut s, id, p, AutomationErrorCode::InvalidParameters);
            assert!(err.contains("`target`"), "{id}: the error names the parameter: {err}");
        }
    }
    // Vector masks use the path transform or the Edit menu presets.
    let err = refused(&mut s, "edit.transform", json!({"layer": layer.0, "target": "vectorMask", "scaleX": 50}), AutomationErrorCode::InvalidParameters);
    assert!(err.contains("`target`"), "the error names the parameter: {err}");
}

#[test]
fn a_missing_layer_is_a_parameter_error() {
    let (mut s, _) = session();
    for id in PRESETS {
        refused(&mut s, id, json!({"layer": 999}), AutomationErrorCode::InvalidParameters);
        refused(&mut s, id, json!({"layer": "No Such Layer"}), AutomationErrorCode::InvalidParameters);
    }
}

/// Omitted and null targets, pixel layers and explicit channels remain supported.
#[test]
fn known_targets_still_turn() {
    for id in PRESETS {
        for target in [Value::Null, json!("pixels"), json!({"channel": 0}), json!({"color": 0}), json!({"colors": [0, 2]})] {
            let (mut s, layer) = session();
            let steps = s.active().unwrap().history.past_len();
            let p = json!({"layer": layer.0, "target": target});
            s.execute(id, p).unwrap_or_else(|e| panic!("{id} {target}: {e}"));
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{id} {target}: one History step");
        }
    }
}

/// A pixel layer turned into a smart object, with the given lock.
fn smart_object(lock: Option<Value>) -> (Session, LayerId) {
    let (mut s, _) = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    if let Some(lock) = lock {
        s.execute("layer.lockLayers", lock).unwrap();
    }
    let layer = s.active().unwrap().active_layer.unwrap();
    (s, layer)
}

#[test]
fn a_hidden_smart_object_is_not_flipped_or_rotated() {
    let (mut s, layer) = smart_object(None);
    s.execute("layer.hideLayers", json!({"layer": layer.0})).unwrap();
    for id in PRESETS {
        let err = refused(&mut s, id, json!({}), AutomationErrorCode::CommandDisabled);
        assert!(err.contains("hidden"), "{id}: {err}");
        refused(&mut s, id, json!({"layer": layer.0}), AutomationErrorCode::CommandDisabled);
    }
    // A targeted alpha channel turns instead of the layer, as the menu allows.
    s.execute("edit.transform.flipHorizontal", json!({"target": {"channel": 0}})).unwrap();
    // Shown again, it turns.
    s.execute("layer.showLayers", json!({"layer": layer.0})).unwrap();
    for id in PRESETS {
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// Transform Again is greyed by the same menu rule as the presets, so it is refused the same way (#26504).
#[test]
fn transform_again_is_refused_on_a_hidden_or_locked_smart_object() {
    let (mut s, layer) = smart_object(None);
    s.execute("edit.transform", json!({"scaleX": 50})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": layer.0})).unwrap();
    let err = refused(&mut s, "edit.transform.again", json!({}), AutomationErrorCode::CommandDisabled);
    assert!(err.contains("hidden"), "{err}");
    s.execute("layer.showLayers", json!({"layer": layer.0})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    let err = refused(&mut s, "edit.transform.again", json!({}), AutomationErrorCode::CommandDisabled);
    assert!(err.contains("locked"), "{err}");
}

/// #28115: a hidden layer's masks, vector mask and colour channels are its own, so naming one is refused like its pixels.
#[test]
fn a_target_that_belongs_to_a_hidden_pixel_layer_is_refused() {
    let (mut s, layer) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": layer.0})).unwrap();
    for target in [json!("pixels"), json!("mask"), json!("vectorMask"), json!({"color": 0}), json!({"colors": [0]})] {
        let err = refused(&mut s, "edit.transform.flipHorizontal", json!({"target": target}), AutomationErrorCode::CommandDisabled);
        assert!(err.contains("hidden"), "{target}: {err}");
    }
    // An alpha channel is the document's.
    s.execute("edit.transform.flipHorizontal", json!({"target": {"channel": 0}})).unwrap();
}

/// #28115: Edit › Transform is greyed on a hidden pixel layer too, and Warp is refused with the rest.
#[test]
fn a_hidden_pixel_layer_is_not_turned_or_warped() {
    let (mut s, layer) = session();
    s.execute("edit.transform", json!({"scaleX": 90})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": layer.0})).unwrap();
    for id in PRESETS.into_iter().chain(["edit.transform.again"]) {
        let err = refused(&mut s, id, json!({}), AutomationErrorCode::CommandDisabled);
        assert!(err.contains("hidden"), "{id}: {err}");
    }
    let arc = json!({"style": "arc", "bend": 50});
    let named = json!({"layer": layer.0, "style": "arc", "bend": 50});
    // The app's exemption for its open Warp box is session state: a parameter does not reach it.
    let boxed = json!({"style": "arc", "bend": 50, "_openBox": true});
    for p in [&arc, &named, &boxed] {
        let err = refused(&mut s, "edit.transform.warp", p.clone(), AutomationErrorCode::CommandDisabled);
        assert!(err.contains("hidden"), "{err}");
    }
    // A document channel can turn and warp over a hidden layer. Naming the layer still refuses it.
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
    refused(&mut s, "edit.transform.warp", named, AutomationErrorCode::CommandDisabled);
    let before = s.active().unwrap().doc.clone();
    s.execute("edit.transform.warp", arc.clone()).unwrap();
    assert_eq!(s.active().unwrap().doc.layers, before.layers);
    assert_ne!(s.active().unwrap().doc.channels, before.channels);
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    // Shown again, both work.
    s.execute("layer.showLayers", json!({"layer": layer.0})).unwrap();
    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
    s.execute("edit.transform.warp", arc).unwrap();
}

#[test]
fn a_smart_object_locked_in_place_is_refused_as_disabled() {
    for lock in [json!({"position": true}), json!({"all": true})] {
        let (mut s, _) = smart_object(Some(lock.clone()));
        for id in PRESETS {
            let err = refused(&mut s, id, json!({}), AutomationErrorCode::CommandDisabled);
            assert!(err.contains("locked"), "{id} {lock}: {err}");
        }
    }
    // A layer mask and a filter mask both respect the smart object’s position lock.
    let (mut s, layer) = smart_object(None);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    for id in PRESETS {
        for target in ["mask", "filterMask"] {
            let err = refused(&mut s, id, json!({"layer": layer.0, "target": target}), AutomationErrorCode::CommandDisabled);
            assert!(err.contains("locked"), "{id} {target}: {err}");
        }
    }
    // Lock image pixels alone keeps them, as the menu does.
    let (mut s, _) = smart_object(Some(json!({"pixels": true})));
    s.execute("edit.transform.flipVertical", json!({})).unwrap();
}
