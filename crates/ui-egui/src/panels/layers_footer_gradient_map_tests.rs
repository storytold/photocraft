//! #25658: the Layers panel footer's Gradient Map entry follows the command's enabled state, so it is greyed with the
//! command's reason in the documents the command refuses, and the other adjustment entries stay enabled.

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

use crate::PhotocraftApp;

const GRADIENT_MAP: &str = "layer.newAdjustmentLayer.gradientMap";

fn app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": depth})).unwrap();
    app
}

/// Why the footer's Gradient Map entry is greyed, `None` while it is enabled. The Posterize entry stays enabled.
fn refusal(app: &PhotocraftApp) -> Option<String> {
    let tree = super::layers_tree::PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    let menu = tree.footer().adjustment_menu;
    let entry = |id: &str| menu.iter().find(|e| e.value().is_some_and(|v| v.as_str() == id)).unwrap();
    assert!(entry("layer.newAdjustmentLayer.posterize").is_enabled());
    let gradient_map = entry(GRADIENT_MAP);
    let why = gradient_map.why_disabled().map(|why| why.as_str().to_string());
    assert_eq!(gradient_map.is_enabled(), why.is_none(), "a greyed entry says why");
    why
}

#[test]
fn the_gradient_map_entry_is_greyed_with_the_commands_reason() {
    assert_eq!(refusal(&app(8)), None);
    assert_eq!(refusal(&app(32)).as_deref(), Some("not available in 32-bit RGB documents"));
    let mut indexed = app(8);
    indexed.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_eq!(refusal(&indexed).as_deref(), Some("not available in Indexed Color mode"));
}
