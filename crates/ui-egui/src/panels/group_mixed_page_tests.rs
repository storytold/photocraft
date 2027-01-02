//! #30103: Properties says "No properties" for a group alone, a group with pixel layers outside it, two pixel layers
//! with a type layer, three smart objects, and an artboard with one pixel layer inside or outside it. Selections the
//! reference application keeps a page for, and the ones it was not measured on, keep today's page.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

struct Ids {
    /// Pixel layers.
    p: [u64; 3],
    /// Smart objects.
    s: [u64; 3],
    /// Type layers.
    t: [u64; 3],
    /// Live shapes.
    v: [u64; 3],
}

fn harness() -> (H, Ids) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let fill = |app: &mut PhotocraftApp, name: &str, x: u32| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": 100, "width": 60, "height": 60})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        id
    };
    let p = [fill(&mut app, "P1", 10), fill(&mut app, "P2", 100), fill(&mut app, "P3", 190)];
    let smart = |app: &mut PhotocraftApp, name: &str, x: u32| {
        let id = fill(app, name, x);
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap_or(id)
    };
    let s = [smart(&mut app, "S1", 300), smart(&mut app, "S2", 390), smart(&mut app, "S3", 480)];
    let ty = |app: &mut PhotocraftApp, x: u32| app.run("type.create", json!({"x": x, "y": 400, "text": "Hi"})).unwrap()["layer"].as_u64().unwrap();
    let t = [ty(&mut app, 10), ty(&mut app, 110), ty(&mut app, 210)];
    let shape = |app: &mut PhotocraftApp, x: u32| {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 500, 60, 60], "fill": "#ff8000"})).unwrap()["layer"].as_u64().unwrap()
    };
    let v = [shape(&mut app, 10), shape(&mut app, 110), shape(&mut app, 210)];
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, Ids { p, s, t, v })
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

/// Groups `ids` and returns the group's id.
fn group(h: &mut H, ids: &[u64]) -> u64 {
    select(h, ids);
    h.state_mut().run("layer.groupLayers", json!({"name": "G"})).unwrap();
    h.run_steps(2);
    h.state().session.active().unwrap().active_layer.unwrap().0
}

/// Makes an artboard of `ids` and returns its id.
fn artboard(h: &mut H, ids: &[u64]) -> u64 {
    select(h, ids);
    let board = h.state_mut().run("layer.new.artboardFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(2);
    board
}

/// The value the panel's number field `label` reads.
fn value(h: &H, label: &str) -> f64 {
    let node = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == label));
    node.and_then(|n| n.accesskit_node().numeric_value()).unwrap_or_else(|| panic!("the panel's {label} value"))
}

fn has_field(h: &H, label: &str) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().is_some_and(|l| l == label))
}

/// Whether the panel shows "No properties": the message, no Transform section and no Align and Distribute.
fn empty(h: &H) -> bool {
    h.query_all_by_label_contains("No properties").next().is_some()
        && !has_field(h, "Width")
        && h.query_all_by_label_contains("Align and Distribute").next().is_none()
}

#[test]
fn a_group_alone_shows_no_properties() {
    let (mut h, ids) = harness();
    let g = group(&mut h, &[ids.p[0], ids.p[1]]);
    select(&mut h, &[g]);
    assert!(empty(&h));
}

#[test]
fn a_group_with_one_or_two_pixel_layers_outside_it_shows_no_properties() {
    let (mut h, ids) = harness();
    let g = group(&mut h, &[ids.p[0], ids.p[1]]);
    for sel in [vec![g, ids.p[2]], vec![ids.p[2], g]] {
        select(&mut h, &sel);
        assert!(empty(&h), "{sel:?}");
    }
}

#[test]
fn a_group_with_two_pixel_layers_and_a_group_a_child_and_an_outside_layer_show_no_properties() {
    let (mut h, ids) = harness();
    let g = group(&mut h, &[ids.p[0]]);
    select(&mut h, &[g, ids.p[1], ids.p[2]]);
    assert!(empty(&h), "group and two pixel layers");
    select(&mut h, &[g, ids.p[0], ids.p[1]]);
    assert!(empty(&h), "group, a layer inside it and one outside");
}

#[test]
fn a_group_with_only_a_layer_inside_it_keeps_the_active_page() {
    let (mut h, ids) = harness();
    let g = group(&mut h, &[ids.p[0]]);
    select(&mut h, &[g, ids.p[0]]);
    assert!(!empty(&h), "not measured");
    assert!(h.query_all_by_label("P1").next().is_some(), "the page is the active layer's: its header names P1");
    assert!(has_field(&h, "Width"), "the active pixel layer's page");
}

#[test]
fn a_group_with_three_pixel_layers_keeps_the_active_page() {
    let (mut h, ids) = harness();
    let g = group(&mut h, &[ids.t[0]]);
    select(&mut h, &[g, ids.p[0], ids.p[1], ids.p[2]]);
    assert!(!empty(&h), "not measured: only one or two pixel layers beside a group were");
    assert!(h.query_all_by_label("P3").next().is_some(), "the active layer's page");
}

#[test]
fn two_pixel_layers_and_a_type_layer_show_no_properties_whichever_is_active() {
    let (mut h, ids) = harness();
    for sel in [[ids.p[0], ids.p[1], ids.t[0]], [ids.t[0], ids.p[0], ids.p[1]], [ids.p[0], ids.t[0], ids.p[1]]] {
        select(&mut h, &sel);
        assert!(empty(&h), "{sel:?}");
    }
}

#[test]
fn three_smart_objects_show_no_properties() {
    let (mut h, ids) = harness();
    select(&mut h, &ids.s);
    assert!(empty(&h));
}

#[test]
fn an_artboard_with_a_layer_outside_or_inside_it_shows_no_properties() {
    let (mut h, ids) = harness();
    let board = artboard(&mut h, &[ids.p[0]]);
    select(&mut h, &[board, ids.p[1]]);
    assert!(empty(&h), "layer outside");
    select(&mut h, &[ids.p[1], board]);
    assert!(empty(&h), "layer outside, artboard active");
    select(&mut h, &[board, ids.p[0]]);
    assert!(empty(&h), "layer inside");
}

#[test]
fn one_artboard_keeps_its_page() {
    let (mut h, ids) = harness();
    let board = artboard(&mut h, &[ids.p[0]]);
    select(&mut h, &[board]);
    assert!(!empty(&h));
}

#[test]
fn same_kind_selections_keep_their_pages() {
    let (mut h, ids) = harness();
    h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    select(&mut h, &ids.p);
    // P1, P2 and P3 are 60 x 60 at x 10, 100 and 190, y 100: joined, 240 wide at (10, 100).
    assert_eq!([value(&h, "Width"), value(&h, "X position"), value(&h, "Y position")], [240.0, 10.0, 100.0], "pixel layers: the union box");
    select(&mut h, &ids.t);
    assert!(!empty(&h), "type layers");
    assert!(h.query_all_by_label_contains("Character").next().is_some(), "type layers keep the type page");
    select(&mut h, &ids.v);
    assert!(has_field(&h, "Width"), "live shapes");
    assert!(h.query_all_by_label_contains("Unite Shapes").next().is_some(), "Combine Shapes stays");
}
