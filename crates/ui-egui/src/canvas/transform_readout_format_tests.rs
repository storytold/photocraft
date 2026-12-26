//! Free Transform's readout beside the pointer (#28336): whole pixels for a scale and a move, arrows for a move's two
//! directions, the angle alone for a turn. The box keeps its fractions, and other ruler units their decimals.

use egui::{Modifiers, vec2};
use serde_json::json;

use crate::canvas::testing;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// Free Transform on a layer square at 100..200 on both axes, shown at 100 %, with the rulers in `unit`.
fn transforming(unit: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region();
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.panels.context_task_bar = false;
    testing::window(&mut app, vec2(1400.0, 1000.0));
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [200.0, 150.0]);
    view.clear_pending();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    testing::shown(&mut app);
    app
}

/// Drags from `from` to `to` and returns the texts painted with the button still down.
fn texts_during_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> Vec<String> {
    testing::press(app, from, Modifiers::NONE);
    testing::move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::NONE);
    testing::move_to(app, to, Modifiers::NONE);
    app.canvas_tools.frames.as_ref().expect("the drag ran frames").texts().iter().map(|run| run.text.clone()).collect()
}

/// The value painted after `label` in the readout.
fn value<'a>(texts: &'a [String], label: &str) -> Option<&'a str> {
    texts.iter().position(|text| text == label).and_then(|at| texts.get(at + 1)).map(String::as_str)
}

#[test]
fn a_scale_reads_whole_pixels_and_leaves_the_box_unrounded() {
    let mut app = transforming("pixels");
    let texts = texts_during_drag(&mut app, [100.0, 100.0], [69.75, 69.75]);
    assert_eq!((value(&texts, "W:"), value(&texts, "H:")), (Some("130 px"), Some("130 px")), "{texts:?}");
    let corner = app.ui.transform.as_ref().expect("Free Transform is open").session.quad()[0];
    assert!((corner.x - 69.75).abs() < 0.1, "the box is not rounded: {corner:?}");
}

#[test]
fn a_move_reads_an_arrow_and_whole_pixels_along_each_axis() {
    let mut app = transforming("pixels");
    let texts = texts_during_drag(&mut app, [130.0, 130.0], [170.75, 106.75]);
    assert_eq!((value(&texts, "→"), value(&texts, "↑")), (Some("41 px"), Some("23 px")), "{texts:?}");
}

#[test]
fn a_turn_reads_the_angle_alone_with_one_decimal() {
    let mut app = transforming("pixels");
    let texts = texts_during_drag(&mut app, [230.0, 150.0], [228.0, 170.0]);
    let angle = app.ui.transform.as_ref().expect("Free Transform is open").session.state().angle();
    assert!(angle.abs() > 5.0, "the drag turned the box: {angle}");
    assert!(texts.contains(&format!("{angle:.1}°")), "{angle}: {texts:?}");
    assert!(!texts.iter().any(|text| text.starts_with("Angle")), "{texts:?}");
}

#[test]
fn other_ruler_units_keep_their_decimals() {
    let mut app = transforming("cm");
    let texts = texts_during_drag(&mut app, [130.0, 130.0], [170.0, 107.0]);
    // 40 px and 23 px at 72 ppi.
    assert_eq!((value(&texts, "→"), value(&texts, "↑")), (Some("1.41 cm"), Some("0.81 cm")), "{texts:?}");
}
