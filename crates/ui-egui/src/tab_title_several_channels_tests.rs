//! #28561: with several, but not all, colour channels targeted, the document tab names the first one in panel order,
//! followed by dots.

use serde_json::json;

use super::tab_title_at;
use crate::PhotocraftApp;

#[test]
fn several_targeted_colour_channels_name_the_first_with_dots() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "oracle", "mode": "lab"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    let mut title = |target| {
        app.run("channel.target", target).unwrap();
        tab_title_at(&app, 0, 100.0)
    };
    assert_eq!(title(json!({"channel": "b"})), "oracle @ 100% (Top, b/8)");
    assert_eq!(title(json!({"channel": "a", "extend": true})), "oracle @ 100% (Top, a/8...)", "panel order, not click order");
    assert_eq!(title(json!({"channel": "b", "extend": true})), "oracle @ 100% (Top, a/8)", "one channel left: no dots");
    assert_eq!(title(json!({"colors": [0, 1, 2]})), "oracle @ 100% (Top, Lab/8)", "every channel is the composite");
}
