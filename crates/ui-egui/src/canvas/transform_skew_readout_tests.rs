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
        assert!(halfway.len() == 1 && halfway != end, "{command}: live during the drag: {halfway:?}");
    }
    let mut app = opened("edit.transform.distort");
    let inward = readouts(&mut app, none, TOP_LEFT, [63.0, 37.0]);
    assert_eq!(inward, [["0.0°"], ["0.0°"]], "a corner pulled inward");
}

#[test]
fn never_hides_the_skew_angle_and_a_scale_keeps_its_size() {
    let mut app = opened("edit.freeTransform");
    let [_, scale] = readouts(&mut app, Modifiers::NONE, [700.0, 500.0], [63.0, 37.0]);
    assert!(scale.iter().any(|text| text == "W:") && !scale.iter().any(|text| text.ends_with('°')), "a scale shows the size: {scale:?}");

    let mut app = opened("edit.transform.skew");
    app.run("prefs.set", json!({"values": {"tools.showTransformationValues": "never"}})).unwrap();
    let [halfway, end] = readouts(&mut app, Modifiers::NONE, [450.0, 200.0], [63.0, 0.0]);
    assert!(halfway.is_empty() && end.is_empty(), "Never shows nothing: {end:?}");
}
