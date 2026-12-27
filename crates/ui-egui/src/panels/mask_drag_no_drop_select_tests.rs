//! #20875: a mask thumbnail drag in the Layers panel that ends over a row with no accepted drop (back on the mask's
//! own row) selects the row the mask belongs to and targets its composite, with no history step, as in the reference
//! application. An accepted drop (onto another pixel layer) leaves the active layer as it was.

use craft::layers::ui::tree::LayerPart;
use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, drag, harness, layer_id, name_point, thumb};

/// Background; "Plain" (no masks); "Masked" (a layer mask); "Both" (a layer mask and a vector mask); "Red", active.
fn setup() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Plain"})).unwrap();
    let masked = s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": masked})).unwrap();
    let both = s.execute("layer.new.layer", json!({"name": "Both"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": both})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [[2, 2], [30, 2], [30, 20], [2, 20]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": both, "path": path})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    harness(s)
}

fn active(h: &H) -> Option<LayerId> {
    h.state().session.active().unwrap().active_layer
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Whether a mask (layer, vector or filter mask) rather than the composite takes edits.
fn mask_targeted(h: &H) -> bool {
    let ui = &h.state().ui;
    ui.mask_target || ui.vector_mask_target || ui.filter_mask_target.is_some()
}

fn masks(h: &H, name: &str) -> (bool, bool) {
    let id = layer_id(h.state(), name);
    let l = h.state().session.active().unwrap().doc.layer(id).unwrap().clone();
    (l.mask.is_some(), l.vector_mask.is_some())
}

#[test]
fn a_vector_mask_released_on_its_own_layer_mask_selects_its_row() {
    let mut h = setup();
    let red = layer_id(h.state(), "Red");
    assert_eq!(active(&h), Some(red));
    let n = steps(&h);
    let from = thumb(&h, "Both", LayerPart::VectorMask).center();
    let to = thumb(&h, "Both", LayerPart::LayerMask).center();
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Both")), "the mask's row becomes active");
    assert!(!mask_targeted(&h), "its composite is targeted");
    assert_eq!(masks(&h, "Both"), (true, true), "nothing moved");
    assert_eq!(steps(&h), n, "no history step");
}

#[test]
fn a_layer_mask_released_on_its_own_row_targets_the_composite() {
    let mut h = setup();
    // "Masked" active with its layer mask targeted: the release moves the target to the composite.
    let at = thumb(&h, "Masked", LayerPart::LayerMask).center();
    click(&mut h, at, Modifiers::NONE);
    assert!(h.state().ui.mask_target, "the click targets the mask");
    let n = steps(&h);
    let from = thumb(&h, "Masked", LayerPart::LayerMask).center();
    let to = name_point(&h, "Masked");
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Masked")));
    assert!(!mask_targeted(&h), "the composite takes the target from the mask");
    assert_eq!(masks(&h, "Masked"), (true, false), "nothing moved");
    assert_eq!(steps(&h), n, "no history step");

    // From another active row as well.
    let at = name_point(&h, "Red");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Red")));
    let from = thumb(&h, "Masked", LayerPart::LayerMask).center();
    let to = name_point(&h, "Masked");
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Masked")), "the mask's row becomes active");
    assert!(!mask_targeted(&h));
}

#[test]
fn an_accepted_mask_drop_keeps_the_active_layer() {
    let mut h = setup();
    let red = layer_id(h.state(), "Red");
    let n = steps(&h);
    let from = thumb(&h, "Masked", LayerPart::LayerMask).center();
    let to = name_point(&h, "Plain");
    drag(&mut h, from, to, Modifiers::NONE);
    assert!(masks(&h, "Plain").0, "the drop moved the mask");
    assert!(!masks(&h, "Masked").0);
    assert_eq!(steps(&h), n + 1);
    assert_eq!(active(&h), Some(red), "the active layer stays");
}
