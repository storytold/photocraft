//! #27921: the document title says "[scaled]" while Pixel Aspect Ratio Correction stretches the view.

use serde_json::json;

use super::tab_title_at;
use crate::PhotocraftApp;

#[test]
fn the_title_says_scaled_only_while_correction_stretches_the_view() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "oracle"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut after = |id: &str, params| {
        crate::menus::invoke(&mut app, &ctx, id, params).unwrap();
        tab_title_at(&app, 0, 100.0)
    };
    let correction = "view.pixelAspectRatioCorrection";
    assert_eq!(after("view.pixelAspectRatio.anamorphic2To1", json!({})), "oracle @ 100% (RGB/8) [scaled]");
    assert_eq!(after(correction, json!({"on": false})), "oracle @ 100% (RGB/8)", "Correction off");
    assert_eq!(after(correction, json!({"on": true})), "oracle @ 100% (RGB/8) [scaled]", "and on again");
    assert_eq!(after("view.pixelAspectRatio.square", json!({})), "oracle @ 100% (RGB/8)", "square pixels");
}
