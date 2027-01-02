//! #31956: a shape dropped from the Shapes panel keeps its aspect ratio and its box covers 250 000 px², whatever the
//! document's size; dropped on a shape layer it covers the area of that layer's box. It is centred on the drop point.

use craft::keymap::Mods;
use serde_json::{Value, json};

use super::{Act, PresetEvent, PresetKey, SHAPES, canvas_drop_rect, panel_act, shape_drop_size};
use crate::PhotocraftApp;

/// An app with a `w` x `h` document shown at 100 % with its centre at the centre of the view.
fn app(w: u32, h: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": w, "height": h})).unwrap();
    app.sync_views();
    app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    crate::canvas::testing::frame(&mut app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [w as f32 / 2.0, h as f32 / 2.0]);
    view.clear_pending();
    crate::canvas::testing::frame(&mut app);
    app
}

/// The `rect` the panel sends for a drop of `key` at the centre of the canvas, and the document point it landed on.
fn dropped_rect(app: &PhotocraftApp, key: &str) -> ([f64; 4], [f64; 2]) {
    let at = canvas_drop_rect(app).center();
    let point = crate::canvas::document_display::doc_point_at(app, at).expect("the drop is on the canvas");
    let Some(Act::Run(command, params)) = panel_act(app, SHAPES, &PresetEvent::drop_at(PresetKey::Item(key.into()), at, Mods::default())) else {
        panic!("a drop runs a command")
    };
    assert_eq!(command, "shape.presets.place");
    let rect = params["rect"].as_array().expect("a drop has a rect").iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    ([rect[0], rect[1], rect[2], rect[3]], [point.x, point.y])
}

/// The width over height of the outline of the library shape `name`.
fn ratio_of(app: &PhotocraftApp, name: &str) -> f64 {
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let shape = groups.iter().flat_map(|g| &g.items).find(|s| s.name == name).expect("a library shape");
    let (x0, y0, x1, y1) = shape.path.control_bounds().unwrap();
    (x1 - x0) / (y1 - y0)
}

fn assert_box(rect: [f64; 4], centre: [f64; 2], ratio: f64, area: f64) {
    assert!((rect[2] * rect[3] - area).abs() <= area * 1e-6, "area {} of {rect:?}", rect[2] * rect[3]);
    assert!((rect[2] / rect[3] - ratio).abs() <= ratio * 1e-6, "ratio of {rect:?}, want {ratio}");
    assert!((rect[0] + rect[2] / 2.0 - centre[0]).abs() < 1e-6 && (rect[1] + rect[3] / 2.0 - centre[1]).abs() < 1e-6, "{rect:?} is not centred on {centre:?}");
}

#[test]
fn a_dropped_shape_covers_250000_px_in_documents_of_any_size() {
    for name in ["Star", "Heart", "Check Mark"] {
        for (w, h) in [(64, 48), (600, 400), (4000, 3000)] {
            let app = app(w, h);
            let (rect, centre) = dropped_rect(&app, name);
            assert_box(rect, centre, ratio_of(&app, name), 250_000.0);
        }
    }
}

#[test]
fn a_shape_dropped_on_a_shape_layer_covers_the_area_of_its_box() {
    let mut app = app(600, 400);
    let square: Value = json!({"subpaths": [{"closed": true, "knots": [[200, 100], [400, 100], [400, 300], [200, 300]]}]});
    app.run("shape.create", json!({"kind": "path", "path": square, "name": "Box", "fill": "#ff0000"})).unwrap();
    let (rect, centre) = dropped_rect(&app, "Heart");
    assert_box(rect, centre, ratio_of(&app, "Heart"), 40_000.0);
}

#[test]
fn a_shape_dropped_on_a_locked_shape_layer_covers_the_area_of_its_box() {
    let mut app = app(600, 400);
    let square: Value = json!({"subpaths": [{"closed": true, "knots": [[200, 100], [400, 100], [400, 300], [200, 300]]}]});
    app.run("shape.create", json!({"kind": "path", "path": square, "name": "Box", "fill": "#ff0000"})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let (rect, centre) = dropped_rect(&app, "Heart");
    assert_box(rect, centre, ratio_of(&app, "Heart"), 40_000.0);
}

#[test]
fn a_drop_beside_the_shape_layer_uses_the_default_area() {
    let mut app = app(600, 400);
    let square: Value = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [60, 10], [60, 60], [10, 60]]}]});
    app.run("shape.create", json!({"kind": "path", "path": square, "name": "Box", "fill": "#ff0000"})).unwrap();
    let (rect, centre) = dropped_rect(&app, "Heart");
    assert_box(rect, centre, ratio_of(&app, "Heart"), 250_000.0);
}

#[test]
fn placing_a_shape_without_a_drop_has_no_rect() {
    let app = app(600, 400);
    let Some(Act::Run(_, params)) = panel_act(&app, SHAPES, &PresetEvent::activate(PresetKey::Item("Heart".into()), Mods::default())) else {
        panic!("a click places")
    };
    assert!(params.get("rect").is_none());
}

/// A target area too small for the shape's aspect ratio (a side under 1 px, which the command refuses) keeps the ratio:
/// the box grows until its shorter side is 1 px, instead of turning into a square the shape is fitted into.
#[test]
fn a_box_too_small_for_the_ratio_keeps_it_with_a_shorter_side_of_1_px() {
    let app = app(600, 400);
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let name = groups
        .iter()
        .flat_map(|g| &g.items)
        .map(|s| s.name.clone())
        .max_by(|a, b| ratio_of(&app, a).ln().abs().total_cmp(&ratio_of(&app, b).ln().abs()))
        .unwrap();
    let ratio = ratio_of(&app, &name);
    assert!((ratio - 1.0).abs() > 0.05, "{name}: {ratio}");
    let (w, h) = shape_drop_size(&app, &name, 1.0).expect("a box");
    assert!((w / h - ratio).abs() <= ratio * 1e-6, "{name}: {w} x {h}, want the ratio {ratio}");
    assert!((w.min(h) - 1.0).abs() < 1e-9, "{name}: {w} x {h}");
}
