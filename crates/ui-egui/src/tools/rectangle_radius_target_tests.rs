//! #13338: the Rectangle tool's options-bar Radius sets the next rectangle, not the active shape.
//! It shows the tool's own radius. The Path Selection / Direct Selection Radius still edits the
//! active shape.

use egui::Key;
use photocraft_doc::LiveShape;
use serde_json::json;

use super::testing::{Bar, bar, drag, enter, live, new_app, pick, shown, steps};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The bar of `tool` over a document with Rectangle 1, of radius 20, as the active layer.
fn bar_with(tool: Tool) -> Bar {
    let mut app = new_app(tool);
    app.run("shape.create", json!({"kind": "roundedRect", "rect": [10, 10, 80, 60], "radii": [20, 20, 20, 20], "fill": "#ff0000"})).unwrap();
    bar(app)
}

/// The active rectangle's first radius.
fn radius(app: &PhotocraftApp) -> f64 {
    let LiveShape::Rect { radii, .. } = live(app) else { panic!("a live rectangle") };
    radii[0]
}

#[test]
fn the_rectangle_tools_radius_is_the_next_rectangles_and_leaves_the_active_shape_alone() {
    let mut h = bar_with(Tool::Rectangle);
    assert_eq!(h.state().ui.tool_options.corner_radius, 0.0);
    assert_eq!(shown(&h, "Radius"), "0", "the tool's radius, not the shape's 20");
    let before = steps(h.state());
    enter(&mut h, "Radius", "5000", Key::Tab);
    assert_eq!(h.state().ui.tool_options.corner_radius, 5000.0);
    assert_eq!((radius(h.state()), steps(h.state())), (20.0, before), "Rectangle 1 keeps its radius, and no History state");

    let first = super::testing::active(h.state());
    drag(h.state_mut(), [100.0, 100.0], [180.0, 170.0]);
    assert_ne!(super::testing::active(h.state()), first, "a second rectangle was drawn");
    assert_eq!(radius(h.state()), 5000.0);
    h.state_mut().run("layer.select", json!({"layer": first.0})).unwrap();
    assert_eq!(radius(h.state()), 20.0, "Rectangle 1 keeps its radius");
}

#[test]
fn the_path_selection_radius_field_still_edits_the_active_shape() {
    let mut h = bar_with(Tool::PathSelection);
    for (tool, typed, want) in [(Tool::PathSelection, "30", 30.0), (Tool::DirectSelection, "35", 35.0)] {
        pick(&mut h, tool);
        let before = steps(h.state());
        enter(&mut h, "Radius", typed, Key::Tab);
        assert_eq!(radius(h.state()), want, "{tool:?}: the active shape takes it");
        assert_eq!(steps(h.state()), before + 1, "{tool:?}: one History state");
    }
}
