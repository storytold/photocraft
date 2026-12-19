//! #25658: the Layers panel footer's Gradient Map entry follows the command's enabled state, so it is greyed in the
//! documents the command refuses, and the other adjustment entries stay enabled.

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

use crate::PhotocraftApp;

const GRADIENT_MAP: &str = "layer.newAdjustmentLayer.gradientMap";

/// The footer's Gradient Map entry and the Invert entry, enabled or not, over a new document.
fn entries_enabled(mode: &str, depth: u32) -> (bool, bool) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": mode, "depth": depth})).unwrap();
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let footer = tree.footer();
    let enabled = |id: &str| footer.adjustment_menu.iter().find(|e| e.value().is_some_and(|v| v == id)).is_some_and(|e| e.is_enabled());
    assert_eq!(enabled(GRADIENT_MAP), app.session.is_enabled(GRADIENT_MAP), "{mode}@{depth}: the entry follows the command");
    (enabled(GRADIENT_MAP), enabled("layer.newAdjustmentLayer.invert"))
}

#[test]
fn the_gradient_map_entry_is_greyed_in_32_bit_rgb_only() {
    assert_eq!(entries_enabled("rgb", 8), (true, true));
    assert_eq!(entries_enabled("rgb", 32), (false, true));
}
