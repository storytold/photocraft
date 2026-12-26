//! #18097: the Background Eraser is refused, so the canvas shows the not-allowed cursor, on a layer mask and on the
//! composite of a 32-bit document, as the reference application shows. A vector mask, which the issue left unmeasured,
//! keeps the tip.

use serde_json::json;

use super::tests::{blocked, pixel_layer};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A layer mask revealing everything, on the active layer, targeted.
fn layer_mask(app: &mut PhotocraftApp) {
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
}

/// Done when 1 and 2: a layer mask (enabled or disabled, of a pixel layer or a group) blocks the
/// cursor, the layer's own pixels do not.
#[test]
fn a_layer_mask_blocks_the_background_eraser_cursor() {
    let mut app = pixel_layer();
    assert!(!blocked(&mut app, Tool::BackgroundEraser), "the pixel layer");
    layer_mask(&mut app);
    assert!(blocked(&mut app, Tool::BackgroundEraser), "the targeted mask");
    app.run("layer.layerMask.enabled", json!({"enabled": false})).unwrap();
    assert!(blocked(&mut app, Tool::BackgroundEraser), "a disabled mask is targeted too");
    app.run("layer.layerMask.enabled", json!({"enabled": true})).unwrap();
    app.ui.mask_target = false;
    assert!(!blocked(&mut app, Tool::BackgroundEraser), "the layer's own pixels");

    // A group's mask, targeted from the Layers panel.
    app.run("layer.new.group", json!({})).unwrap();
    layer_mask(&mut app);
    assert!(blocked(&mut app, Tool::BackgroundEraser), "a group mask");
}

/// Done when 1 and 2: the composite of a 32-bit document blocks the cursor, an 8- or 16-bit one
/// does not.
#[test]
fn a_thirty_two_bit_composite_blocks_the_background_eraser_cursor() {
    let mut app = pixel_layer();
    assert!(!blocked(&mut app, Tool::BackgroundEraser), "8 bits");
    for (depth, refused) in [("bits16", false), ("bits32", true)] {
        app.run(&format!("image.mode.{depth}"), json!({})).unwrap();
        assert_eq!(blocked(&mut app, Tool::BackgroundEraser), refused, "{depth}");
    }
}

/// Done when 3: a vector mask, which the issue left unmeasured, keeps today's cursor. Quick Mask and
/// an adjustment layer's mask were measured later and block it (#19627,
/// `colour_tool_channel_target_cursor_tests`).
#[test]
fn the_unmeasured_targets_keep_the_tip_cursor() {
    let mut app = pixel_layer();
    app.run("layer.vectorMask.add", json!({})).unwrap();
    assert!(app.ui.vector_mask_target, "the new vector mask is the target");
    assert!(!blocked(&mut app, Tool::BackgroundEraser), "a vector mask");
}
