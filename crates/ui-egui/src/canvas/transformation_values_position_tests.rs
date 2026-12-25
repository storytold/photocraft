//! #18999: Preferences › Tools › Show Transformation Values picks the corner of the pointer the value readouts sit at,
//! or Never. Measured in the reference application with a Move tool drag of +47, +25 px at 100 %: the box's near edges
//! sit about 16 px from the pointer's hot spot, across and up or down (±2 px).

use egui::{Pos2, Rect, Shape, vec2};
use photocraft_engine::prefs::{Tools, TransformationValues};
use serde_json::json;

use crate::canvas::testing;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A 400 × 300 document at 100 % in a large window, with a red square on a layer of its own and the Move tool.
fn app_with_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    testing::window(&mut app, vec2(1400.0, 1000.0));
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [200.0, 150.0]);
    view.clear_pending();
    testing::shown(&mut app);
    app
}

/// Drags the layer by +47, +25 px with the Move tool and, with the button still down, returns the painted readout box
/// (the smallest shape holding both of its values) and the pointer's screen point.
fn readout_during_drag(app: &mut PhotocraftApp) -> (Option<Rect>, Pos2) {
    let (from, to) = ([150.0, 150.0], [197.0, 175.0]);
    testing::press(app, from, egui::Modifiers::NONE);
    for step in 1..=4 {
        let t = f64::from(step) / 4.0;
        if step == 4 {
            app.canvas_tools.frames.as_mut().expect("the press ran frames").record_paint();
        }
        testing::move_to(app, [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t], egui::Modifiers::NONE);
    }
    let at = testing::to_screen(app, to);
    let frames = app.canvas_tools.frames.as_mut().expect("the drag ran frames");
    let values: Vec<Rect> = frames.texts().iter().filter(|run| run.text == "47 px" || run.text == "25 px").map(|run| run.rect).collect();
    let mut paint = frames.take_paint().expect("the frame was recorded");
    paint.textures_delta.clear();
    testing::release(app, to, egui::Modifiers::NONE);
    if values.len() < 2 {
        return (None, at);
    }
    let holds = |rect: Rect| values.iter().all(|value| rect.contains_rect(*value));
    fn flatten(shape: &Shape, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| flatten(&clipped.shape, out)),
            Shape::Text(_) => {}
            shape => out.push(shape.visual_bounding_rect()),
        }
    }
    let mut rects = Vec::new();
    paint.shapes.iter().for_each(|clipped| flatten(&clipped.shape, &mut rects));
    let boxed = rects.into_iter().filter(|rect| holds(*rect) && rect.width() < 200.0 && rect.height() < 120.0).min_by(|a, b| a.area().total_cmp(&b.area()));
    (boxed, at)
}

fn set(app: &mut PhotocraftApp, value: serde_json::Value) {
    app.run("prefs.set", json!({"values": {"tools.showTransformationValues": value}})).unwrap();
}

/// `got` within 2 px of the measured `want`.
fn near(got: f32, want: f32) -> bool {
    (got - want).abs() <= 2.0
}

/// The box's two edges nearest the pointer, from the pointer.
type Edges = fn(Rect, Pos2) -> [f32; 2];

#[test]
fn the_chosen_corner_puts_the_move_readout_where_the_reference_application_measured_it() {
    // (value, edge across from the pointer, edge up or down from it): the box's near edges, as measured.
    // One case per corner: each has its own arm in the app's mapping, so swapping two of them must fail. The unset
    // default is left out: it selects the same corner as topRight.
    let cases: [(&str, Edges, [f32; 2]); 4] = [
        ("topRight", |r, at| [r.left() - at.x, r.bottom() - at.y], [17.0, -16.0]),
        ("topLeft", |r, at| [r.right() - at.x, r.bottom() - at.y], [-15.0, -16.0]),
        ("bottomLeft", |r, at| [r.right() - at.x, r.top() - at.y], [-15.0, 17.0]),
        ("bottomRight", |r, at| [r.left() - at.x, r.top() - at.y], [17.0, 17.0]),
    ];
    for (value, edges, want) in cases {
        let mut app = app_with_layer();
        set(&mut app, json!(value));
        let (boxed, at) = readout_during_drag(&mut app);
        let boxed = boxed.unwrap_or_else(|| panic!("{value}: the readout box paints"));
        let got = edges(boxed, at);
        assert!(near(got[0], want[0]) && near(got[1], want[1]), "{value}: box {boxed:?} from {at:?} is {got:?}, measured {want:?}");
    }
}

#[test]
fn never_shows_no_readout_and_the_move_still_lands() {
    let mut app = app_with_layer();
    set(&mut app, json!("never"));
    let (boxed, _) = readout_during_drag(&mut app);
    assert!(boxed.is_none(), "Never paints no readout");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move"), "the drag still moved the layer, as one Move step");
}

#[test]
fn on_and_off_from_before_the_corners_read_as_top_right_and_never() {
    for (old, now) in [(true, TransformationValues::TopRight), (false, TransformationValues::Never)] {
        let tools: Tools = serde_json::from_value(json!({"showTransformationValues": old})).expect("an old file loads");
        assert_eq!(tools.show_transformation_values, now, "a file holding {old}");
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        set(&mut app, json!(old));
        assert_eq!(app.session.prefs().tools.show_transformation_values, now, "prefs.set with {old}");
    }
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert!(app.run("prefs.set", json!({"values": {"tools.showTransformationValues": "middle"}})).is_err(), "only the five values");
}
