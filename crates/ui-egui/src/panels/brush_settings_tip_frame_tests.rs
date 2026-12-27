//! #28354: the framed entry of the tip grid is the brush's tip, not the preset picked last.

use super::brush_settings_tip_grid_entries_tests::{TIP_SHAPE, harness, library, preset};
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

/// The accessible names of the grid's selected entries.
fn framed(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    let nodes = h.root().children_recursive().filter(|n| n.accesskit_node().is_selected() == Some(true));
    let mut names: Vec<String> = nodes.filter_map(|n| n.accesskit_node().label()).filter(|l| l.ends_with(" px")).collect();
    names.dedup();
    names
}

#[test]
fn the_frame_follows_the_brush_tip() {
    let mut presets = library();
    presets.push(preset("Small", 5.0, &TipShape::Round));
    let mut h = harness(presets, TIP_SHAPE);
    h.get_by_label("First, 30 px").click();
    h.run_steps(3);
    assert_eq!(framed(&h), ["First, 30 px"]);

    let resize = |h: &mut Harness<'static, Box<PhotocraftApp>>, size: f32| {
        h.state_mut().run("tools.setBrush", json!({ "brush": { "size": size } })).unwrap();
        h.run_steps(3);
        framed(h)
    };
    assert_eq!(resize(&mut h, 5.0), ["Small, 5 px"], "the size of another entry");
    assert!(resize(&mut h, 77.0).is_empty(), "no entry has this tip");

    h.get_by_label("Leaf, 40 px").click();
    h.run_steps(3);
    assert_eq!(resize(&mut h, 77.0), ["Leaf, 40 px"], "a resized bitmap tip keeps its entry");
}

#[test]
fn a_dual_tip_smaller_than_a_brush_can_be_picked() {
    let mut presets = library();
    presets[0].brush.dual_brush.size = 0.2;
    let mut h = harness(presets, TIP_SHAPE);
    let entry = h.root().children_recursive().filter_map(|n| n.accesskit_node().label()).find(|l| l.starts_with("Sampled Brush, "));
    let entry = entry.expect("the dual tip is listed");
    h.get_by_label(&entry).click();
    h.run_steps(3);
    let brush = &h.state().session.tools.brush;
    assert!(brush.tip.bitmap().is_some(), "the tip is loaded");
    assert_eq!(brush.size, MIN_BRUSH_SIZE);
}
