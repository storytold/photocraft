//! Gradient Map layer defaults capture the current swatches.
use super::*;
use photocraft_doc::LayerContent;

#[test]
fn layer_captures_swatches_and_preserves_explicit_stops() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("tools.setColors", json!({"foreground": "#00ff00", "background": "#ffffff"})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, source, reverse, dither }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content
    else {
        panic!("expected gradient map")
    };
    assert_eq!(stops.first().unwrap().1, [1.0, 0.0, 0.0]);
    assert_eq!(stops.last().unwrap().1, [0.0, 0.0, 1.0]);
    assert!(source.is_some() && !reverse && !dither);
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap()["layer"].as_u64().unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { source, .. }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else {
        panic!("expected gradient map")
    };
    assert!(source.is_none());
}

#[test]
fn layer_smooth_black_white_matches_measured_gray_ramp() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, .. }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else {
        panic!("expected gradient map")
    };
    // The smooth black-to-white ramp the destructive Gradient Map is measured at (gray 16 -> 9, gray 240 -> 246).
    let expected = [0, 9, 22, 36, 52, 70, 89, 108, 128, 148, 168, 186, 204, 220, 234, 246, 255];
    for (input, target) in (0..=240).step_by(16).chain(std::iter::once(255)).zip(expected) {
        let t = input as f32 / 255.0;
        let pair = stops.windows(2).find(|p| t <= p[1].0).unwrap();
        let f = (t - pair[0].0) / (pair[1].0 - pair[0].0);
        let actual = ((pair[0].1[0] + f * (pair[1].1[0] - pair[0].1[0])) * 255.0).round() as i32;
        assert!((actual - target).abs() <= 1, "{input}: {actual} vs {target}");
    }
}

#[test]
fn recorded_layer_keeps_dispatch_swatches_on_replay() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    s.execute("actions.record", json!({"name": "Gradient layer"})).unwrap();
    s.execute("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Gradient layer"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["source"]["stops"][0][1], "#ff0000");
    assert_eq!(steps[0][1]["source"]["stops"][1][1], "#0000ff");

    s.execute("tools.setColors", json!({"foreground": "#00ff00", "background": "#ffffff"})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Gradient layer"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, .. }) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else {
        panic!("expected replayed gradient map")
    };
    assert_eq!(stops.first().unwrap().1, [1.0, 0.0, 0.0]);
    assert_eq!(stops.last().unwrap().1, [0.0, 0.0, 1.0]);
}

#[test]
fn explicit_layer_source_is_preserved_in_recording() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    let source = json!({"stops": [[0, "#ffff00"], [1, "#ff00ff"]], "smoothness": 1.0, "method": "classic"});
    s.execute("actions.record", json!({"name": "Explicit gradient layer"})).unwrap();
    s.execute("layer.newAdjustmentLayer.gradientMap", json!({"source": source})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Explicit gradient layer"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["source"]["stops"][0][1], "#ffff00");
    assert_eq!(steps[0][1]["source"]["stops"][1][1], "#ff00ff");
}

/// #26872: a layer step saved before the layer captured the swatches has no gradient; it meant the plain
/// black-to-white ramp, so it replays as that whatever the swatches are now.
#[test]
fn legacy_layer_step_without_a_gradient_replays_the_plain_ramp() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    let step = ActionStep::new("layer.newAdjustmentLayer.gradientMap", json!({}));
    s.actions_mut().list.push(Action::new("Legacy gradient layer", vec![step])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Legacy gradient layer"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, source, .. }) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else {
        panic!("expected replayed gradient map")
    };
    assert!(source.is_none(), "no swatch source captured on replay");
    assert_eq!(stops.first().unwrap().1, [0.0, 0.0, 0.0]);
    assert_eq!(stops.last().unwrap().1, [1.0, 1.0, 1.0]);
}
