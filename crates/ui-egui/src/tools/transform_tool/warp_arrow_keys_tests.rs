//! #27831: in Warp mode, arrow keys with no point of the grid picked move the warp, not the layer behind it.

use super::*;
use egui::{Key, Modifiers};

/// Warp mode over a pixel layer's square, 80..560 of a 640 px document, on the drawn canvas with `tool` selected.
fn warp_harness(tool: Tool, setup: impl FnOnce(&mut PhotocraftApp)) -> Harness {
    warp_in(canvas_harness, tool, setup)
}

/// [`warp_harness`] on the canvas or in the whole window, as `open` draws it.
fn warp_in(open: fn(Box<PhotocraftApp>, egui::Vec2) -> Harness, tool: Tool, setup: impl FnOnce(&mut PhotocraftApp)) -> Harness {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    setup(&mut app);
    app.ui.tool = tool;
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let mut h = open(app, egui::vec2(1400.0, 900.0));
    h.run_steps(4);
    h
}

/// [`warp_harness`]'s warp without a window: what an arrow does to it is `nudge_warp`'s, which the canvas hands the
/// arrow's move (`arrow_keys_move_the_warp_and_enter_is_one_step`).
fn warp_app() -> Box<PhotocraftApp> {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    app
}

/// Moves the warp as an arrow key's step of (`dx`, `dy`) document pixels does.
fn nudge(app: &mut PhotocraftApp, dx: f64, dy: f64) {
    super::super::nudge_warp(app, Vec2::new(dx, dy), 0.0);
}

fn arrows(h: &mut Harness, key: Key, mods: Modifiers, times: usize) {
    for _ in 0..times {
        h.key_press_modifiers(mods, key);
        h.run_steps(2);
    }
}

/// Every point of the open warp's mesh moved by (`dx`, `dy`) from `before`.
fn assert_moved(app: &PhotocraftApp, before: &WarpMesh, by: (f64, f64)) {
    let after = warp_mesh(app);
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
    // The whole window, whose shortcuts and panels must leave the keys to the warp.
    let mut h = warp_in(harness, Tool::Move, |_| {});
    let (mesh, bounds, history) = (warp_mesh(h.state()), layer_bounds(h.state()), steps(h.state()));
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 3);
    arrows(&mut h, Key::ArrowDown, Modifiers::SHIFT, 1);
    assert_moved(h.state(), &mesh, (3.0, 10.0));
    assert_eq!((layer_bounds(h.state()), steps(h.state())), (bounds, history.clone()), "the layer waits for the commit");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().ui.transform.is_none(), "{}", h.state().ui.status);
    assert_eq!(layer_bounds(h.state()), bounds.translate(3, 10));
    assert_eq!(steps(h.state())[history.len()..], ["Warp"]);
}

#[test]
fn escape_drops_the_arrow_moves() {
    let mut h = warp_in(harness, Tool::Move, |_| {});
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
    let mut app = warp_app();
    let (mesh, history) = (warp_mesh(&app), steps(&app));
    nudge(&mut app, -1.0, 0.0);
    assert_moved(&app, &mesh, (-1.0, 0.0));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.undo", json!({})).unwrap();
    assert_moved(&app, &mesh, (0.0, 0.0));
    assert_eq!(steps(&app), history);
}

