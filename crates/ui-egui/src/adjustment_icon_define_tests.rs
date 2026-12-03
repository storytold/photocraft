//! #18822: clicking a masked adjustment layer's own icon thumbnail makes Edit › Define Brush Preset… and Define
//! Pattern… available, as the reference application's "RGB" tab target does; its mask thumbnail greys them again.
//! Painting still goes to the mask (#4298).

use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_events::run_actions;

const COMMANDS: [&str; 3] = ["edit.defineBrushPreset", "brush.defineFromSelection", "edit.definePattern"];

fn click_thumbnail(app: &mut PhotocraftApp, mask: bool) {
    let ctx = app.ctx().clone();
    run_actions(app, &ctx, vec![("ui.maskTarget".into(), json!(mask))]);
}

fn disabled(app: &PhotocraftApp) -> Vec<bool> {
    COMMANDS.iter().map(|c| app.session.disabled_reason(c).is_some()).collect()
}

#[test]
fn the_adjustment_icon_thumbnail_enables_define_brush_and_pattern() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "#ffffff"}))?;
    app.run("layer.newAdjustmentLayer.invert", json!({}))?;
    assert_eq!(disabled(&app), [true; 3], "the new adjustment layer's mask is the target");

    click_thumbnail(&mut app, false);
    assert_eq!(disabled(&app), [false; 3], "its own icon is the target");
    assert!(app.layer_mask_targeted(), "painting and filling still edit the mask");
    app.run("edit.definePattern", json!({"name": "Icon"}))?;

    click_thumbnail(&mut app, true);
    assert_eq!(disabled(&app), [true; 3], "its mask is the target again");
    Ok(())
}
