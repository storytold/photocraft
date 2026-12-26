use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn warp_text_check_tracks_the_active_layer_and_clears_with_none() {
    const WARP: &str = "type.warpText";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert_eq!(super::checked(&app, WARP), Some(false));
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("type.create", json!({"text": "Arc", "size": 12})).unwrap();
    let text = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(super::checked(&app, WARP), Some(false));

    app.run(WARP, json!({"style": "arc", "bend": 50})).unwrap();
    assert_eq!(super::checked(&app, WARP), Some(true));
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(super::checked(&app, WARP), Some(false));

    app.run("layer.select", json!({"layer": text.0})).unwrap();
    assert_eq!(super::checked(&app, WARP), Some(true));
    app.run(WARP, json!({"style": "none"})).unwrap();
    assert_eq!(super::checked(&app, WARP), Some(false));
}