/// Another tool's arrows (a selection tool moves the outline) and the Move tool's chords (Alt copies the layer) stay out
/// of an open warp too. The canvas has the focus, as after a click on it: without it only plain and Shift arrows reach a tool.
#[test]
fn no_tool_or_chord_edits_the_document_behind_the_warp() {
    let select = |app: &mut PhotocraftApp| {
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    };
    for (tool, mods) in [(Tool::RectMarquee, Modifiers::NONE), (Tool::Move, Modifiers::ALT), (Tool::RectMarquee, Modifiers::COMMAND)] {
        let mut h = warp_harness(tool, select);
        let canvas = crate::canvas::document_display::CanvasHost::primary(h.state(), 0).canvas_id();
        h.ctx.memory_mut(|m| m.request_focus(canvas));
        h.run_steps(2);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(canvas), "{tool:?} {mods:?}");
        let (from, history) = (warp_mesh(h.state()).points[0], steps(h.state()));
        arrows(&mut h, Key::ArrowRight, mods, 1);
        assert_eq!(steps(h.state()), history, "{tool:?} {mods:?}");
        let to = warp_mesh(h.state()).points[0];
        assert!((to.x - from.x - 1.0).abs() < 1e-6 && (to.y - from.y).abs() < 1e-6, "{tool:?} {mods:?}: {from:?} -> {to:?}");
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

/// A cylinder's five handles move with it.
#[test]
fn a_cylinder_stays_a_cylinder_and_moves() {
    let mut app = warp_app();
    set_warp(&mut app, cylinder_start([80.0, 80.0, 560.0, 560.0]));
    let shown = |app: &PhotocraftApp| session_warp(app).cylinder().expect("a cylinder").to_array();
    let before = shown(&app);
    nudge(&mut app, 0.0, 2.0);
    let after = shown(&app);
    for (i, by) in [0.0, 2.0, 0.0, 2.0, 0.0, 0.0, 0.0].into_iter().enumerate() {
        assert!((after[i] - before[i] - by).abs() < 1e-9, "{before:?} -> {after:?}");
    }
    assert_eq!(cylinder_values(&session_warp(&app).applied()).map(|v| v.to_array()), Some(after), "the commit takes the cylinder shown");
}

/// A preset style stays that style with its Bend, and the commit puts its shape where the preview showed it.
#[test]
fn a_preset_keeps_its_style_and_moves() {
    let commit_after = |dx: f64| {
        let mut app = warp_app();
        set_warp(&mut app, Warp::preset(WarpStyle::Bulge, 20.0, [80.0, 80.0, 560.0, 560.0]));
        let before = warp_mesh(&app);
        if dx != 0.0 {
            nudge(&mut app, dx, 0.0);
        }
        assert_moved(&app, &before, (dx, 0.0));
        let warp = &session_warp(&app).warp;
        assert_eq!((warp.style, warp.bend), (WarpStyle::Bulge, 20.0));
        commit(&mut app);
        layer_bounds(&app)
    };
    let (still, moved) = (commit_after(0.0), commit_after(10.0));
    let off = [moved.x0 - still.x0 - 10, moved.x1 - still.x1 - 10, moved.y0 - still.y0, moved.y1 - still.y1];
    assert!(off.iter().all(|d| d.abs() <= 1), "{still:?} -> {moved:?}");
}

/// The grid is edited where it is shown: a point dragged after the arrows lands where it was dropped, and the rest stays.
#[test]
fn a_grid_edit_after_the_arrows_keeps_the_move() {
    let mut app = warp_app();
    let before = warp_mesh(&app);
    nudge(&mut app, 20.0, 0.0);
    assert_moved(&app, &before, (20.0, 0.0));
    let mut mesh = warp_mesh(&app);
    mesh.points[0].x -= 16.0;
    pull_mesh(&mut app, 1, mesh.clone());
    assert_moved(&app, &mesh, (0.0, 0.0));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.splitWarpVertically", json!({"at": [340, 320]})).unwrap();
    let split = warp_mesh(&app);
    assert!((split.point(3, 3).x - 340.0).abs() < 1.0, "the split runs through the point given: {:?}", split.point(3, 3));
}

/// An arrow pressed while a drag of the grid runs is taken and does nothing: the drag applies its steps to the warp it
/// captured at the press, which would drop the move and still leave its session step. Once the drag has landed the
/// arrows move the warp again.
#[test]
fn an_arrow_during_a_grid_drag_is_lost_without_a_step() {
    let mut h = warp_harness(Tool::Move, |_| {});
    let view = crate::canvas::document_display::active_view(h.state()).unwrap();
    let from = view.to_screen(craft::behavior::kurbo::Point::new(320.0, 320.0));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let (bounds, history) = (layer_bounds(h.state()), steps(h.state()));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(from + egui::vec2(20.0, 0.0)));
    h.run_steps(1);
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 2);
    assert_eq!(session_warp(h.state()).moved, craft::behavior::kurbo::Vec2::ZERO, "no move while the button is down");
    h.event(egui::Event::PointerMoved(from + egui::vec2(40.0, 0.0)));
    h.run_steps(1);
    h.event(button(from + egui::vec2(40.0, 0.0), false));
    h.run_steps(3);
    assert_eq!(session_warp(h.state()).moved, craft::behavior::kurbo::Vec2::ZERO, "the landed drag has no arrow move");
    assert_eq!((layer_bounds(h.state()), steps(h.state())), (bounds, history), "the layer behind the session did not move either");
    let landed = warp_mesh(h.state());
    arrows(&mut h, Key::ArrowRight, Modifiers::NONE, 1);
    assert_moved(h.state(), &landed, (1.0, 0.0));
}

/// Reset is the untouched box again.
#[test]
fn reset_takes_the_arrow_moves_back() {
    let mut app = warp_app();
    let mesh = warp_mesh(&app);
    nudge(&mut app, 2.0, 0.0);
    assert_moved(&app, &mesh, (2.0, 0.0));
    reset_warp(&mut app);
    assert_moved(&app, &mesh, (0.0, 0.0));
}

