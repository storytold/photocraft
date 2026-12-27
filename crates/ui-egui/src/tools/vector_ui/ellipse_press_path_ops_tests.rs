//! #13227: Ellipse press modifiers choose component operations; live geometry follows drag modifiers.
//! Each such gesture is one undo step named "Ellipse Tool", the tool's own step (#26360); a plain drag that joins
//! through the options bar is "Add Shape".
//! The unmeasured presses are `rectangle_press_path_ops_tests`'s, for every shape.

use craft::draw::ui::VectorMode;
use egui::Modifiers;
use photocraft_doc::{
    LayerContent, ShapeLayer,
    vector::{PathOp, Subpath},
};
use serde_json::json;

use crate::{
    PhotocraftApp,
    canvas::{ToolEvent, tool_event},
    state::Tool,
};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [400.0, 300.0];
    app.ui.views[0].clear_pending();
    // The shape's contextual task bar (#29033) would take presses meant for the canvas.
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::EllipseShape;
    drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(active(&app).0, "Ellipse 1");
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

fn active(app: &PhotocraftApp) -> (String, ShapeLayer) {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("active layer is not a shape") };
    (layer.name.clone(), shape.clone())
}

fn counts(app: &PhotocraftApp) -> (usize, usize) {
    let state = app.session.active().unwrap();
    (state.doc.layer_count(), state.history.past_len())
}

fn bounds(sub: &Subpath) -> [f64; 4] {
    sub.knots.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, k| {
        [b[0].min(k.anchor.x), b[1].min(k.anchor.y), b[2].max(k.anchor.x), b[3].max(k.anchor.y)]
    })
}

fn assert_box(got: [f64; 4], expected: [f64; 4]) {
    assert!(got.into_iter().zip(expected).all(|(g, e)| (g - e).abs() < 0.01), "{got:?} != {expected:?}");
}

/// Over the options bar's Exclude, which the next plain press uses again. ⌥ is let go during its drag: the press
/// chooses the operation, the modifiers held later the geometry.
#[test]
fn the_press_modifiers_add_to_the_active_ellipse_for_one_drag() {
    let (shift, alt) = (Modifiers::SHIFT, Modifiers::ALT);
    let mut app = app();
    app.ui.tool_options.shape_path_op = "exclude".into();
    let foreground = app.session.tools.foreground;
    let layers = counts(&app).0;
    let label = |app: &PhotocraftApp| app.session.active().unwrap().history.undo_label().map(str::to_owned);
    for (mods, later, from, to, want) in [
        (shift, shift, [450.0, 100.0], [550.0, 180.0], [450.0, 100.0, 530.0, 180.0]),
        (alt, Modifiers::NONE, [450.0, 250.0], [550.0, 330.0], [450.0, 250.0, 550.0, 330.0]),
        // Starts inside the ellipse just added, clear of its box's handles (#34018): a press on one resizes it.
        (shift | alt, shift | alt, [480.0, 270.0], [580.0, 350.0], [400.0, 190.0, 560.0, 350.0]),
    ] {
        let history = counts(&app).1;
        drag(&mut app, from, to, mods, later);
        assert_eq!(counts(&app), (layers, history + 1), "{mods:?}: one step and no new layer");
        assert_box(bounds(active(&app).1.path.subpaths.last().unwrap()), want);
        assert_eq!(label(&app).as_deref(), Some("Ellipse Tool"), "the tool's own step, not Add Shape (#26360)");
    }
    assert_eq!(app.session.tools.foreground, foreground, "Alt must not sample the foreground with a shape active");
    for (op, x) in [("exclude", 450.0), ("combine", 100.0), ("intersect", 250.0)] {
        app.ui.tool_options.shape_path_op = op.into();
        drag(&mut app, [x, 450.0], [x + 100.0, 550.0], Modifiers::NONE, Modifiers::NONE);
        assert_eq!(label(&app).as_deref(), Some("Add Shape"), "{op}");
    }
    let ops: Vec<PathOp> = active(&app).1.path.subpaths.iter().map(|s| s.op).collect();
    let from_the_presses = [PathOp::Combine, PathOp::Combine, PathOp::Subtract, PathOp::Intersect];
    let from_the_options_bar = [PathOp::Exclude, PathOp::Combine, PathOp::Intersect];
    assert_eq!(ops, [&from_the_presses[..], &from_the_options_bar[..]].concat());
}

