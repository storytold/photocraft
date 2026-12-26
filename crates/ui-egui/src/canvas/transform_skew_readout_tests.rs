//! The readout at the pointer while Free Transform's box is skewed, distorted or dragged in perspective: one row with
//! the skew angle (#28335). The angles were measured in the reference application on a 500 x 300 layer.

use egui::{Modifiers, vec2};
use photocraft_engine::Session;
use serde_json::json;

use crate::canvas::testing;
use crate::{PhotocraftApp, Services};

/// A 1000 x 700 document at 100 % with a filled 500 x 300 layer at 200, 200 and the transform `command` open on it.
fn opened(command: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 200, "y": 200, "width": 500, "height": 300})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    testing::window(&mut app, vec2(1400.0, 1000.0));
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [500.0, 350.0]);
    view.clear_pending();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    testing::shown(&mut app);
    app
}

/// The rows the readout shows halfway and at the end of a drag from `from` by `by` with `held` down, the button still
/// pressed.
fn readouts(app: &mut PhotocraftApp, held: Modifiers, from: [f64; 2], by: [f64; 2]) -> [Vec<String>; 2] {
    testing::press(app, from, held);
    let shown = [0.5, 1.0].map(|t| {
        testing::move_to(app, [from[0] + by[0] * t, from[1] + by[1] * t], held);
        let frames = app.canvas_tools.frames.as_mut().expect("the drag ran frames");
        // The decimal mark is the system's.
        let texts = frames.texts().iter().map(|run| run.text.replace(',', ".")).collect::<Vec<_>>();
        texts.into_iter().filter(|text| text.ends_with('°') || text.ends_with(" px") || text.ends_with(':')).collect()
    });
    testing::release(app, [from[0] + by[0], from[1] + by[1]], held);
    shown
}

#[test]
fn a_drag_that_leans_the_box_shows_the_skew_angle_in_use() {
    const TOP: [f64; 2] = [450.0, 200.0];
    const RIGHT: [f64; 2] = [700.0, 350.0];
    const TOP_LEFT: [f64; 2] = [200.0, 200.0];
    let none = Modifiers::NONE;
    let cases = [
        ("edit.transform.skew", none, TOP, [63.0, 0.0], "-11.9°"),
        ("edit.freeTransform", Modifiers::COMMAND, TOP, [63.0, 20.0], "-12.7°"),
        // The V skew.
        ("edit.transform.skew", none, RIGHT, [0.0, 37.0], "4.2°"),
        ("edit.transform.distort", none, TOP_LEFT, [-63.0, -37.0], "14.3°"),
        ("edit.transform.perspective", none, TOP_LEFT, [63.0, 0.0], "11.9°"),
    ];
    for (command, held, from, by, want) in cases {
        let mut app = opened(command);
        let [halfway, end] = readouts(&mut app, held, from, by);
        assert_eq!(end, [want], "{command} from {from:?} by {by:?}");
        let angle = |rows: &[String]| rows[0].trim_end_matches('°').parse::<f64>().unwrap();
        assert_eq!(halfway.len(), 1, "{command}: {halfway:?}");
        let part = angle(&halfway) / angle(&end);
        assert!(part > 0.0 && part < 1.0, "{command}: live during the drag: {halfway:?} on the way to {end:?}");
    }
    let mut app = opened("edit.transform.distort");
    let inward = readouts(&mut app, none, TOP_LEFT, [63.0, 37.0]);
    assert_eq!(inward, [["0.0°"], ["0.0°"]], "a corner pulled inward");
}

#[test]
fn never_hides_the_skew_angle_and_a_scale_keeps_its_size() {
    let mut app = opened("edit.freeTransform");
    let sizes = readouts(&mut app, Modifiers::SHIFT, [700.0, 500.0], [60.0, 40.0]);
    for (rows, [w, h]) in sizes.iter().zip([[530.0, 320.0], [560.0, 340.0]]) {
        // Two labels and two lengths, and no angle.
        assert!(rows.len() == 4 && ["W:", "H:"].iter().all(|label| rows.iter().any(|text| text == label)), "a scale shows the size: {rows:?}");
        let shown: Vec<f64> = rows.iter().filter_map(|text| text.strip_suffix(" px")?.parse().ok()).collect();
        assert_eq!(shown, [w, h], "{rows:?}");
    }

    let mut app = opened("edit.transform.skew");
    app.run("prefs.set", json!({"values": {"tools.showTransformationValues": "never"}})).unwrap();
    let [halfway, end] = readouts(&mut app, Modifiers::NONE, [450.0, 200.0], [63.0, 0.0]);
    assert!(halfway.is_empty() && end.is_empty(), "Never shows nothing: {end:?}");
    // The drag did lean the box: shown again, the next one starts from its skew.
    app.run("prefs.set", json!({"values": {"tools.showTransformationValues": "topRight"}})).unwrap();
    let [_, end] = readouts(&mut app, Modifiers::NONE, [513.0, 200.0], [60.0, 0.0]);
    assert_eq!(end, ["-22.3°"], "the hidden drag's 63 pixels and 60 more");
}
