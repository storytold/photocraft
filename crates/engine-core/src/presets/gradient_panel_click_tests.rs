//! #17722: a click on a gradient in the Gradients panel acts on the active layer. A pixel layer
//! or group gets a clipped Gradient Fill layer above it, a Gradient Fill layer takes the
//! gradient, and a Background, shape, type or fully locked layer takes nothing. The Gradient
//! tool's gradient is set in every case.

use photocraft_doc::{Fill, GradientStyle, LayerContent, LayerId};
use serde_json::json;

use crate::Session;
use crate::presets::PresetsExt;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s
}

fn new_layer(s: &mut Session) -> LayerId {
    LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap())
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn last_step(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

fn layer_count(s: &Session) -> usize {
    s.active().unwrap().doc.layers.len()
}

fn click(s: &mut Session, name: &str) -> serde_json::Value {
    s.execute("gradient.presets.select", json!({"preset": name})).unwrap()
}

/// Nothing in the document changes, but the Gradient tool's gradient is the clicked one.
fn assert_tool_only(s: &mut Session) {
    let (steps, layers) = (past(s), layer_count(s));
    click(s, "Green_01");
    assert_eq!(s.presets().gradient.name, "Green_01");
    assert_eq!((past(s), layer_count(s)), (steps, layers));
}

#[test]
fn a_click_with_a_pixel_layer_active_adds_one_clipped_fill_layer_above_it() {
    let mut s = session();
    let pixel = new_layer(&mut s);
    let steps = past(&s);
    let r = click(&mut s, "Red_01");
    assert_eq!(past(&s), steps + 1, "one history step");
    assert_eq!(last_step(&s).as_deref(), Some("New Gradient Fill Layer"));
    let doc = &s.active().unwrap().doc;
    let id = active(&s);
    assert_ne!(id, pixel);
    assert_eq!(r["layer"], json!(id.0));
    let order: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
    let (below, above) = (order.iter().position(|&l| l == pixel).unwrap(), order.iter().position(|&l| l == id).unwrap());
    assert_eq!(above, below + 1, "directly above the pixel layer");
    let layer = doc.layer(id).unwrap();
    assert!(layer.clipped);
    let LayerContent::Fill(Fill::Gradient { angle, style, dither, align, .. }) = &layer.content else { panic!("not a gradient fill") };
    assert_eq!((*angle, *style, *dither, *align), (90.0, GradientStyle::Linear, true, false));
    assert_eq!(s.presets().gradient.name, "Red_01");
}

#[test]
fn a_click_with_a_selection_masks_the_new_fill_layer_with_it() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 8, "height": 8})).unwrap();
    click(&mut s, "Red_01");
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(active(&s)).unwrap().mask.is_some());
}

#[test]
fn a_click_with_a_group_active_adds_the_clipped_fill_layer_above_the_group() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("layer.new.group", json!({})).unwrap();
    let group = active(&s);
    click(&mut s, "Red_01");
    assert_eq!(last_step(&s).as_deref(), Some("New Gradient Fill Layer"));
    let doc = &s.active().unwrap().doc;
    let id = active(&s);
    let order: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(order.iter().position(|&l| l == id), order.iter().position(|&l| l == group).map(|i| i + 1));
    assert!(doc.layer(id).unwrap().clipped);
}

#[test]
fn a_click_with_a_gradient_fill_layer_active_replaces_its_gradient_in_one_step() {
    let mut s = session();
    new_layer(&mut s);
    click(&mut s, "Red_01");
    let fill = active(&s);
    let (steps, layers) = (past(&s), layer_count(&s));
    click(&mut s, "Green_01");
    assert_eq!((past(&s), layer_count(&s)), (steps + 1, layers));
    assert_eq!(last_step(&s).as_deref(), Some("Change gradient preset"));
    assert_eq!(active(&s), fill);
}

#[test]
fn a_click_with_the_background_active_changes_nothing_in_the_document() {
    let mut s = session();
    assert!(s.active().unwrap().doc.is_background(active(&s)));
    assert_tool_only(&mut s);
}

#[test]
fn a_click_with_a_shape_or_type_layer_active_changes_nothing_in_the_document() {
    let mut s = session();
    s.execute("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#336699"})).unwrap();
    assert_tool_only(&mut s);
    s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
    assert_tool_only(&mut s);
}

#[test]
fn a_click_with_a_fully_locked_layer_active_changes_nothing_in_the_document() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert_tool_only(&mut s);
}

#[test]
fn a_click_without_a_document_only_sets_the_tool_gradient() {
    let mut s = crate::session();
    click(&mut s, "Green_01");
    assert_eq!(s.presets().gradient.name, "Green_01");
}

#[test]
fn a_click_with_apply_to_layer_off_only_sets_the_tool_gradient() {
    let mut s = session();
    new_layer(&mut s);
    let (steps, layers) = (past(&s), layer_count(&s));
    s.execute("gradient.presets.select", json!({"preset": "Green_01", "applyToLayer": false})).unwrap();
    assert_eq!((past(&s), layer_count(&s)), (steps, layers));
}

fn session_32() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": 32})).unwrap();
    s
}

/// 32-bit documents were not measured: a click keeps the earlier behaviour, so a pixel layer
/// leaves only the Gradient tool's gradient changed.
#[test]
fn a_click_with_a_pixel_layer_active_in_a_32_bit_document_only_sets_the_tool_gradient() {
    let mut s = session_32();
    new_layer(&mut s);
    assert_tool_only(&mut s);
}

/// ... and a selected Gradient Fill layer or shape is changed the way it was before.
#[test]
fn a_click_in_a_32_bit_document_keeps_the_earlier_effect_on_a_shape() {
    let mut s = session_32();
    s.execute("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#336699"})).unwrap();
    let steps = past(&s);
    click(&mut s, "Green_01");
    assert_eq!(past(&s), steps + 1, "the shape takes the gradient");
    assert_eq!(last_step(&s).as_deref(), Some("Edit Shape"));
}

/// #32956: the Next Gradient Preset key walks the presets on the layer, past two that look the same with the default
/// colours, and leaves the Gradient tool's gradient alone.
#[test]
fn next_preset_steps_the_active_gradient_layer_only() {
    let mut s = session();
    new_layer(&mut s);
    let steps = past(&s);
    s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(past(&s), steps, "a pixel layer: nothing changes");
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let tool = s.presets().gradient.clone();
    let order: Vec<String> = s.presets().gradients.iter().flat_map(|g| g.all_items()).map(|g| g.name.clone()).collect();
    assert_eq!(tool.name, order[0]);
    for name in &order[1..5] {
        let steps = past(&s);
        let r = s.execute("gradient.fill.nextPreset", json!({})).unwrap();
        assert_eq!(r["preset"], json!(name));
        assert_eq!((past(&s), last_step(&s).as_deref()), (steps + 1, Some("Change gradient preset")));
    }
    assert_eq!(s.presets().gradient, tool);
    // Undo takes the layer back a preset, and the next step starts from there.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.execute("gradient.fill.nextPreset", json!({})).unwrap()["preset"], json!(order[4]));
}
