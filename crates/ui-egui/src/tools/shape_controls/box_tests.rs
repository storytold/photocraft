//! #11107: the box round several selected shape layers (Path Selection and the shape tools), its handles scaling
//! them, measured against the reference application: two rectangles 100,98–403,301 and 420,318–723,451 scaled by
//! dragging the bottom-right handle by (−100, −60). Every test drives whole canvas passes.

use egui::Modifiers;
use photocraft_doc::LayerContent;
use serde_json::json;

use super::box_scale;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// A 1000 × 700 document with the two measured rectangles, both selected, fitted on the screen.
fn app_with_two_shapes(tool: Tool) -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 98, 303, 203], "fill": "#e02020"})).unwrap();
    let a = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [420, 318, 303, 133], "fill": "#2050e0"})).unwrap();
    let b = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    app.run("layer.select", json!({"layer": b.0, "mode": "toggle"})).unwrap();
    app.ui.tool = tool;
    app.run("view.fitOnScreen", json!({})).unwrap();
    testing::frame(&mut app);
    (app, a.0, b.0)
}

fn bounds(app: &PhotocraftApp, id: u64) -> (f64, f64, f64, f64) {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("a shape layer") };
    sh.path.control_bounds().unwrap()
}

fn near(got: (f64, f64, f64, f64), want: [f64; 4]) {
    let got = [got.0, got.1, got.2, got.3];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.0), "{got:?} vs {want:?}");
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().cloned()
}

/// A press at `from`, two moves and a release at `to`, as a mouse does it.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press_and_drag(app, from, to);
    testing::release(app, to, NONE);
}

/// A press at `from` and two moves to `to`, the button still down.
fn press_and_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    testing::press(app, from, NONE);
    testing::move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], NONE);
    testing::move_to(app, to, NONE);
}

/// The bottom-right corner handle, pressed 3 px outside the corner: the corner radius widget of a sharp corner sits
/// inside it, so the press reaches the handle only.
const CORNER: [f64; 2] = [726.0, 454.0];
/// The press `CORNER` drags to: the measured (−100, −60) move.
const CORNER_TO: [f64; 2] = [626.0, 394.0];

