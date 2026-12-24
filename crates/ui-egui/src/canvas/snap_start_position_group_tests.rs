//! #28346: a dragged group, or several dragged layers, lines up with where its layers started. The moving box is the
//! union; the targets are the start boxes of the visible layers, one by one. With Snap on a group is also pulled there.

use super::*;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::ViewKey;
use craft::behavior::geometry::SnapLine;
use egui_kittest::Harness;
use serde_json::json;

/// The measured group's layers, left, top, right and bottom. Their union is 100,100 to 470,330.
const TOP: (&str, [i32; 4]) = ("Top", [150, 100, 250, 160]);
const LFT: (&str, [i32; 4]) = ("Lft", [100, 200, 180, 260]);
const RGT: (&str, [i32; 4]) = ("Rgt", [300, 180, 470, 240]);
const BOT: (&str, [i32; 4]) = ("Bot", [220, 290, 320, 330]);
const ALL: [(&str, [i32; 4]); 4] = [TOP, LFT, RGT, BOT];

/// A 1000 x 800 document at 100 % with `layers`, the Move tool without Auto-Select, Smart Guides on.
fn document(layers: &[(&str, [i32; 4])], snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    set_up(&mut app, layers, snap);
    app
}

fn set_up(app: &mut PhotocraftApp, layers: &[(&str, [i32; 4])], snap: bool) {
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    // The tests' window is 800 x 600: the presses, the topmost at y 120, land on the canvas, clear of its edges.
    app.ui.views[0].center = [400.0, 300.0];
    app.ui.views[0].clear_pending();
    for (name, [x0, y0, x1, y1]) in layers {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.show.smart_guides = true;
}

fn select(app: &mut PhotocraftApp, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        app.run("layer.select", json!({"name": name, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

fn group(app: &mut PhotocraftApp, names: &[&str], as_name: &str) {
    select(app, names);
    app.run("layer.groupLayers", json!({"name": as_name})).unwrap();
}

/// The four layers in group G, which is selected.
fn grouped(snap: bool) -> Box<PhotocraftApp> {
    let mut app = document(&ALL, snap);
    group(&mut app, &ALL.map(|(name, _)| name), "G");
    app
}

fn id_of(app: &PhotocraftApp, name: &str) -> LayerId {
    app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id
}

fn hide(app: &mut PhotocraftApp, name: &str) {
    let id = id_of(app, name);
    app.session
        .edit("hide", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
}

/// Drags the selection by `by`: the last move's lines and how far layer `name` ended up from `start`.
fn drag(app: &mut PhotocraftApp, by: [i32; 2], (name, start): (&str, [i32; 4])) -> (Vec<SnapLine>, [i32; 2]) {
    let none = egui::Modifiers::NONE;
    let [x, y] = [f64::from(start[0] + 20), f64::from(start[1] + 20)];
    let [dx, dy] = by.map(f64::from);
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + dx / 2.0 + 30.0, y: y + dy / 2.0 + 30.0, pressure: 1.0 }, none);
    let lines = tool_event_response(app, ToolEvent::Move { x: x + dx, y: y + dy, pressure: 1.0 }, none).snapped;
    tool_event(app, ToolEvent::Up { x: x + dx, y: y + dy }, none);
    let id = id_of(app, name);
    let b = app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    (lines, [b.x0 - start[0], b.y0 - start[1]])
}

/// The span of the line along `along` at `at`.
fn span(lines: &[SnapLine], along: Axis, at: i32) -> Option<(f64, f64)> {
    lines.iter().find(|l| l.along == along && (l.position - f64::from(at)).abs() < 1e-6).and_then(|l| l.span)
}

/// The measured lines of the four layers dragged with Snap off, nothing pulling.
fn draws_the_measured_lines(mut app: impl FnMut() -> Box<PhotocraftApp>) {
    let (lines, moved) = drag(&mut app(), [41, 0], TOP);
    assert_eq!(moved, [41, 0]);
    for y in [100, 330] {
        assert_eq!(span(&lines, Axis::X, y), Some((141.0, 511.0)), "y={y}: {lines:?}");
    }
    assert_eq!(span(&lines, Axis::X, 215), None, "the union's own centre is no target: {lines:?}");
    let (lines, moved) = drag(&mut app(), [0, 41], TOP);
    assert_eq!(moved, [0, 41]);
    for x in [100, 470] {
        assert_eq!(span(&lines, Axis::Y, x), Some((141.0, 371.0)), "x={x}: {lines:?}");
    }
    assert_eq!(span(&lines, Axis::Y, 285), None, "the union's own centre is no target: {lines:?}");
    let (lines, _) = drag(&mut app(), [203, 80], TOP);
    assert_eq!(span(&lines, Axis::X, 180), Some((300.0, 673.0)), "the line begins at Rgt's start left: {lines:?}");
}

#[test]
fn a_group_draws_lines_to_where_its_layers_started() {
    draws_the_measured_lines(|| grouped(false));
}

#[test]
fn several_layers_draw_the_same_lines_as_their_group() {
    draws_the_measured_lines(|| {
        let mut app = document(&ALL, false);
        select(&mut app, &ALL.map(|(name, _)| name));
        app
    });
}

/// Their pull is not measured: with Snap on they stay where they are dropped, and an exact match draws its line.
#[test]
fn several_layers_are_not_pulled() {
    for (dy, line) in [(84, false), (80, true)] {
        let mut app = document(&ALL, true);
        select(&mut app, &ALL.map(|(name, _)| name));
        let (lines, moved) = drag(&mut app, [218, dy], TOP);
        assert_eq!(moved[1], dy);
        assert_eq!(span(&lines, Axis::X, 180).is_some(), line, "{dy}: {lines:?}");
    }
}

#[test]
fn a_group_is_pulled_to_where_its_layers_started() {
    for smart_guides in [true, false] {
        for (dy, lands, y) in [(5, 0, 100), (84, 80, 180), (86, 80, 180)] {
            let mut app = grouped(true);
            app.ui.view.show.smart_guides = smart_guides;
            let (lines, moved) = drag(&mut app, [218, dy], TOP);
            assert_eq!(moved[1], lands, "{dy} px down, Smart Guides {smart_guides}");
            if smart_guides {
                assert!(span(&lines, Axis::X, y).is_some(), "{dy} px down: {lines:?}");
            }
        }
    }
}

#[test]
fn a_group_of_one_layer_goes_back_from_seven_pixels_but_not_from_eight() {
    let b = ("B", [300, 120, 450, 240]);
    for (dx, lands) in [(2, 0), (5, 0), (7, 0), (8, 8)] {
        let mut app = document(&[b], true);
        group(&mut app, &["B"], "G");
        assert_eq!(drag(&mut app, [dx, 200], b).1[0], lands, "{dx} px right");
    }
}

#[test]
fn a_nested_layer_is_a_target_and_a_hidden_one_is_not() {
    let nested = || {
        let mut app = document(&ALL, true);
        group(&mut app, &["Rgt", "Bot"], "inner");
        group(&mut app, &["Top", "Lft", "inner"], "G");
        app
    };
    assert_eq!(drag(&mut nested(), [218, 84], TOP).1[1], 80, "Rgt in the nested group pulls");
    // Hidden itself, or through the group it is in.
    for hidden in ["Rgt", "inner"] {
        let mut app = nested();
        hide(&mut app, hidden);
        assert_eq!(drag(&mut app, [218, 84], TOP).1[1], 84, "{hidden} is hidden");
    }
    // A hidden layer still counts in the union.
    let mut app = grouped(false);
    hide(&mut app, "Rgt");
    let (lines, _) = drag(&mut app, [41, 0], TOP);
    assert_eq!(span(&lines, Axis::X, 100), Some((141.0, 511.0)), "{lines:?}");
}

#[test]
fn two_groups_have_the_layers_of_both_as_targets() {
    let two = |snap| {
        let mut app = document(&ALL, snap);
        group(&mut app, &["Top", "Lft"], "G1");
        group(&mut app, &["Rgt", "Bot"], "G2");
        select(&mut app, &["G1", "G2"]);
        app
    };
    assert_eq!(drag(&mut two(true), [218, 84], TOP).1[1], 80, "Rgt of the second group pulls");
    assert_eq!(drag(&mut two(true), [218, 5], RGT).1[1], 0, "Top of the first group pulls");
    let (lines, _) = drag(&mut two(false), [41, 0], TOP);
    for y in [100, 330] {
        assert_eq!(span(&lines, Axis::X, y), Some((141.0, 511.0)), "y={y}: {lines:?}");
    }
}

/// The group's box holds a shape's stroke, so the shape's start does too: by its path, 6 px further in, the right edge
/// would pull the group past its start.
#[test]
fn a_stroked_shape_in_a_group_counts_with_its_stroke() {
    let b = ("B", [300, 120, 450, 240]);
    let mut app = document(&[b], true);
    app.run(
        "shape.create",
        json!({"kind": "rect", "rect": [640, 120, 100, 80], "fill": "#5a5a5a", "stroke": {"width": 12, "color": "#000000", "align": "center"}}),
    )
    .unwrap();
    app.run("layer.select", json!({"name": "B", "mode": "add"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    app.ui.tool = Tool::Move;
    assert_eq!(drag(&mut app, [-4, 200], b).1[0], 0, "back to where the group started");
}

/// A press in a window that does not have the keyboard yet drags in its view while the document's other view is still
/// the front one: the 100 % that counts is the dragged view's.
#[test]
fn the_zoom_that_counts_is_the_dragged_views() {
    let (name, b) = ("B", [300, 120, 450, 240]);
    let mut h = Harness::builder().with_size(egui::vec2(1450.0, 850.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        set_up(&mut app, &[(name, b)], true);
        group(&mut app, &[name], "G");
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for id in ["window.arrange.newWindowForDocument", "window.arrange.floatAllInWindows"] {
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(4);
    }
    let doc = h.state().session.active().unwrap().doc.id;
    let front = ViewKey::first(doc);
    let other = document_windows::views_of(h.state(), doc).into_iter().find(|key| *key != front).unwrap();
    document_windows::activate_view(h.state_mut(), front);
    for ((_, rect), x) in h.state_mut().ui.document_windows.floating.iter_mut().zip([80.0, 600.0]) {
        *rect = egui::Rect::from_min_size(egui::pos2(x, 160.0), egui::vec2(480.0, 420.0));
    }
    for (key, zoom) in [(front, 0.5), (other, 1.0)] {
        let view = document_windows::view_mut(h.state_mut(), key).unwrap();
        (view.zoom, view.center) = (zoom, [375.0, 200.0]);
        view.clear_pending();
    }
    h.run_steps(4);

    let host = document_windows::host_of(h.state(), other).unwrap();
    let shown = ToolHost::shown_space(&ctx, host.canvas_id()).unwrap().view;
    let at = |x, y| shown.to_screen(Point::new(x, y));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(false);
    h.hover_at(at(320.0, 140.0));
    h.run_steps(2);
    h.event(button(at(320.0, 140.0), true));
    h.run_steps(1);
    for to in [at(350.0, 170.0), at(325.0, 200.0)] {
        h.event(egui::Event::PointerMoved(to));
        h.run_steps(1);
    }
    assert_eq!(document_windows::active_key(h.state()), Some(front), "the drag runs in the view that is not the front one");
    h.event(button(at(325.0, 200.0), false));
    h.run_steps(2);
    let id = id_of(h.state(), name);
    let moved = h.state().session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    assert_eq!([moved.x0 - b[0], moved.y0 - b[1]], [0, 60], "pulled back in x at the dragged view's 100 %");
}

/// A selection over part of both pixel layers cuts the dragged box to itself (150 to 350), but not the start boxes: the
/// layers' real left edge after 150 px is 250, not Rgt's start at 300. Not measured, so no start line is drawn.
#[test]
fn several_pixel_layers_cut_by_a_selection_draw_no_start_lines() {
    let mut app = document(&ALL, false);
    select(&mut app, &["Lft", "Rgt"]);
    app.run("select.rect", json!({"x": 150, "y": 150, "width": 200, "height": 150})).unwrap();
    let (lines, moved) = drag(&mut app, [150, 0], LFT);
    assert_eq!(moved, [150, 0], "the layers move whole");
    assert_eq!(span(&lines, Axis::Y, 300), None, "{lines:?}");
    for y in [180, 260] {
        assert_eq!(span(&lines, Axis::X, y), None, "y={y}: {lines:?}");
    }
    // A selection around both cuts nothing.
    let mut app = document(&ALL, false);
    select(&mut app, &["Lft", "Rgt"]);
    app.run("select.all", json!({})).unwrap();
    let (lines, _) = drag(&mut app, [150, 0], LFT);
    assert!(span(&lines, Axis::X, 180).is_some(), "{lines:?}");
}

/// Its start box would be the canvas, which was not measured for several layers.
#[test]
fn a_background_dragged_along_is_no_start_box() {
    let mut app = document(&[TOP], false);
    let background = app.session.active().unwrap().doc.background().unwrap().name.clone();
    select(&mut app, &[&background, "Top"]);
    let marks = start_marks(&app, [0.0, 0.0, 1000.0, 800.0], false, 1.0).unwrap().targets;
    assert!(marks.nearest(Axis::Y, 150.0, 0.5).is_some(), "Top's left");
    assert!(marks.nearest(Axis::Y, 1000.0, 0.5).is_none(), "the canvas's right");
}

/// Not measured, so nothing changed: a mask in the group, another zoom, a group selected together with a layer.
#[test]
fn unmeasured_drags_have_no_start_targets() {
    let mut masked = document(&ALL, true);
    select(&mut masked, &["Rgt"]);
    masked.run("layer.layerMask.revealAll", json!({})).unwrap();
    group(&mut masked, &ALL.map(|(name, _)| name), "G");
    let mut zoomed = grouped(true);
    zoomed.ui.views[0].zoom = 0.5;
    zoomed.ui.views[0].clear_pending();
    let mut mixed = document(&ALL, true);
    group(&mut mixed, &["Rgt", "Bot"], "G");
    select(&mut mixed, &["G", "Top", "Lft"]);
    for (case, mut app) in [("mask", masked), ("zoom", zoomed), ("mixed", mixed)] {
        assert_eq!(drag(&mut app, [218, 86], TOP).1[1], 86, "{case}");
    }
}