/// #33970: Shift joins neither a hidden nor a fully locked layer; the Ellipse and Line tools, which
/// take separate press paths, make a new layer above it.
#[test]
fn shift_press_over_a_locked_or_hidden_shape_makes_a_new_layer() {
    for (tool, name) in [(Tool::EllipseShape, "Ellipse 2"), (Tool::Line, "Line 1")] {
        for (command, params) in [("layer.lockLayers", json!({"all": true})), ("layer.hideLayers", json!({}))] {
            let mut app = app();
            app.run(command, params).unwrap();
            app.ui.tool = tool;
            let target = app.session.active().unwrap().active_layer.unwrap();
            let (layers, history) = counts(&app);
            drag(&mut app, [450.0, 100.0], [550.0, 200.0], Modifiers::SHIFT, Modifiers::SHIFT);
            assert_eq!(counts(&app), (layers + 1, history + 1), "{name} {command}");
            assert_eq!(active(&app).0, name);
            let state = app.session.active().unwrap();
            let LayerContent::Shape(old) = &state.doc.layer(target).unwrap().content else { panic!("shape layer") };
            assert_eq!(old.path.subpaths.len(), 1, "{name}: {command} leaves the old layer as it was");
            let new = state.active_layer.unwrap();
            assert!(state.doc.layer(new).unwrap().visible, "{name} {command}");
            assert_eq!(state.doc.path_of(new).unwrap()[0], state.doc.path_of(target).unwrap()[0] + 1, "just above the old layer");
        }
    }
}

#[test]
fn late_modifiers_keep_new_layer_and_live_shape_constraints() {
    let (rest, expected) = (Modifiers::SHIFT, [450.0, 250.0, 530.0, 330.0]);
    let mut app = app();
    let before = active(&app).1.path;
    let (layers, history) = counts(&app);
    drag(&mut app, [450.0, 250.0], [550.0, 330.0], Modifiers::NONE, rest);
    assert_eq!(counts(&app), (layers + 1, history + 1));
    let (name, shape) = active(&app);
    assert_eq!(name, "Ellipse 2");
    assert_eq!(shape.path.subpaths.len(), 1);
    assert!(shape.live.is_some(), "a new ellipse retains its live geometry");
    assert_box(bounds(&shape.path.subpaths[0]), expected);
    let state = app.session.active().unwrap();
    let original = state.doc.layers.iter().find(|layer| layer.name == "Ellipse 1").unwrap();
    let LayerContent::Shape(original) = &original.content else { panic!("original shape") };
    assert_eq!(original.path, before);
}

/// #33961: in Path mode Shift or Alt at the press picks the Work Path component's operation.
#[test]
fn path_mode_presses_choose_the_work_path_operation() {
    for tool in [Tool::EllipseShape, Tool::Line] {
        let mut app = app();
        app.ui.tool = tool;
        app.ui.tool_options.shape_mode = VectorMode::Path;
        // The first component combines whatever the press asks for; modifiers held only later do not count.
        // Each drag starts on its own spot: a press on a handle of the Ellipse tool's box resizes the last one (#34025).
        for (from, press, rest) in [
            ([200.0, 180.0], Modifiers::ALT, Modifiers::ALT),
            ([450.0, 180.0], Modifiers::ALT, Modifiers::NONE),
            ([200.0, 450.0], Modifiers::SHIFT, Modifiers::ALT),
            ([450.0, 450.0], Modifiers::NONE, Modifiers::SHIFT),
        ] {
            drag(&mut app, from, [from[0] + 80.0, from[1] + 80.0], press, rest);
        }
        let path = app.session.active().unwrap().doc.work_path.clone().unwrap();
        let ops: Vec<PathOp> = path.subpaths.iter().map(|sub| sub.op).collect();
        assert_eq!(ops, [PathOp::Combine, PathOp::Subtract, PathOp::Combine, PathOp::Exclude], "{tool:?}");
    }
}
