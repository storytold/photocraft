//! #34367: a guide dragged with the Move tool snaps to the selected layer's edge even when the
//! active document is also shown in a second view (Window > Arrange > New Window for Document),
//! tiled after the view the drag runs in. The second view's pass must not clear `guide_dragging`.

use egui::{Modifiers, Pos2, pos2, vec2};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::document_windows::{activate_view, front_key, view_mut};
use crate::canvas::testing;
use crate::state::{Tool, ViewKey};
use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;

type AppHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// A's bottom edge.
const A_BOTTOM: f64 = 260.0;

/// The 1000 x 800 document, layer A at (100,100)-(300,260) selected, rulers and
/// Snap on, the Move tool, one view at 100 % centred on (300, 300).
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

fn host(key: ViewKey) -> CanvasHost {
    CanvasHost { view: key.view, ..CanvasHost::main(0) }
}

/// The screen point of document point (`x`, `y`) through the pane of `key`.
fn pane_at(h: &AppHarness, key: ViewKey, x: f64, y: f64) -> Pos2 {
    let view = ToolHost::shown_space(h.state().ctx(), host(key).canvas_id()).expect("the pane is shown").view;
    let pos = view.to_screen(Point::new(x, y));
    assert!(view.rect.contains(pos), "{pos:?} is in {:?}", view.rect);
    pos
}

/// The top ruler point above document x `x` in the pane of `key`.
fn pane_top_ruler_at(h: &AppHarness, key: ViewKey, x: f64, y: f64) -> Pos2 {
    let rect = ToolHost::shown_space(h.state().ctx(), host(key).canvas_id()).expect("the pane is shown").view.rect;
    let at = pane_at(h, key, x, y);
    pos2(at.x, rect.top() - 4.0)
}

/// Presses at `from`, moves to `to` in steps past the drag threshold and lets go there. While the
/// drag runs, checks `guide_dragging` after the pass that draws both views.
fn drag(h: &mut AppHarness, from: Pos2, to: Pos2, mut check_during: impl FnMut(&AppHarness)) {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0)));
        h.run_steps(2);
        if i == 2 {
            check_during(h);
        }
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Presses at `from` and moves halfway to `to`, leaving the button held.
fn press_and_move(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=2 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0)));
        h.run_steps(2);
    }
}

/// Releases the primary button at `at`.
fn release(h: &mut AppHarness, at: Pos2) {
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn horizontal_guides(h: &AppHarness) -> Vec<f64> {
    h.state().session.active().unwrap().doc.guides.horizontal.clone()
}

/// A's two views tiled, with the front view (the one the drag runs in) in the pane drawn first,
/// so the other view's pass draws after the dragging view in the same frame.
fn tiled_two_views(h: &mut AppHarness) -> ViewKey {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);
    let panes = crate::canvas::document_area::pane_views(h.state(), h.state().last_canvas_rect).expect("the views are tiled");
    assert_eq!(panes.len(), 2, "two panes, one per view: {panes:?}");
    let first_drawn = panes[0].0;
    // Make the first-drawn view the document's front view, so the drag runs there.
    activate_view(h.state_mut(), first_drawn);
    assert_eq!(front_key(h.state(), 0), Some(first_drawn));
    for (key, _, _) in &panes {
        let view = view_mut(h.state_mut(), *key).unwrap();
        (view.zoom, view.center) = (1.0, [300.0, 300.0]);
        view.clear_pending();
    }
    h.run_steps(3);
    first_drawn
}

#[test]
fn a_ruler_guide_snaps_to_the_selected_layer_edge_with_a_second_view() {
    let mut h = harness();
    let dragging = tiled_two_views(&mut h);
    let from = pane_top_ruler_at(&h, dragging, 200.0, 263.0);
    let to = pane_at(&h, dragging, 200.0, 263.0);
    drag(&mut h, from, to, |h| assert!(h.state().guide_dragging, "the guide drag stays live after the other view drew"));
    assert_eq!(horizontal_guides(&h), vec![A_BOTTOM], "released 3 px from A's bottom edge, the guide snaps onto it");
}

#[test]
fn closing_the_dragging_view_clears_the_guide_drag() {
    let mut h = harness();
    let dragging = tiled_two_views(&mut h);
    let (from, to) = (pane_top_ruler_at(&h, dragging, 200.0, 263.0), pane_at(&h, dragging, 200.0, 263.0));
    press_and_move(&mut h, from, to);
    assert!(h.state().guide_dragging, "the guide drag is live before the view closes");
    assert_eq!(h.state().guide_drag_view, Some(host(dragging)));
    assert!(crate::canvas::document_windows::close_active_view(h.state_mut()), "the document has another view");
    assert!(!h.state().guide_dragging && h.state().guide_drag_view.is_none(), "closing the owner view clears its guide drag");
    release(&mut h, to);
    assert!(!h.state().guide_dragging && h.state().guide_drag_view.is_none(), "the released drag leaves no stale guide state");
}

#[test]
fn switching_documents_during_a_guide_drag_clears_the_guide_drag() {
    let mut h = harness();
    let dragging = tiled_two_views(&mut h);
    let (from, to) = (pane_top_ruler_at(&h, dragging, 200.0, 263.0), pane_at(&h, dragging, 200.0, 263.0));
    press_and_move(&mut h, from, to);
    assert!(h.state().guide_dragging, "the guide drag is live before the document switch");
    assert_eq!(h.state().guide_drag_view, Some(host(dragging)));
    h.state_mut().run("file.new", json!({"width": 300, "height": 300})).unwrap();
    release(&mut h, to);
    assert_eq!(h.state().session.active_index(), Some(1), "the new document is active");
    assert!(!h.state().guide_dragging && h.state().guide_drag_view.is_none(), "the other document inherits no guide drag");
}
