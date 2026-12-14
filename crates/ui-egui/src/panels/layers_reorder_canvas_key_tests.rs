//! The memoized canvas follows the Layers drag's reorder preview (Preview on Canvas When Reordering).
use serde_json::json;

use super::preview_reorder;
use crate::PhotocraftApp;

/// Dropping above or below the same row previews different stacks while the hovered layer stays the same.
#[test]
fn the_drop_side_over_one_row_changes_the_canvas_version() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    for name in ["a", "b", "c"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    app.ui.layers_settings.options.preview_on_canvas_when_reordering = true;
    let layers = &app.session.active().unwrap().doc.layers;
    let id = |name: &str| layers.iter().find(|l| l.name == name).unwrap().id.0;
    let (moved, target) = (id("c"), id("a"));
    preview_reorder(&mut app, &egui::Context::default(), &json!({"layer": moved, "target": target, "position": "above"}));
    let above = crate::panels::region_versions::canvas(&app);
    preview_reorder(&mut app, &egui::Context::default(), &json!({"layer": moved, "target": target, "position": "below"}));
    assert_ne!(crate::panels::region_versions::canvas(&app), above);
}
