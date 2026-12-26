//! #28515: the Eraser paints a group's mask and a smart object's filter mask inside a hidden parent group while the
//! layer's own eye is on. The layer's own eye off, other tools and other targets are refused there as before.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;
use crate::hidden_target::HIDDEN;

/// A group with a mask ("mask") or a smart object with a smart filter ("filterMask") in a hidden parent group; its id.
fn in_hidden_parent(target: &str) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    if target == "mask" {
        s.execute("layer.groupLayers", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    } else {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    }
    let layer = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.groupLayers", json!({})).unwrap();
    let parent = s.active().unwrap().active_layer.unwrap().0;
    assert_ne!(parent, layer);
    s.execute("layer.setProps", json!({"layer": parent, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": layer})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ffffff", "background": "#000000"})).unwrap();
    (s, layer)
}

fn click(target: &str, erase: bool) -> Value {
    json!({"points": [[20, 20]], "size": 13, "hardness": 1.0, "erase": erase, "target": target})
}

/// The mask's value under the click; a filter mask nobody painted yet is white.
fn value(s: &Session, layer: u64, target: &str) -> f32 {
    let layer = s.active().unwrap().doc.layer(LayerId(layer)).unwrap();
    match &layer.content {
        LayerContent::Smart(sm) if target == "filterMask" => sm.filter_mask.as_ref().map_or(1.0, |m| m.value(20, 20)),
        _ => layer.mask.as_ref().unwrap().value(20, 20),
    }
}

fn refused(s: &mut Session, command: &str, params: Value) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(command, params).unwrap_err().to_string();
    assert!(error.contains(HIDDEN), "{command}: {error}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "{command}: nothing painted");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{command}");
}

#[test]
fn only_the_layers_own_eye_stops_the_eraser_on_a_group_or_filter_mask() {
    for target in ["mask", "filterMask"] {
        for command in ["paint.stroke", "paint.pencil"] {
            let (mut s, layer) = in_hidden_parent(target);
            refused(&mut s, command, click(target, false));
            let steps = s.active().unwrap().history.past_len();
            s.execute(command, click(target, true)).unwrap();
            assert_eq!(value(&s, layer, target), 0.0, "{command}, {target}: the background grey");
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{command}, {target}: one state");
            s.execute("layer.setProps", json!({"layer": layer, "visible": false})).unwrap();
            refused(&mut s, command, click(target, true));
        }
    }
}

#[test]
fn unmeasured_targets_in_a_hidden_group_stay_refused() {
    let (mut s, _) = in_hidden_parent("filterMask");
    // The smart object's own layer mask, then a pixel layer's mask and pixels.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    refused(&mut s, "paint.stroke", click("mask", true));
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    refused(&mut s, "paint.stroke", click("mask", true));
    refused(&mut s, "paint.stroke", click("pixels", true));
}