#[test]
fn one_shapes_corner_follows_the_pointer_and_shift_keeps_its_proportions() {
    // #33299: the measured drags of a 400,300-600,400 ellipse's bottom-right corner.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "ellipse", "rect": [400, 300, 200, 100]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("view.actualPixels", json!({})).unwrap();
    // The last drag goes past the opposite corner.
    for (tool, to, mods, want) in [
        (Tool::EllipseShape, [700.0, 420.0], NONE, [400.0, 300.0, 700.0, 420.0]),
        (Tool::PathSelection, [700.0, 420.0], Modifiers::SHIFT, [400.0, 300.0, 688.0, 444.0]),
        (Tool::EllipseShape, [380.0, 280.0], NONE, [380.0, 280.0, 400.0, 300.0]),
    ] {
        app.ui.tool = tool;
        testing::frame(&mut app);
        testing::press(&mut app, [600.0, 400.0], mods);
        testing::move_to(&mut app, [(600.0 + to[0]) / 2.0, (400.0 + to[1]) / 2.0], mods);
        testing::move_to(&mut app, to, mods);
        testing::release(&mut app, to, mods);
        near(bounds(&app, id), want);
        assert_eq!(last_step(&app).as_deref(), Some("Transform Path"));
        app.run("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn an_edge_handle_scales_one_way_and_undo_restores_both_shapes() {
    let (mut app, a, b) = app_with_two_shapes(Tool::PathSelection);
    // The right edge's middle, dragged 100 px left: x scales about the left edge (100), y not at all.
    drag(&mut app, [723.0, 274.5], [623.0, 274.5]);
    let s = 523.0 / 623.0;
    near(bounds(&app, a), [100.0, 98.0, 100.0 + 303.0 * s, 301.0]);
    near(bounds(&app, b), [100.0 + 320.0 * s, 318.0, 100.0 + 623.0 * s, 451.0]);
    app.run("edit.undo", json!({})).unwrap();
    near(bounds(&app, a), [100.0, 98.0, 403.0, 301.0]);
    near(bounds(&app, b), [420.0, 318.0, 723.0, 451.0]);
}

#[test]
fn box_scale_gives_the_scale_and_the_fixed_point_and_nothing_for_a_click() {
    let r = [100.0, 98.0, 723.0, 451.0];
    // A click or a drag back to the start moves nothing.
    assert_eq!(box_scale(r, r), None);
    // The right edge 100 left: one axis, about the left edge; the other axis keeps the box's centre.
    let (s, about) = box_scale(r, [100.0, 98.0, 623.0, 451.0]).unwrap();
    assert!((s[0] - 523.0 / 623.0).abs() < 1e-9 && s[1] == 1.0, "{s:?}");
    assert!((about[0] - 100.0).abs() < 1e-6 && (about[1] - 274.5).abs() < 1e-9, "{about:?}");
    // The top-left corner dragged in: both axes about the bottom-right corner.
    let (s, about) = box_scale(r, [200.0, 98.0 + 353.0 * 0.5, 723.0, 451.0]).unwrap();
    assert!((s[0] - 523.0 / 623.0).abs() < 1e-9 && (s[1] - 0.5).abs() < 1e-9, "{s:?}");
    assert!((about[0] - 723.0).abs() < 1e-6 && (about[1] - 451.0).abs() < 1e-6, "{about:?}");
    // A collapsed box reaches the lowest scale `path.transform` takes.
    let (s, _) = box_scale(r, [100.0, 98.0, 100.0, 451.0]).unwrap();
    assert_eq!(s[0], 0.01);
}

#[test]
fn a_corner_radius_widget_wins_over_the_box() {
    // One rectangle 40,40–160,120 with radii 20: its top-left widget sits inside the corner at (60, 60), not on the
    // box's handle at (40, 40). A press on the widget rounds the corners; a press on the handle scales.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 260})).unwrap();
    app.run("shape.create", json!({"kind": "roundedRect", "rect": [40, 40, 120, 80], "radii": 20})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.ui.tool = Tool::Rectangle;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    let steps = past(&app);
    drag(&mut app, [60.0, 60.0], [70.0, 70.0]);
    assert_eq!(past(&app), steps + 1);
    assert_ne!(last_step(&app).as_deref(), Some("Transform Path"), "the widget rounded, the box did not scale");
    near(bounds(&app, id), [40.0, 40.0, 160.0, 120.0]);
    drag(&mut app, [37.0, 37.0], [17.0, 17.0]);
    assert_eq!(past(&app), steps + 2);
    assert_eq!(last_step(&app).as_deref(), Some("Transform Path"), "the handle scaled");
    let (x0, _, x1, _) = bounds(&app, id);
    assert!(x1 - x0 > 130.0, "{} wide", x1 - x0);
}

#[test]
fn the_box_goes_round_the_component_a_drag_added_and_scales_it_alone() {
    // #34018: the measured drags. A 200 x 100 ellipse, then a circle Shift-dragged into the same layer.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::EllipseShape;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    drag(&mut app, [400.0, 300.0], [600.0, 400.0]);
    let id = app.session.active().unwrap().active_layer.unwrap();
    testing::press(&mut app, [450.0, 480.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [500.0, 530.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [550.0, 580.0], Modifiers::SHIFT);
    testing::release(&mut app, [550.0, 580.0], Modifiers::SHIFT);
    let component = |app: &PhotocraftApp, i: usize| {
        let st = app.session.active().unwrap();
        let LayerContent::Shape(sh) = &st.doc.layer(id).unwrap().content else { panic!("a shape layer") };
        assert_eq!(sh.path.subpaths.len(), 2);
        photocraft_doc::Path { subpaths: vec![sh.path.subpaths[i].clone()], ..Default::default() }.control_bounds().unwrap()
    };
    near(component(&app, 1), [450.0, 480.0, 550.0, 580.0]);
    // The circle's top right corner handle: inside the box round both, where a press would draw a new shape.
    drag(&mut app, [550.0, 480.0], [580.0, 500.0]);
    near(component(&app, 0), [400.0, 300.0, 600.0, 400.0]);
    near(component(&app, 1), [450.0, 500.0, 580.0, 580.0]);
    assert_eq!(last_step(&app).as_deref(), Some("Transform Path"));
    // Another layer selected and this one again: the box is round both, and its bottom edge scales both.
    app.run("layer.new.layer", json!({})).unwrap();
    testing::frame(&mut app);
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    testing::frame(&mut app);
    drag(&mut app, [500.0, 580.0], [500.0, 440.0]);
    near(component(&app, 0), [400.0, 300.0, 600.0, 350.0]);
}

#[test]
fn a_level_line_without_weight_leaves_the_box_round_the_whole_shape() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "ellipse", "rect": [400, 300, 200, 100]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("shape.create", json!({"kind": "line", "from": [100, 500], "to": [300, 500], "weight": 0, "addTo": id, "op": "combine"})).unwrap();
    app.ui.added_component = super::AddedComponent::last_in(&app, id, 1);
    assert!(app.ui.added_component.is_some());
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::Line;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    // It has no height to scale, so the bottom edge is the whole layer's.
    drag(&mut app, [350.0, 500.0], [350.0, 450.0]);
    assert_eq!(last_step(&app).as_deref(), Some("Transform Path"));
    near(bounds(&app, id), [100.0, 300.0, 600.0, 450.0]);
}

/// An ellipse at 400,300 to 600,400 and a rectangle at 450,440 to 550,540 the Ellipse tool's drag is taken to have added.
fn app_with_added_component() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "ellipse", "rect": [400, 300, 200, 100]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("shape.create", json!({"kind": "rect", "rect": [450, 440, 100, 100], "addTo": id, "op": "combine"})).unwrap();
    app.ui.added_component = super::AddedComponent::last_in(&app, id, 1);
    assert!(app.ui.added_component.is_some());
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::EllipseShape;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    (app, id)
}

#[test]
fn a_lock_does_to_the_added_components_box_what_it_does_to_the_layers() {
    // Lock Position refuses the drag; Lock Image Pixels lets the box round the whole layer scale, not one component.
    for (lock, bottom, step) in [("position", 540.0, false), ("pixels", 420.0, true)] {
        let (mut app, id) = app_with_added_component();
        app.run("layer.setProps", json!({"layer": id, "locks": {lock: true}})).unwrap();
        testing::frame(&mut app);
        let steps = past(&app);
        // The bottom edge handle of both boxes.
        drag(&mut app, [500.0, 540.0], [500.0, 420.0]);
        near(bounds(&app, id), [400.0, 300.0, 600.0, bottom]);
        assert_eq!(past(&app), steps + usize::from(step), "{lock}");
    }
}

#[test]
fn a_component_that_takes_an_undone_ones_place_does_not_get_its_box() {
    let (mut app, id) = app_with_added_component();
    app.run("edit.undo", json!({})).unwrap();
    testing::frame(&mut app);
    app.run("shape.create", json!({"kind": "rect", "rect": [450, 440, 100, 100], "addTo": id, "op": "combine"})).unwrap();
    testing::frame(&mut app);
    // The box is round both, so its bottom edge moves the ellipse's bottom as well.
    drag(&mut app, [500.0, 540.0], [500.0, 420.0]);
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("a shape layer") };
    let ellipse = photocraft_doc::Path { subpaths: vec![sh.path.subpaths[0].clone()], ..Default::default() };
    near(ellipse.control_bounds().unwrap(), [400.0, 300.0, 600.0, 350.0]);
}

#[test]
fn hidden_paths_hide_the_box_and_its_handles_take_no_press() {
    // View › Extras off, or View › Show › Target Path off. The Rectangle tool draws where the box would scale.
    for (extras, target_path) in [(false, true), (true, false)] {
        let (mut app, a, b) = app_with_two_shapes(Tool::Rectangle);
        app.ui.view.extras = extras;
        app.ui.view.show.target_path = target_path;
        testing::frame(&mut app);
        drag(&mut app, CORNER, CORNER_TO);
        assert!(!app.session.active().unwrap().history.entries().iter().any(|e| e == "Transform Path"), "extras {extras}: no scale ran");
        near(bounds(&app, a), [100.0, 98.0, 403.0, 301.0]);
        near(bounds(&app, b), [420.0, 318.0, 723.0, 451.0]);
    }
}

#[test]
fn a_shape_tool_draws_over_the_handles_of_a_hidden_or_locked_shape() {
    // The box's bottom-right corner, a line's end, and the bottom-right radius widget of a rectangle with radii 20.
    for (tool, kind, from, command, params) in [
        (Tool::EllipseShape, "ellipse", [600.0, 400.0], "layer.hideLayers", json!({})),
        (Tool::EllipseShape, "ellipse", [600.0, 400.0], "layer.lockLayers", json!({"all": true})),
        (Tool::Line, "line", [600.0, 400.0], "layer.hideLayers", json!({})),
        (Tool::Line, "line", [600.0, 400.0], "layer.lockLayers", json!({"all": true})),
        (Tool::Rectangle, "roundedRect", [580.0, 380.0], "layer.hideLayers", json!({})),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        let shape = match tool {
            Tool::Line => json!({"kind": kind, "from": [400, 300], "to": [600, 400], "weight": 4}),
            _ => json!({"kind": kind, "rect": [400, 300, 200, 100], "radii": 20}),
        };
        app.run("shape.create", shape).unwrap();
        let old = app.session.active().unwrap().active_layer.unwrap();
        app.run(command, params).unwrap();
        app.ui.tool = tool;
        app.run("view.actualPixels", json!({})).unwrap();
        testing::frame(&mut app);
        let before = app.session.active().unwrap().doc.layer(old).unwrap().content.clone();
        drag(&mut app, from, [from[0] + 100.0, from[1] + 50.0]);
        let st = app.session.active().unwrap();
        let new = st.active_layer.unwrap();
        assert_ne!(new, old, "{kind}, {command}: a new layer");
        near(bounds(&app, new.0), [from[0], from[1], from[0] + 100.0, from[1] + 50.0]);
        assert!(st.doc.layer(old).unwrap().content == before, "{kind}, {command}: the old shape stays");
        assert!(!app.ui.status_error, "{kind}, {command}: {}", app.ui.status);
    }
}

/// Nothing scaled: both shapes as measured and no history step past `steps`.
fn assert_unscaled(app: &PhotocraftApp, a: u64, b: u64, steps: usize, why: &str) {
    near(bounds(app, a), [100.0, 98.0, 403.0, 301.0]);
    near(bounds(app, b), [420.0, 318.0, 723.0, 451.0]);
    assert_eq!(past(app), steps, "{why}: no history step");
}

#[test]
fn a_tool_change_cancels_a_handle_drag() {
    // Another tool, picked mid-drag, also one that shows the box too: the box's id salt carries the tool.
    for next in [Tool::Brush, Tool::PathSelection] {
        let (mut app, a, b) = app_with_two_shapes(Tool::Rectangle);
        let steps = past(&app);
        press_and_drag(&mut app, CORNER, CORNER_TO);
        app.ui.tool = next;
        testing::frame(&mut app);
        testing::release(&mut app, CORNER_TO, NONE);
        assert_unscaled(&app, a, b, steps, &format!("{next:?}"));
    }
}

#[test]
fn a_document_switch_or_an_undo_cancels_a_handle_drag() {
    let (mut app, a, b) = app_with_two_shapes(Tool::PathSelection);
    let steps = past(&app);
    press_and_drag(&mut app, CORNER, CORNER_TO);
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    testing::frame(&mut app);
    let other = past(&app);
    testing::release(&mut app, CORNER_TO, NONE);
    assert_eq!(past(&app), other, "nothing lands in the other document");
    assert!(app.session.set_active(0));
    assert_unscaled(&app, a, b, steps, "document switch");

    // An edit under the drag (Undo here): the release applies nothing to the changed shapes.
    let (mut app, ..) = app_with_two_shapes(Tool::PathSelection);
    press_and_drag(&mut app, CORNER, CORNER_TO);
    app.run("edit.undo", json!({})).unwrap();
    testing::frame(&mut app);
    let steps = past(&app);
    testing::release(&mut app, CORNER_TO, NONE);
    assert_eq!(past(&app), steps, "undo");
}

/// With background jobs on, as in the desktop app, `edit.transform` lands after `run` returns. The scale is still one
/// step named "Transform Path", and the step before it (the second shape's "New Shape Layer") keeps its name.
#[test]
fn with_background_jobs_the_scale_step_is_named_and_the_one_before_is_kept() {
    let (mut app, a, b) = app_with_two_shapes(Tool::Rectangle);
    app.background_jobs = true;
    let before: Vec<String> = app.session.active().unwrap().history.entries().to_vec();
    drag(&mut app, CORNER, CORNER_TO);
    let ctx = app.ctx().clone();
    for _ in 0..2000 {
        crate::jobs_ui::tick(&mut app, &ctx);
        if !app.session.has_jobs() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.session.has_jobs(), "the transform job never landed");
    near(bounds(&app, a), [100.0, 98.0, 354.0, 268.0]);
    // The scale reached the second shape too; its exact bounds are the measured-drag test's concern.
    assert!(bounds(&app, b).2 < 700.0, "the second shape scaled with the first: {:?}", bounds(&app, b));
    let after: Vec<String> = app.session.active().unwrap().history.entries().to_vec();
    assert_eq!(after.len(), before.len() + 1, "one history step: {after:?}");
    assert_eq!(after[..before.len()], before[..], "the earlier steps keep their names");
    assert_eq!(after.last().map(String::as_str), Some("Transform Path"));
}

/// #11473 review: the pick under the side band skips a shape's outline test where the point is out of reach of it, and
/// still finds every shape it found before: an outline within the pick tolerance just past the shape's box, and a
/// fill's pixels past the path (an outside stroke).
#[test]
fn the_pick_still_finds_shapes_just_past_their_path_bounds() {
    use crate::vector_ui::pick_shape_at;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    // A stroke-only ellipse 200,200–400,300: picked by its outline alone.
    app.run("shape.create", json!({"kind": "ellipse", "rect": [200, 200, 200, 100], "fill": null, "stroke": {"width": 2}})).unwrap();
    let e = app.session.active().unwrap().active_layer.unwrap();
    // A filled rectangle 500,400–600,500 with a 20 px stroke outside its path.
    app.run("shape.create", json!({"kind": "rect", "rect": [500, 400, 100, 100], "fill": "#20a040", "stroke": {"width": 20, "align": "outside"}})).unwrap();
    let r = app.session.active().unwrap().active_layer.unwrap();
    let doc = &app.session.active().unwrap().doc;
    let pick = |p: [f64; 2], tol: f64| pick_shape_at(doc, p, tol);
    // Within the tolerance of the ellipse's extreme anchors, outside its box.
    assert_eq!(pick([405.5, 250.0], 6.0), Some(e));
    assert_eq!(pick([300.0, 194.5], 6.0), Some(e));
    assert_eq!(pick([406.5, 250.0], 6.0), None);
    assert_eq!(pick([300.0, 193.5], 6.0), None);
    // Within it of a curve, off the anchors: the ellipse's outline at 45°.
    let (cx, cy) = (300.0 + 100.0 * std::f64::consts::FRAC_1_SQRT_2, 250.0 + 50.0 * std::f64::consts::FRAC_1_SQRT_2);
    assert_eq!(pick([cx + 4.0, cy], 6.0), Some(e));
    // The stroke's pixels up to 20 px past the rectangle's path, far past the tolerance.
    assert_eq!(pick([612.0, 450.0], 1.0), Some(r));
    assert_eq!(pick([550.0, 381.5], 1.0), Some(r));
    assert_eq!(pick([625.0, 450.0], 1.0), None);
    assert_eq!(pick([550.0, 378.5], 1.0), None);
}

/// #33235: a drag of a live line's end handle only makes the line longer, along its own direction; the line stays live
/// with its weight, and only the arrowhead's length follows, so its handles take a second drag, here the start with Alt, which keeps the midpoint. Each drag is
/// one "Transform Path" step.
#[test]
fn a_line_end_drag_keeps_the_line_live_and_its_weight() {
    use photocraft_doc::vector::LiveShape;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [400, 300], "to": [600, 400], "weight": 20, "arrowEnd": true, "arrowWidth": 60, "arrowLength": 40}))
        .unwrap();
    app.ui.tool = Tool::Line;
    app.run("view.fitOnScreen", json!({})).unwrap();
    testing::frame(&mut app);
    let line = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
        let Some(LiveShape::ArrowLine { from, to, weight, width, length, .. }) = sh.live else { panic!("a live line, not {:?}", sh.live) };
        let grown = (to[0] - from[0]) / 200.0;
        assert!((weight - 20.0).abs() < 1e-6 && (width - 60.0).abs() < 1e-6 && (length - 40.0 * grown).abs() < 1e-6, "{weight} {width} {length}");
        assert!([from, to].iter().all(|p| ((p[0] - 400.0) - 2.0 * (p[1] - 300.0)).abs() < 1e-6), "the ends stay on the line: {from:?} {to:?}");
        [from[0], to[0]]
    };
    let steps = past(&app);
    drag(&mut app, [600.0, 400.0], [690.0, 460.0]);
    let first = line(&app);
    assert!((first[0] - 400.0).abs() < 1e-6 && (first[1] - 696.0).abs() < 3.0, "the end is square to the pointer: {first:?}");
    assert_eq!(last_step(&app).as_deref(), Some("Transform Path"));
    testing::press(&mut app, [400.0, 300.0], Modifiers::ALT);
    testing::move_to(&mut app, [430.0, 315.0], Modifiers::ALT);
    testing::move_to(&mut app, [460.0, 330.0], Modifiers::ALT);
    testing::release(&mut app, [460.0, 330.0], Modifiers::ALT);
    let second = line(&app);
    assert!((second[0] - 460.0).abs() < 3.0 && (second[0] + second[1] - first[0] - first[1]).abs() < 1e-6, "{second:?} after {first:?}");
    assert_eq!(past(&app), steps + 2);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(line(&app), first);
    // The first drag's step as an Action keeps it, played on another line, lengthens that one from its own start.
    let (command, params) = app.session.journal.iter().find(|(id, _)| id == "shape.edit").cloned().expect("the drag is journaled");
    app.run("shape.create", json!({"kind": "line", "from": [100, 100], "to": [100, 200], "weight": 4})).unwrap();
    app.run(&command, params).unwrap();
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    let Some(LiveShape::Line { from, to, .. }) = sh.live else { panic!("a live line, not {:?}", sh.live) };
    assert!(from == [100.0, 100.0] && to[0] == 100.0 && to[1] > 200.0, "{from:?} {to:?}");
}

