//! #27816: with other layers in the document, the tab names the selected Background, "(Background, RGB/8)".

use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn the_selected_background_is_named_only_among_other_layers() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "name": "oracle", "depth": 8})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "a Background alone is not named");

    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, RGB/8)");

    app.run("layer.select", json!({"layer": background.0})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Background, RGB/8)");

    // With a channel targeted the title keeps the mode alone.
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
}
