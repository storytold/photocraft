//! Exercise Line path operations through the canvas input and rasterize the resulting path.

use egui::Modifiers;
use photocraft_doc::vector::{Path, PathOp};
use photocraft_doc::{LayerContent, LiveShape, ShapeLayer};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn setup() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 500, "height": 350, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Line;
    app.ui.tool_options.line_weight = 12.0;
    drag(&mut app, [100.0, 100.0], [400.0, 100.0], Modifiers::NONE, Modifiers::NONE);
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

fn active_shape(app: &PhotocraftApp) -> &ShapeLayer {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("a shape is selected") };
    shape
}

fn covered(path: &Path, x: i32, y: i32) -> bool {
    let pixel = Rect::from_xywh(x, y, 1, 1);
    photocraft_vector::fill_rasterizer(path, photocraft_vector::DEFAULT_TOLERANCE).render(pixel)[0] > 0.5
}

#[test]
fn press_modifiers_combine_subtract_or_intersect_as_one_line_tool_step() {
    let cases = [
        (Modifiers::SHIFT, Modifiers::NONE, PathOp::Combine, [true, true, true]),
        (Modifiers::ALT, Modifiers::ALT, PathOp::Subtract, [true, false, false]),
        (Modifiers::SHIFT | Modifiers::ALT, Modifiers::SHIFT, PathOp::Intersect, [false, true, false]),
    ];
    for (press, rest, op, coverage) in cases {
        let mut app = setup();
        let foreground = app.session.tools.foreground;
        let before = app.session.active().unwrap();
        let (target, layers, history) = (before.active_layer, before.doc.layers.len(), before.history.past_len());
        drag(&mut app, [300.0, 60.0], [300.0, 140.0], press, rest);

        let state = app.session.active().unwrap();
        assert_eq!(state.doc.layers.len(), layers, "{op:?} adds to the active layer");
        assert_eq!(state.active_layer, target);
        assert_eq!(state.history.past_len(), history + 1);
        assert_eq!(state.history.undo_label(), Some("Line Tool"));
        assert_eq!(app.session.tools.foreground, foreground, "Alt on a shape never switches to sampling");
        let path = &active_shape(&app).path;
        assert_eq!(path.subpaths.len(), 2);
        assert_eq!(path.subpaths[1].op, op);
        assert_eq!([(200, 100), (300, 100), (300, 125)].map(|(x, y)| covered(path, x, y)), coverage);
        // Inspect the new outline on its own so subtract and intersect cannot hide a centred line.
        assert!(path.subpaths[1].knots.iter().all(|k| k.anchor.y > 55.0), "the line starts at the press, including with Alt");
    }
}

#[test]
fn modifiers_held_only_during_a_line_drag_do_not_add_to_the_active_shape() {
    for rest in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        let mut app = setup();
        let before = app.session.active().unwrap();
        let (layers, history) = (before.doc.layers.len(), before.history.past_len());
        drag(&mut app, [200.0, 220.0], [350.0, 240.0], Modifiers::NONE, rest);
        let state = app.session.active().unwrap();
        assert_eq!(state.doc.layers.len(), layers + 1);
        assert_eq!(state.history.past_len(), history + 1);
        assert_eq!(state.history.undo_label(), Some("Line Tool"));
        let shape = active_shape(&app);
        assert_eq!(shape.path.subpaths.len(), 1);
        let Some(LiveShape::Line { from, to, .. } | LiveShape::ArrowLine { from, to, .. }) = &shape.live else { panic!("the new layer is a live Line") };
        assert_eq!((to[1] - from[1]).abs() < 1.0, rest.shift, "Shift still snaps the line while dragging");
    }
}

#[test]
fn shift_alt_press_keeps_the_overlap_with_an_arrow_line() {
    let mut app = setup();
    app.ui.tool_options.arrow_end = true;
    app.ui.tool_options.arrow_width = 24.0;
    app.ui.tool_options.arrow_length = 30.0;
    let history = app.session.active().unwrap().history.past_len();
    drag(&mut app, [300.0, 60.0], [300.0, 140.0], Modifiers::SHIFT | Modifiers::ALT, Modifiers::SHIFT);
    let state = app.session.active().unwrap();
    assert_eq!(state.history.past_len(), history + 1);
    assert_eq!(state.history.undo_label(), Some("Line Tool"));
    let path = &active_shape(&app).path;
    // The shaft crosses the old line, so that part stays; the rest of the layer goes.
    assert_eq!([(200, 100), (300, 100), (300, 125)].map(|(x, y)| covered(path, x, y)), [false, true, false]);
}

// The press shortcut must not append under a path-wide inversion, which would
// invert the operation itself. With New Layer selected, keep the existing
// separate-Line behavior for this target until inversion-aware editing is supported.
#[test]
fn press_modifiers_leave_an_inverted_shape_unchanged() {
    for press in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
        let mut app = setup();
        app.run(
            "shape.create",
            json!({
                "kind": "path",
                "path": {"inverted": true, "subpaths": [{
                    "closed": true,
                    "knots": [[60.0, 140.0], [160.0, 140.0], [160.0, 240.0], [60.0, 240.0]]
                }]}
            }),
        )
        .unwrap();
        let foreground = app.session.tools.foreground;
        let before = app.session.active().unwrap();
        let (target, layers, history) = (before.active_layer.unwrap(), before.doc.layers.len(), before.history.past_len());
        assert!(covered(&active_shape(&app).path, 225, 190));
        assert!(!covered(&active_shape(&app).path, 100, 190));

        drag(&mut app, [225.0, 190.0], [325.0, 190.0], press, press);

        let state = app.session.active().unwrap();
        let LayerContent::Shape(target_shape) = &state.doc.layer(target).unwrap().content else { panic!("the target stays a shape") };
        assert!(target_shape.path.inverted);
        assert_eq!(target_shape.path.subpaths.len(), 1, "{press:?} does not modify the target");
        assert!(covered(&target_shape.path, 225, 190));
        assert!(!covered(&target_shape.path, 100, 190));
        assert_ne!(state.active_layer, Some(target));
        assert_eq!(state.doc.layers.len(), layers + 1);
        assert_eq!(state.history.past_len(), history + 1);
        assert_eq!(state.history.undo_label(), Some("Line Tool"));
        assert_eq!(app.session.tools.foreground, foreground);
        assert!(covered(&active_shape(&app).path, 275, 190));
        assert!(!covered(&active_shape(&app).path, 275, 220));
    }
}