/// #33981: a drag of a live line's side handle makes that line thicker, with and without an arrowhead, and draws no new
/// line over it. The opposite side stays, or with Alt the line itself. Each drag is one "Transform Path" step.
#[test]
fn a_line_side_drag_makes_the_line_thicker() {
    use photocraft_doc::vector::LiveShape;
    // To the right of the line, seen from its start.
    let n = [-1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt()];
    // The handle's side and distance from the axis, the modifier, and what a drag 30 px outward gives: the weight, how
    // far the line goes to its right, and the arrowhead's width.
    for (arrow, side, from_axis, mods, weight, moved, head) in [
        (true, 1.0, 30.0, NONE, 30.0, 15.0, Some(90.0)),
        (false, 1.0, 10.0, NONE, 50.0, 15.0, None),
        (false, -1.0, 10.0, NONE, 50.0, -15.0, None),
        (false, 1.0, 10.0, Modifiers::ALT, 80.0, 0.0, None),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        let mut line = json!({"kind": "line", "from": [400, 300], "to": [600, 400], "weight": 20});
        if arrow {
            line["arrowEnd"] = json!(true);
            line["arrowWidth"] = json!(60);
            line["arrowLength"] = json!(40);
        }
        app.run("shape.create", line).unwrap();
        app.ui.tool = Tool::Line;
        app.run("view.fitOnScreen", json!({})).unwrap();
        testing::frame(&mut app);
        let layers = app.session.active().unwrap().doc.layers.len();
        let steps = past(&app);
        let at = |by: f64| [500.0 + n[0] * side * by, 350.0 + n[1] * side * by];
        testing::press(&mut app, at(from_axis), mods);
        testing::move_to(&mut app, at(from_axis + 15.0), mods);
        testing::move_to(&mut app, at(from_axis + 30.0), mods);
        testing::release(&mut app, at(from_axis + 30.0), mods);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layers.len(), layers, "no new line");
        let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
        let (from, to, got, got_head) = match sh.live {
            Some(LiveShape::Line { from, to, weight }) => (from, to, weight, None),
            Some(LiveShape::ArrowLine { from, to, weight, width, length, .. }) => {
                assert_eq!(length, 40.0, "only the width follows");
                (from, to, weight, Some(width))
            }
            _ => panic!("a live line, not {:?}", sh.live),
        };
        assert!((got - weight).abs() < 1.0, "weight {got}, expected about {weight}");
        assert!(got_head.is_some() == head.is_some() && (got_head.unwrap_or(0.0) - head.unwrap_or(0.0)).abs() < 1.5, "{got_head:?} vs {head:?}");
        for (got, was) in [(from, [400.0, 300.0]), (to, [600.0, 400.0])] {
            let off = (got[0] - was[0] - n[0] * moved).hypot(got[1] - was[1] - n[1] * moved);
            assert!(off < 1.0, "{got:?} from {was:?}, expected {moved} to the right");
        }
        assert_eq!((past(&app), last_step(&app).as_deref()), (steps + 1, Some("Transform Path")));
    }
}

