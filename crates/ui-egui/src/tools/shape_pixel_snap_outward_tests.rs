use egui::Modifiers;
use serde_json::{Value, json};

use super::{host, shapes};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const START: [f64; 2] = [373.833, 266.5];
const END: [f64; 2] = [424.167, 288.833];

fn app(tool: Tool, snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("prefs.set", json!({"path": "tools.snapVectorToolsAndTransformsToPixelGrid", "value": snap})).unwrap();
    app.sync_views();
    testing::window(&mut app, egui::vec2(1800.0, 1200.0));
    app.ui.views[0].zoom = 3.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = tool;
    // Exercise the Tools preference independently of the per-tool Align Edges checkbox.
    app.ui.tool_options.align_edges = false;
    app
}

fn drag(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2], mods: Modifiers) -> Value {
    let steps = app.session.active().unwrap().history.past_len();
    testing::press(app, start, mods);
    testing::move_to(app, end, mods);
    let (kind, geometry) = host::shape_preview(app).expect("a box is being drawn");
    let preview = (!mods.shift).then(|| shapes::shape_preview(app, kind, geometry).unwrap().path);
    testing::release(app, end, mods);

    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    let id = st.active_layer.unwrap();
    let photocraft_doc::LayerContent::Shape(shape) = &st.doc.layer(id).unwrap().content else { panic!("the drag created a shape") };
    if let Some(preview) = preview {
        assert_eq!(shape.path, preview, "the preview matches the committed path");
    }
    app.run("shape.info", json!({"layer": id.0})).unwrap()["live"].clone()
}

#[test]
fn shape_boxes_snap_outward_in_either_drag_direction() {
    for tool in [Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star] {
        for (start, end) in [(START, END), (END, START)] {
            let live = drag(&mut app(tool, true), start, end, Modifiers::NONE);
            assert_eq!(live["rect"], json!([373.0, 266.0, 52.0, 23.0]), "{tool:?}: {start:?} to {end:?}");
        }
    }
}

#[test]
fn integral_edges_stay_put_and_switching_off_keeps_fractions() {
    let live = drag(&mut app(Tool::Rectangle, true), [373.0, 266.0], [425.0, 289.0], Modifiers::NONE);
    assert_eq!(live["rect"], json!([373.0, 266.0, 52.0, 23.0]));

    let live = drag(&mut app(Tool::Rectangle, false), START, END, Modifiers::NONE);
    let rect: [f64; 4] = serde_json::from_value(live["rect"].clone()).unwrap();
    for (got, expected) in rect.into_iter().zip([START[0], START[1], END[0] - START[0], END[1] - START[1]]) {
        assert!((got - expected).abs() < 0.001, "fractional edge: {got} vs {expected}");
    }
}

#[test]
fn fixed_size_and_shift_square_preserve_their_constraints() {
    let mut rectangle = app(Tool::Rectangle, true);
    rectangle.ui.tool_options.rect_constraint = "fixedSize".into();
    rectangle.ui.tool_options.rect_fixed_width = 40.0;
    rectangle.ui.tool_options.rect_fixed_height = 20.0;
    let live = drag(&mut rectangle, START, END, Modifiers::NONE);
    assert_eq!([&live["rect"][2], &live["rect"][3]], [&json!(40.0), &json!(20.0)]);

    let live = drag(&mut app(Tool::Rectangle, true), START, END, Modifiers::SHIFT);
    assert_eq!(live["rect"][2], live["rect"][3]);
}

#[test]
fn pen_and_line_still_snap_points_to_nearest() {
    let mut pen = app(Tool::Pen, true);
    let start = [373.833, 266.6];
    testing::click(&mut pen, start, Modifiers::NONE);
    let draft = &pen.ui.pen.as_ref().expect("a Pen draft").draft;
    assert_eq!(draft.knots[0].anchor, craft::behavior::kurbo::Point::new(374.0, 267.0));

    let live = drag(&mut app(Tool::Line, true), start, END, Modifiers::NONE);
    assert_eq!(live["from"], json!([374.0, 267.0]));
    assert_eq!(live["to"], json!([424.0, 289.0]));
}
