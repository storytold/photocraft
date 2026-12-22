//! #27831: in Warp mode, arrow keys with no point of the grid picked move the warp, not the layer behind it.

use super::*;
use egui::{Key, Modifiers};

/// Warp mode over a pixel layer's square, 80..560 of a 640 px document, on the drawn canvas with `tool` selected.
fn warp_harness(tool: Tool, setup: impl FnOnce(&mut PhotocraftApp)) -> Harness {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    setup(&mut app);
    app.ui.tool = tool;
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let mut h = harness(app, egui::vec2(1400.0, 900.0));
    h.run_steps(4);
    h
}

fn arrows(h: &mut Harness, key: Key, mods: Modifiers, times: usize) {
    for _ in 0..times {
        h.key_press_modifiers(mods, key);
        h.run_steps(2);
    }
}

/// Every point of the open warp's mesh moved by (`dx`, `dy`) from `before`.
fn assert_moved(h: &Harness, before: &WarpMesh, by: (f64, f64)) {
    let after = warp_mesh(h.state());
    assert_eq!(after.points.len(), before.points.len());
    for (a, b) in after.points.iter().zip(&before.points) {
        assert!((a.x - b.x - by.0).abs() < 1e-6 && (a.y - b.y - by.1).abs() < 1e-6, "{b:?} -> {a:?}, not by {by:?}");
    }
}

fn layer_bounds(app: &PhotocraftApp) -> photocraft_geom::Rect {
    let st = app.session.active().unwrap();
    photocraft_engine::transform_cmds::transform_bounds(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap())
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn arrow_keys_move_the_warp_and_enter_is_one_step() {
    let mut h = warp_harness(Tool::Move, |_| {});
    let (mesh, bounds, history) = (warp_mesh(h.state()), layer_bounds(h.state()), steps(h.state()));
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 3);
    arrows(&mut h, Key::ArrowDown, Modifiers::SHIFT, 1);
    assert_moved(&h, &mesh, (3.0, 10.0));
    assert_eq!((layer_bounds(h.state()), steps(h.state())), (bounds, history.clone()), "the layer waits for the commit");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().ui.transform.is_none(), "{}", h.state().ui.status);
    assert_eq!(layer_bounds(h.state()), bounds.translate(3, 10));
    assert_eq!(steps(h.state())[history.len()..], ["Warp"]);
}

#[test]
fn escape_drops_the_arrow_moves() {
    let mut h = warp_harness(Tool::Move, |_| {});
    let (bounds, history) = (layer_bounds(h.state()), steps(h.state()));
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.transform.is_none());
    assert_eq!((layer_bounds(h.state()), steps(h.state())), (bounds, history));
}

/// Undo in the session takes the move back, and the layer stays where it is.
#[test]
fn undo_takes_an_arrow_move_back() {
    let mut h = warp_harness(Tool::Move, |_| {});
    let (mesh, history) = (warp_mesh(h.state()), steps(h.state()));
    arrows(&mut h, Key::ArrowLeft, Modifiers::NONE, 1);
    assert_moved(&h, &mesh, (-1.0, 0.0));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.undo", json!({})).unwrap();
    assert_moved(&h, &mesh, (0.0, 0.0));
    assert_eq!(steps(h.state()), history);
}

/// Another tool's arrows (a selection tool moves the outline) and the Move tool's chords (Alt copies the layer) stay out
/// of an open warp too.
#[test]
fn no_tool_or_chord_edits_the_document_behind_the_warp() {
    let select = |app: &mut PhotocraftApp| {
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    };
    for (tool, mods) in [(Tool::RectMarquee, Modifiers::NONE), (Tool::Move, Modifiers::ALT), (Tool::RectMarquee, Modifiers::COMMAND)] {
        let mut h = warp_harness(tool, select);
        let (mesh, history) = (warp_mesh(h.state()), steps(h.state()));
        arrows(&mut h, Key::ArrowRight, mods, 1);
        assert_eq!(steps(h.state()), history, "{tool:?} {mods:?}");
        assert_moved(&h, &mesh, (1.0, 0.0));
    }
}

/// With the view turned a quarter, the key still moves the warp the way its arrow points on the screen.
#[test]
fn arrow_keys_follow_a_turned_view() {
    let mut h = warp_harness(Tool::Move, |_| {});
    h.state_mut().ui.views[0].rotation = 90.0;
    h.run_steps(3);
    let before = warp_mesh(h.state());
    let screen = |h: &Harness, p| crate::canvas::document_display::active_view(h.state()).unwrap().to_screen(p);
    let from = screen(&h, before.points[0]);
    arrows(&mut h, Key::ArrowRight, Modifiers::SHIFT, 1);
    let to = screen(&h, warp_mesh(h.state()).points[0]);
    assert!(to.x > from.x + 1.0 && (to.y - from.y).abs() < 0.5, "{from:?} -> {to:?}");
}

#[test]
fn a_cylinder_stays_a_cylinder_and_moves() {
    let mut h = warp_harness(Tool::Move, |_| {});
    set_warp(h.state_mut(), Warp::cylinder(&CylinderValues::for_box([80.0, 80.0, 560.0, 560.0]).to_array(), [80.0, 80.0, 560.0, 560.0]).unwrap());
    h.run_steps(2);
    let before = cylinder_of(h.state());
    arrows(&mut h, Key::ArrowDown, Modifiers::NONE, 2);
    let after = cylinder_of(h.state());
    for (i, by) in [0.0, 2.0, 0.0, 2.0, 0.0, 0.0, 0.0].into_iter().enumerate() {
        assert!((after[i] - before[i] - by).abs() < 1e-9, "{before:?} -> {after:?}");
    }
}

/// A preset style keeps its shape.
#[test]
fn a_preset_moves_with_its_shape() {
    let mut h = warp_harness(Tool::Move, |_| {});
    set_warp(h.state_mut(), Warp::preset(WarpStyle::Arc, 50.0, [80.0, 80.0, 560.0, 560.0]));
    h.run_steps(2);
    let before = warp_mesh(h.state());
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 2);
    assert_moved(&h, &before, (2.0, 0.0));
}