/// #33981: with Snap on, a small drag of a level line's side is not pulled back to where that side was, while another
/// layer's edge catches it.
#[test]
fn a_small_line_side_drag_does_not_snap_to_the_line_itself() {
    use photocraft_doc::vector::LiveShape;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 260, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#5a5a5a"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [200, 200], "to": [500, 200], "weight": 40})).unwrap();
    app.ui.tool = Tool::Line;
    app.ui.extras.snap = true;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    // The upper side stays at 180, so the weight says where the lower one went.
    for (from, to, side, reach) in [(220.0, 224.0, 224.0, 1.5), (224.0, 256.0, 260.0, 0.01)] {
        drag(&mut app, [350.0, from], [350.0, to]);
        let st = app.session.active().unwrap();
        let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
        let Some(LiveShape::Line { weight, .. }) = sh.live else { panic!("a live line, not {:?}", sh.live) };
        assert!((180.0 + weight - side).abs() < reach, "the side went to {}, expected {side}", 180.0 + weight);
    }
}

/// #34025: the rounding a file leaves is allowed per axis, so a long thin ellipse with one anchor moved along its
/// short side by less than the long side's allowance (1 px at 10000 px) has no box, and the same ellipse as it was does.
#[test]
fn the_work_path_ellipse_tolerance_follows_each_axis() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.ui.tool = Tool::EllipseShape;
    app.ui.tool_options.shape_mode = craft::draw::ui::VectorMode::Path;
    let ellipse = super::shapes::ellipse(0.0, 0.0, 10000.0, 100.0);
    let knots = &ellipse.subpaths[0].knots;
    let right = (0..knots.len()).max_by(|a, b| knots[*a].anchor.x.total_cmp(&knots[*b].anchor.x)).unwrap();
    // The work path with the right-most anchor moved `dy` along the short side, its handles where they were.
    let set = |app: &mut PhotocraftApp, dy: f64| {
        let knots: Vec<_> = knots
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let lift = if i == right { dy } else { 0.0 };
                json!({"anchor": [k.anchor.x, k.anchor.y + lift], "in": [k.in_ctrl.x, k.in_ctrl.y], "out": [k.out_ctrl.x, k.out_ctrl.y]})
            })
            .collect();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    };
    set(&mut app, 0.0);
    assert!(super::work_ellipse(&app).is_some(), "the ellipse as drawn has a box");
    set(&mut app, 0.9);
    assert!(super::work_ellipse(&app).is_none(), "an anchor moved 0.9 along the short side is an edited ellipse");
}

