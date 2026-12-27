//! #20875: a mask thumbnail drag in the Layers panel that ends over a row with no accepted drop (back on the mask's
//! own row, or onto a row that refuses the mask) selects the row the mask belongs to and targets its composite, with no
//! history step, as in the reference application. An accepted drop (onto another pixel layer) leaves the active layer as
//! it was.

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
    let both = layer_id(h.state(), "Both");
    assert_eq!(active(&h), Some(both), "the mask's row becomes active");
    assert_eq!(h.state().session.active().unwrap().selected_layers(), &[both][..], "the mask's row alone is selected");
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

    // From another active row as well, whose layer mask is targeted: the release still ends on the composite.
    let at = thumb(&h, "Both", LayerPart::LayerMask).center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Both")));
    assert!(mask_targeted(&h), "the click targets Both's layer mask");
    let from = thumb(&h, "Masked", LayerPart::LayerMask).center();
    let to = name_point(&h, "Masked");
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(active(&h), Some(layer_id(h.state(), "Masked")), "the mask's row becomes active");
    assert!(!mask_targeted(&h));
}

#[test]
fn a_layer_mask_refused_by_the_background_targets_the_source_composite() {
    let mut h = setup();
    // "Masked" active with its layer mask targeted; the Background refuses a layer mask.
    let from = thumb(&h, "Masked", LayerPart::LayerMask).center();
    click(&mut h, from, Modifiers::NONE);
    let masked = layer_id(h.state(), "Masked");
    assert_eq!(active(&h), Some(masked));
    assert!(h.state().ui.mask_target, "the click targets the mask");
    let n = steps(&h);
    let to = name_point(&h, "Background");
    drag(&mut h, from, to, Modifiers::NONE);
    assert!(!masks(&h, "Background").0, "the Background refuses the mask");
    assert_eq!(masks(&h, "Masked"), (true, false), "nothing moved");
    assert_eq!(steps(&h), n, "no history step");
    assert_eq!(active(&h), Some(masked), "the mask's row stays active");
    assert!(!mask_targeted(&h), "the composite takes the target from the mask");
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

#[test]
fn a_frame_layer_mask_released_on_its_own_row_targets_the_composite() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let frame = s.execute("layer.new.frame", json!({"x": 4, "y": 4, "width": 40, "height": 30})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": frame})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    let mut h = harness(s);
    let frame = LayerId(frame);
    let name = h.state().session.active().unwrap().doc.layer(frame).unwrap().name.clone();
    // The frame's layer mask is the engine's channel target, as after Remove Background or a mask click.
    h.state_mut().run("layer.select", json!({"layer": frame.0})).unwrap();
    h.state_mut().session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
    h.state_mut().sync_mask_targets();
    h.run_steps(2);
    assert!(h.state().ui.mask_target, "the frame's mask is targeted");
    let n = steps(&h);
    let from = thumb(&h, &name, LayerPart::LayerMask).center();
    let to = name_point(&h, &name);
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(active(&h), Some(frame), "the frame's row stays active");
    assert_eq!(steps(&h), n, "no history step");
    h.run_steps(2);
    assert!(!mask_targeted(&h), "the composite takes the target from the mask");
}

#[test]
fn a_frame_layer_mask_released_on_its_own_row_leaves_its_mask_view() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let frame = s.execute("layer.new.frame", json!({"x": 4, "y": 4, "width": 40, "height": 30})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": frame})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    let mut h = harness(s);
    let frame = LayerId(frame);
    let name = h.state().session.active().unwrap().doc.layer(frame).unwrap().name.clone();
    // The frame's layer mask is shown in mask view, as after an Alt-click on its thumbnail.
    h.state_mut().run("layer.select", json!({"layer": frame.0})).unwrap();
    h.state_mut().run(photocraft_engine::mask_view_cmds::ID, json!({"layer": frame.0, "mode": "gray"})).unwrap();
    h.state_mut().sync_mask_targets();
    h.run_steps(2);
    let view = |h: &H| photocraft_engine::mask_view_cmds::current(h.state().session.active().unwrap());
    assert!(view(&h).is_some(), "the frame's mask is shown");
    assert!(h.state().ui.mask_target, "mask view targets the frame's mask");
    let n = steps(&h);
    let from = thumb(&h, &name, LayerPart::LayerMask).center();
    let to = name_point(&h, &name);
    drag(&mut h, from, to, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(active(&h), Some(frame), "the frame's row stays active");
    assert_eq!(steps(&h), n, "no history step");
    assert!(view(&h).is_none(), "the release leaves mask view");
    assert!(!mask_targeted(&h), "the composite takes the target from the mask");
}

#[test]
fn a_frame_layer_mask_released_on_its_own_row_untargets_its_vector_mask() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let frame = s.execute("layer.new.frame", json!({"x": 4, "y": 4, "width": 40, "height": 30})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": frame})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [[6, 6], [30, 6], [30, 20], [6, 20]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": frame, "path": path})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    let mut h = harness(s);
    let frame = LayerId(frame);
    let name = h.state().session.active().unwrap().doc.layer(frame).unwrap().name.clone();
    // The frame's vector mask is the engine's channel target.
    h.state_mut().run("layer.select", json!({"layer": frame.0})).unwrap();
    h.state_mut().session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::VectorMask;
    h.state_mut().sync_mask_targets();
    h.run_steps(2);
    assert!(h.state().ui.vector_mask_target, "the frame's vector mask is targeted");
    let n = steps(&h);
    let from = thumb(&h, &name, LayerPart::LayerMask).center();
    let to = name_point(&h, &name);
    drag(&mut h, from, to, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(active(&h), Some(frame), "the frame's row stays active");
    assert_eq!(steps(&h), n, "no history step");
    assert!(!mask_targeted(&h), "the composite takes the target from the vector mask");
}
