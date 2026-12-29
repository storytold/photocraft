//! #18181: the Smart Object filter's first button lists smart objects linked in a library. PhotoCraft has no library
//! links, so alone it lists nothing among local links, embedded smart objects and other layers, and beside other buttons
//! it adds nothing to their union.

use craft::layers::ui::filter::{FilterBy, SmartKind};
use photocraft_engine::Session;
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

/// A document with a pixel layer, an embedded and a locally linked smart object over its Background.
fn app() -> (tempfile::TempDir, Box<PhotocraftApp>) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("local.png");
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#ff0000"})).unwrap();
    s.execute("file.saveACopy", json!({"path": file.to_string_lossy(), "layers": false})).unwrap();
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    for (command, name) in [("file.placeEmbedded", "Embedded"), ("file.placeLinked", "Local")] {
        s.execute(command, json!({"path": file.to_string_lossy()})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": layer.0, "name": name})).unwrap();
    }
    s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    (directory, PhotocraftApp::new(s, crate::Services::default()))
}

fn smart(app: &mut PhotocraftApp, kinds: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = kinds.to_vec());
    listed_app(app)
}

#[test]
fn the_library_button_alone_lists_nothing_and_adds_nothing_to_the_others() {
    let (_directory, mut app) = app();
    assert!(smart(&mut app, &[SmartKind::Library]).is_empty(), "no layer is linked in a library");
    assert!(app.ui.layer_filter.active(), "the library button alone still filters");
    for other in [SmartKind::Linked, SmartKind::Embedded, SmartKind::Missing] {
        let alone = smart(&mut app, &[other]);
        assert_eq!(smart(&mut app, &[SmartKind::Library, other]), alone, "the library button adds nothing to {other:?}");
    }
    assert_eq!(smart(&mut app, &[SmartKind::Library, SmartKind::Linked, SmartKind::Embedded]), ["Local", "Embedded"]);
}
