//! Free Transform's reference point off the centre while the box is distorted on the canvas: one placed by hand stays
//! where it is in the document, one on an edge stays in the middle of that edge (#28331). The numbers were measured in
//! the reference application.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::layers_panel_nodes::{click, drag};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// Free Transform open on a filled 500 x 300 layer at 200,200, the reference point shown.
fn harness() -> AppHarness {
    // Wide enough that the options bar shows all its fields.
    let mut h = Harness::builder().with_size(vec2(2400.0, 1400.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 900, "height": 600})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 200, "width": 500, "height": 300})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": true})).unwrap();
        app.ui.extras.snap = false;
        app
    });
    // The Properties panel has fields of the same names.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    h
}

fn distort(h: &mut AppHarness, from: [f64; 2], to: [f64; 2]) {
    let [from, to] = [from, to].map(|at| to_screen(h.state(), at));
    drag(h, from, to, Modifiers::COMMAND);
}

/// X and Y as the options bar shows them.
fn shown(h: &AppHarness) -> [f64; 2] {
    ["X position", "Y position"].map(|label| {
        let value = h.get_by_label(label).value().unwrap_or_default();
        // The decimal mark is the system's.
        let number: String = value.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect();
        number.replace(',', ".").parse().unwrap_or_else(|_| panic!("{label} shows {value:?}"))
    })
}

#[test]
fn a_point_placed_by_hand_stays_and_one_on_an_edge_keeps_its_middle_through_a_distort() {
    let mut h = harness();
    let at = to_screen(h.state(), [300.0, 260.0]);
    click(&mut h, at, Modifiers::ALT);
    let placed = shown(&h);
    assert!((placed[0] - 300.0).abs() <= 1.0 && (placed[1] - 260.0).abs() <= 1.0, "the Alt-click places the point: {placed:?}");

    distort(&mut h, [200.0, 200.0], [300.0, 250.0]);
    let quad = h.state().ui.transform.as_ref().expect("the box stays open").quad_array();
    assert!((quad[0][0] - 300.0).abs() < 0.02 && (quad[0][1] - 250.0).abs() < 0.02, "the corner moved: {quad:?}");
    assert_eq!(shown(&h), placed, "the point stays in the document");

    let cell = h.get_by_role_and_label(Role::RadioButton, "Right").rect().center();
    click(&mut h, cell, Modifiers::NONE);
    distort(&mut h, [700.0, 200.0], [600.0, 250.0]);
    assert_eq!(shown(&h), [650.0, 375.0], "halfway between the right edge's corners");
}
