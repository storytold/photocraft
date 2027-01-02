//! A guide dragged with the Move tool snaps to the edges of the selected layer too: the Move tool drags no layer then,
//! so the selected layer is a target. A Move drag of the layer itself still leaves it out.

use egui::{Modifiers, Pos2, pos2, vec2};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type AppHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// A's bottom edge.
const A_BOTTOM: f64 = 260.0;

/// 1000 x 800 document, pixel layer A at (100,100)-(300,260) selected, rulers and Snap on, the Move tool, 100 % zoom.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "A"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 160})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.extras.rulers = true;
    app.ui.extras.snap = true;
    app.ui.tool = Tool::Move;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    (v.zoom, v.center) = (1.0, [300.0, 300.0]);
    v.clear_pending();
    h.run_steps(2);
    h
}

fn canvas_at(h: &AppHarness, x: f64, y: f64) -> Pos2 {
    testing::to_screen(h.state(), [x, y])
}

/// Presses at `from`, moves to `to` in steps past the drag threshold and lets go there.
fn drag(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0)));
        h.run_steps(2);
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn horizontal_guides(h: &AppHarness) -> Vec<f64> {
    h.state().session.active().unwrap().doc.guides.horizontal.clone()
}

#[test]
fn a_ruler_guide_snaps_to_the_selected_layer_edge_with_the_move_tool() {
    let mut h = harness();
    let st = h.state().session.active().unwrap();
    let a = st.doc.layers.iter().find(|layer| layer.name == "A").expect("layer A").id;
    assert_eq!(st.selected_layers(), &[a], "A stays the selected layer before the drag");
    let rect = testing::view(h.state()).expect("the canvas showed").rect;
    let from = pos2(canvas_at(&h, 200.0, 263.0).x, rect.top() - 4.0);
    let to = canvas_at(&h, 200.0, 263.0);
    drag(&mut h, from, to);
    assert_eq!(horizontal_guides(&h), vec![A_BOTTOM], "released 3 px from A's bottom edge, the guide snaps onto it");
}

#[test]
fn a_ruler_guide_8_pixels_from_the_selected_layer_edge_stays_where_released() {
    let mut h = harness();
    let rect = testing::view(h.state()).expect("the canvas showed").rect;
    let from = pos2(canvas_at(&h, 200.0, 268.0).x, rect.top() - 4.0);
    let to = canvas_at(&h, 200.0, 268.0);
    drag(&mut h, from, to);
    let guides = horizontal_guides(&h);
    assert_eq!(guides.len(), 1, "one guide placed, got {guides:?}");
    assert!((guides[0] - 268.0).abs() < 0.5, "8 px away it does not snap, got {guides:?}");
}

#[test]
fn an_existing_guide_dragged_with_the_move_tool_snaps_to_the_selected_layer_edge() {
    let mut h = harness();
    h.state_mut().run("view.newGuide", json!({"orientation": "horizontal", "position": 400})).unwrap();
    h.run_steps(2);
    let (from, to) = (canvas_at(&h, 600.0, 400.0), canvas_at(&h, 600.0, 263.0));
    drag(&mut h, from, to);
    assert_eq!(horizontal_guides(&h), vec![A_BOTTOM]);
}

#[test]
fn a_move_drag_of_the_layer_still_leaves_it_out_of_the_targets() {
    let mut h = harness();
    let (from, to) = (canvas_at(&h, 200.0, 180.0), canvas_at(&h, 200.0, 190.0));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0)));
        h.run_steps(2);
    }
    let layer = h.state().session.active().unwrap().active_layer;
    assert!(!h.state().guide_dragging, "a layer drag is no guide drag");
    assert!(super::snap_ui::moving_set(h.state()).iter().any(|id| Some(*id) == layer), "A is the layer being moved");
}
