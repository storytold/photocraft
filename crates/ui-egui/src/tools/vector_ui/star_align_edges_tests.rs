//! #16869: the Star tool's Align Edges checkbox (its bar: `triangle_align_edges_tests`). On (the
//! default) a star's box snaps to whole pixels; off it keeps the drag's fractional coordinates. In
//! Path and Pixels mode, where the checkbox is greyed, the box still snaps.

use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::VectorMode;
use craft::draw::ui::shape_drag::ShapeKind;
use craft::keymap::Mods;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{Tool, ToolOptions};

/// The box `[x, y, w, h]` of the drag every test draws, from a fractional press to a fractional
/// release, as dragged and snapped to whole pixels.
const FRACTIONAL: [f64; 4] = [10.3, 10.6, 30.4, 19.6];
const SNAPPED: [f64; 4] = [10.0, 11.0, 30.0, 20.0];

/// The live box of the star a Star drag over `FRACTIONAL` draws with the tool options `set` gives:
/// the exact fractions go to `finish_drag` as the framework tool hands them over.
fn star_box(set: impl FnOnce(&mut ToolOptions)) -> [f64; 4] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::Star;
    set(&mut app.ui.tool_options);
    let [x, y, w, h] = FRACTIONAL;
    let rect = craft::behavior::kurbo::Rect::new(x, y, x + w, y + h);
    super::finish_drag(&mut app, ShapeKind::Star, &ShapeGeometry::Polygon { rect, sides: 5, star_ratio: 0.5 }, Mods::default());
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap().0;
    let info = app.session.execute("shape.info", json!({"layer": id})).unwrap();
    assert_eq!(info["kind"].as_str(), Some("star"));
    serde_json::from_value(info["live"]["rect"].clone()).unwrap()
}

#[test]
fn on_by_default_a_star_snaps_and_off_it_keeps_the_drags_fractions() {
    assert!(ToolOptions::default().align_edges);
    assert_eq!(star_box(|_| {}), SNAPPED);
    let off = star_box(|o| o.align_edges = false);
    assert!(off.iter().zip(FRACTIONAL).all(|(g, w)| (g - w).abs() < 1e-9), "off: {off:?}, want {FRACTIONAL:?}");
}

#[test]
fn path_and_pixels_mode_keep_snapping_with_the_greyed_checkbox_off() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool_options.align_edges = false;
    for mode in [VectorMode::Path, VectorMode::Pixels] {
        app.ui.tool_options.shape_mode = mode;
        assert!(super::snaps_to_pixels(&app, ShapeKind::Star), "{mode:?}");
    }
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    assert!(!super::snaps_to_pixels(&app, ShapeKind::Star), "Shape mode with Align Edges off keeps fractions");
}