/// Warp mode over a type layer with a Warp Text.
fn type_app() -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 60, "y": 120, "text": "Hello"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.warpText", json!({"layer": id.0, "style": "flag", "bend": 30})).unwrap();
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    (app, id)
}

/// Warp over type: the arrows move the layer with the commit, in one step, and its Warp Text stays.
#[test]
fn a_type_layer_moves_and_keeps_its_warp() {
    let (mut app, id) = type_app();
    let text = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.warp.clone(),
        _ => panic!("still type"),
    };
    let (bounds, history, warp) = (layer_bounds(&app), steps(&app), text(&app));
    assert!(warp.is_some());
    nudge(&mut app, 10.0, 0.0);
    assert_eq!((layer_bounds(&app), steps(&app)), (bounds, history.clone()), "the layer waits for the commit");
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    assert_eq!(layer_bounds(&app), bounds.translate(10, 0));
    assert_eq!(steps(&app)[history.len()..], ["Warp"]);
    assert_eq!(text(&app), warp);
}

/// Type moves by whole pixels. Over steps between them, as an arrow's are in a turned view, the whole move is rounded,
/// not each step: ten right arrows keep to the screen's horizontal, and the layer lands where the preview showed it.
#[test]
fn a_type_layer_lands_where_the_preview_showed_its_fractional_steps() {
    let (mut app, _) = type_app();
    let (from, bounds) = (warp_mesh(&app).points[0], layer_bounds(&app));
    // Zoomed, so the key's direction in document space is not one document pixel long by itself.
    app.ui.views[0].zoom = 4.0;
    app.ui.views[0].rotation = 20.0;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
    let view = app.ui.views[0].canvas_view(rect, 1.0, false, 1.0);
    let step = crate::transform_tool::nudge_step(view.unmap_vec(egui::vec2(1.0, 0.0)), false).unwrap();
    for _ in 0..10 {
        nudge(&mut app, step.x, step.y);
    }
    let by = warp_mesh(&app).points[0] - from;
    assert!((by.hypot() - 10.0).abs() < 1.0, "ten one-pixel steps of {step:?} show {by:?}");
    let shown = view.map_vec(by);
    assert!(shown.x > 0.0 && shown.y.abs() < 0.1 * shown.x, "right arrows show {shown:?} on the screen");
    commit(&mut app);
    let after = layer_bounds(&app);
    let landed = (f64::from(after.x0 - bounds.x0), f64::from(after.y0 - bounds.y0));
    assert!((landed.0 - by.x).abs() < 1e-6 && (landed.1 - by.y).abs() < 1e-6, "shown {by:?}, landed {landed:?}");
}

/// Enter in the same pass as an arrow (a slow frame) applies that arrow too, in the one step: with the options bar shown,
/// whose apply button takes the Enter before the canvas gets a key, and with it hidden.
#[test]
fn an_arrow_in_the_same_pass_as_enter_counts() {
    let press = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    for bar in [true, false] {
        let mut h = warp_in(harness, Tool::Move, |app| app.ui.panels.options_bar = bar);
        let (bounds, history) = (layer_bounds(h.state()), steps(h.state()));
        h.input_mut().events.extend([press(Key::ArrowRight, true), press(Key::ArrowRight, false), press(Key::Enter, true), press(Key::Enter, false)]);
        h.run_steps(3);
        assert!(h.state().ui.transform.is_none(), "bar {bar}: {}", h.state().ui.status);
        assert_eq!(layer_bounds(h.state()), bounds.translate(1, 0), "bar {bar}");
        assert_eq!(steps(h.state())[history.len()..], ["Warp"], "bar {bar}");
    }
}

/// Arrows that cancel out leave an untouched warp in a turned view too, where a step is no whole number: Enter adds no step.
/// Over a smart object, whose warp the engine applies also when it changes nothing.
#[test]
fn arrows_that_cancel_out_in_a_turned_view_are_no_edit() {
    let mut h = warp_harness(Tool::Move, |app| {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    });
    h.state_mut().ui.views[0].rotation = 20.0;
    h.run_steps(3);
    let history = steps(h.state());
    for key in [Key::ArrowRight, Key::ArrowDown, Key::ArrowLeft, Key::ArrowUp] {
        arrows(&mut h, key, Modifiers::NONE, 3);
    }
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().ui.transform.is_none(), "{}", h.state().ui.status);
    assert_eq!(steps(h.state()), history);
}

/// Leaving Warp for the box keeps the warp (#27785), and with it the arrows' move.
#[test]
fn the_box_keeps_the_arrow_moves_when_warp_is_left() {
    let mut app = warp_app();
    let bounds = layer_bounds(&app);
    nudge(&mut app, 10.0, 0.0);
    assert!(hold_warp(&mut app));
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    assert_eq!(layer_bounds(&app), bounds.translate(10, 0));
}
