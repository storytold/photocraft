//! #25385: with several layers of different kinds selected, Properties shows the page the reference application shows:
//! No Properties for two smart objects, a smart object beside a pixel layer and a type layer beside a pixel layer, and
//! a live shape's own page beside a pixel layer. Same-kind selections keep their pages.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 1000 x 700 document with pixel layers A (100,100-300,300) and B (500,300-800,500), smart objects C
/// (650,80-750,180) and D (820,80-920,180), a type layer T and a live rectangle S (300,450-400,550). Nothing is
/// selected but S. Returns the ids of A, B, C, D, T and S.
fn harness() -> (H, [u64; 6]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let fill = |app: &mut PhotocraftApp, name: &str, x: u32, y: u32, w: u32, h: u32| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        id
    };
    let a = fill(&mut app, "A", 100, 100, 200, 200);
    let b = fill(&mut app, "B", 500, 300, 300, 200);
    let c = fill(&mut app, "C", 650, 80, 100, 100);
    let c = app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap_or(c);
    let d = fill(&mut app, "D", 820, 80, 100, 100);
    let d = app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap_or(d);
    let t = app.run("type.create", json!({"x": 20, "y": 600, "text": "Hello"})).unwrap()["layer"].as_u64().unwrap();
    let s = app.run("shape.create", json!({"kind": "rect", "rect": [300, 450, 100, 100], "fill": "#ff8000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, [a, b, c, d, t, s])
}

/// Selects `ids`; the last one is active.
fn select(h: &mut H, ids: &[u64]) {
    h.state_mut().run("layer.select", json!({"layer": ids[0], "mode": "replace"})).unwrap();
    for id in &ids[1..] {
        h.state_mut().run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), ids.len());
}

fn has_field(h: &H, label: &str) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().is_some_and(|l| l == label))
}

fn field(h: &H, label: &str) -> f64 {
    let node = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == label)).expect("field");
    node.accesskit_node().numeric_value().expect("value")
}

#[test]
fn two_smart_objects_show_no_properties() {
    let (mut h, [_, _, c, d, _, _]) = harness();
    select(&mut h, &[c, d]);
    assert!(!has_field(&h, "Width"), "no Transform section");
}

#[test]
fn pixel_layer_with_smart_object_shows_no_properties() {
    let (mut h, [a, _, c, _, _, _]) = harness();
    select(&mut h, &[a, c]);
    assert!(!has_field(&h, "Width"), "no Transform section");
}

#[test]
fn pixel_layer_with_type_layer_shows_no_properties() {
    let (mut h, [a, _, _, _, t, _]) = harness();
    select(&mut h, &[a, t]);
    assert!(!has_field(&h, "Width"), "no Transform section");
}

#[test]
fn pixel_layer_with_live_shape_shows_the_shapes_own_box() {
    let (mut h, [a, _, _, _, _, s]) = harness();
    // Whichever of the two is active.
    for ids in [[a, s], [s, a]] {
        select(&mut h, &ids);
        assert_eq!(["Width", "Height", "X position", "Y position"].map(|l| field(&h, l)), [100.0, 100.0, 300.0, 450.0], "{ids:?}");
    }
}

#[test]
fn two_pixel_layers_keep_the_union_page() {
    let (mut h, [a, b, ..]) = harness();
    select(&mut h, &[a, b]);
    assert_eq!(["Width", "Height", "X position", "Y position"].map(|l| field(&h, l)), [700.0, 400.0, 100.0, 100.0]);
}

#[test]
fn a_pair_inside_a_hidden_group_keeps_the_active_page() {
    // A hidden layer in the selection was not measured, and a layer in a hidden group is hidden too.
    let (mut h, [a, _, c, ..]) = harness();
    select(&mut h, &[a, c]);
    h.state_mut().run("layer.groupLayers", json!({"name": "G"})).unwrap();
    h.state_mut().run("layer.hideLayers", json!({})).unwrap();
    select(&mut h, &[a, c]);
    assert!(has_field(&h, "Width"), "the active layer's Transform section");
}

/// The Density the panel shows with `ids` selected (the last active) and the active layer's mask targeted.
fn targeted_density(h: &mut H, ids: &[u64]) -> f64 {
    h.state_mut().ui.mask_target = false;
    select(h, ids);
    h.state_mut().ui.mask_target = true;
    h.run_steps(4);
    field(h, "Density")
}

#[test]
fn a_targeted_mask_on_the_active_pixel_layer_stays_on_its_page() {
    // A beside a live shape shows the shape's page, but the Layers panel's mask target is A's mask: Density edits it.
    let (mut h, [a, _, _, _, _, s]) = harness();
    let document = h.state().session.active().unwrap().doc.id.0;
    for (id, density) in [(s, 50.0), (a, 100.0)] {
        select(&mut h, &[id]);
        h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
        h.state_mut().run("layer.layerMask.edit", json!({"document": document, "layer": id, "density": density})).unwrap();
    }
    let (shape, pixel) = (targeted_density(&mut h, &[s]), targeted_density(&mut h, &[a]));
    assert_ne!(shape, pixel, "the two masks differ");
    assert_eq!(targeted_density(&mut h, &[s, a]), pixel, "A's mask, as with A alone");
}
