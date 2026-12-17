//! The Clarity and Dehaze adjustment layer through the commands (#22746): Layer › New Adjustment
//! Layer › Clarity and Dehaze makes a live layer, `layer.setAdjustment` edits it, and it works in
//! every colour mode and depth.

use photocraft_doc::{Adjustment, LayerContent};
use photocraft_engine::{EngineError, Session};
use serde_json::json;

const CREATE: &str = "layer.newAdjustmentLayer.clarityDehaze";

/// A 64×64 document of `mode` and `depth`: a dark square on a light grey ground, the edge Clarity
/// works on.
fn edged(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": mode, "depth": depth})).unwrap();
    for (x, y, size, color) in [(0, 0, 64, "#b4b4b4"), (16, 16, 32, "#4b4b4b")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": size, "height": size})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn composite(s: &Session) -> photocraft_compose::Buffer {
    photocraft_compose::flatten(&s.active().unwrap().doc)
}

fn settings(s: &Session) -> (f32, f32) {
    let state = s.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    match &layer.content {
        LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity, dehaze }) => (*clarity, *dehaze),
        other => panic!("not a Clarity and Dehaze layer: {other:?}"),
    }
}

/// Just inside the dark square's corner, and just outside it on the light ground.
const DARK: (i32, i32) = (17, 17);
const LIGHT: (i32, i32) = (14, 14);

fn red(b: &photocraft_compose::Buffer, (x, y): (i32, i32)) -> f32 {
    b.get(x, y)[0]
}

#[test]
fn clarity_steepens_the_edge_and_negative_clarity_softens_it() {
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(CREATE, json!({"clarity": 80})).unwrap();
    assert_eq!(settings(&s), (80.0, 0.0));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
    let after = composite(&s);
    assert!(red(&after, DARK) < red(&before, DARK), "the dark side of the edge darkens");
    assert!(red(&after, LIGHT) > red(&before, LIGHT), "the light side brightens");

    s.execute("layer.setAdjustment", json!({"clarity": -80})).unwrap();
    assert_eq!(settings(&s), (-80.0, 0.0), "Dehaze is kept");
    let softer = composite(&s);
    assert!(red(&softer, DARK) > red(&before, DARK), "the dark side lightens");
    assert!(red(&softer, LIGHT) < red(&before, LIGHT), "the light side darkens");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(settings(&s), (80.0, 0.0), "undo restores the layer");
}

#[test]
fn dehaze_darkens_and_negative_dehaze_lightens() {
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    s.execute(CREATE, json!({"dehaze": 70})).unwrap();
    assert_eq!(settings(&s), (0.0, 70.0));
    let clearer = composite(&s);
    s.execute("layer.setAdjustment", json!({"dehaze": -70})).unwrap();
    let hazier = composite(&s);
    for at in [DARK, LIGHT, (0, 0), (32, 32)] {
        assert!(red(&clearer, at) < red(&before, at), "{at:?}: haze taken out");
        assert!(red(&hazier, at) > red(&before, at), "{at:?}: haze added");
    }
}

#[test]
fn a_new_layer_changes_nothing_and_values_are_clamped() {
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    s.execute(CREATE, json!({})).unwrap();
    assert_eq!(settings(&s), (0.0, 0.0));
    assert_eq!(composite(&s).px, before.px, "a new layer is neutral");
    s.execute("layer.setAdjustment", json!({"clarity": 250, "dehaze": -1000})).unwrap();
    assert_eq!(settings(&s), (100.0, -100.0));
}

#[test]
fn wrong_params_are_refused_without_a_layer() {
    let mut s = edged("rgb", 8);
    let layers = s.active().unwrap().doc.layers.len();
    for p in [json!({"clarity": "x"}), json!({"dehaze": [1]})] {
        match s.execute(CREATE, p.clone()) {
            Err(EngineError::BadParams { .. }) => {}
            other => panic!("{p}: expected BadParams, got {other:?}"),
        }
    }
    assert_eq!(s.active().unwrap().doc.layers.len(), layers, "no layer added");
}

/// The layer reads the pixels around each pixel, which the tile-by-tile destructive path does not
/// give it: there is no Image › Adjustments command for it.
#[test]
fn there_is_no_destructive_command() {
    let mut s = edged("rgb", 8);
    assert!(s.execute("image.adjustments.clarityDehaze", json!({"clarity": 50})).is_err());
}

#[test]
fn works_in_every_mode_and_depth() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            if depth == 32 && matches!(mode, "cmyk" | "lab") {
                continue;
            }
            let mut s = edged(mode, depth);
            let before = composite(&s);
            s.execute(CREATE, json!({"clarity": 80})).unwrap_or_else(|e| panic!("{mode} {depth}: {e}"));
            let after = composite(&s);
            assert!(red(&after, DARK) < red(&before, DARK), "{mode} {depth}: the dark side of the edge darkens");
        }
    }
}
