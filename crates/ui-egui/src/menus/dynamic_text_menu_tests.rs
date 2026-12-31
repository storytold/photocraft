//! Type › Convert to Dynamic Text checks the layout the selected type layer has, and greys the ones that are not drawn yet.

use serde_json::json;

use super::is_enabled;
use super::state::checked;
use crate::PhotocraftApp;

#[test]
fn the_type_menu_checks_the_layers_layout() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ids = ["block", "circle", "arch", "bow"].map(|n| format!("type.dynamicText.{n}"));
    let state = |app: &PhotocraftApp| (ids.each_ref().map(|id| checked(app, id) == Some(true)), ids.each_ref().map(|id| is_enabled(app, id)));
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    assert_eq!(state(&app), ([false; 4], [false; 4]));
    app.run("type.create", json!({"text": "Two words", "x": 40, "y": 60, "size": 24})).unwrap();
    assert_eq!(state(&app), ([false; 4], [true, false, false, false]));
    app.run("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(state(&app), ([true, false, false, false], [true, false, false, false]));
}