/// #34025: the measured drags with the Ellipse tool in Path mode. The box goes round the ellipse drawn last.
#[test]
fn the_ellipse_just_drawn_on_the_work_path_has_a_box() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::EllipseShape;
    app.ui.tool_options.shape_mode = craft::draw::ui::VectorMode::Path;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    let components = |app: &PhotocraftApp| -> Vec<(f64, f64, f64, f64)> {
        let path = app.session.active().unwrap().doc.work_path.clone().unwrap();
        path.subpaths.iter().map(|sub| photocraft_doc::Path::new(vec![sub.clone()]).control_bounds().unwrap()).collect()
    };
    drag(&mut app, [400.0, 300.0], [600.0, 400.0]);
    testing::frame(&mut app);
    let steps = past(&app);
    drag(&mut app, [600.0, 400.0], [700.0, 420.0]);
    let got = components(&app);
    assert_eq!(got.len(), 1, "the corner resized the ellipse");
    near(got[0], [400.0, 300.0, 700.0, 420.0]);
    assert_eq!((past(&app), last_step(&app).as_deref()), (steps + 1, Some("Transform Path")));
    // The box is there again after an Undo and after a resize.
    app.run("edit.undo", json!({})).unwrap();
    testing::frame(&mut app);
    drag(&mut app, [600.0, 400.0], [650.0, 440.0]);
    testing::frame(&mut app);
    drag(&mut app, [650.0, 440.0], [700.0, 420.0]);
    assert_eq!(components(&app).len(), 1);
    near(components(&app)[0], [400.0, 300.0, 700.0, 420.0]);
    // Off the handles a drag still adds a component, and the box goes to that one.
    drag(&mut app, [100.0, 100.0], [200.0, 200.0]);
    testing::frame(&mut app);
    drag(&mut app, [200.0, 200.0], [250.0, 220.0]);
    let got = components(&app);
    assert_eq!(got.len(), 2);
    near(got[0], [400.0, 300.0, 700.0, 420.0]);
    near(got[1], [100.0, 100.0, 250.0, 220.0]);
}
