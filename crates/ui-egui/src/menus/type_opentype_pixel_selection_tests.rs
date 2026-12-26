use craft::menu::Node;
use serde_json::json;

use crate::PhotocraftApp;

/// Whether the Type › OpenType submenu, its rows and Type › Orientation are enabled.
fn availability(app: &PhotocraftApp) -> (bool, bool, bool) {
    let bar = crate::menus::fresh_bar(app);
    let menu = bar.menus.iter().find(|menu| menu.title == "Type").unwrap();
    let submenu = menu.children.iter().any(|node| matches!(node, Node::Submenu { label, enabled: true, .. } if label == "OpenType"));
    let rows = crate::menus::menu_rows(app);
    let any = |prefix: &str| rows.iter().any(|row| row.command.id.starts_with(prefix) && row.enabled);
    (submenu, any("type.openType."), any("type.orientation."))
}

/// A pixel layer selected beside a type layer greys Type › OpenType with all its rows, for the menu and its shortcuts;
/// Orientation stays, and a command that names the type layer still formats it (#32344).
#[test]
fn a_pixel_layer_selected_beside_a_type_layer_greys_opentype() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let text = app.run("type.create", json!({"x": 5, "y": 20, "text": "1/2", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let other = app.run("type.create", json!({"x": 5, "y": 35, "text": "3/4", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": text, "mode": "add"})).unwrap();
    assert_eq!(availability(&app), (true, true, true), "two type layers");

    app.run("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    app.run("layer.select", json!({"layer": text, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 3);
    assert_eq!(availability(&app), (false, false, true), "with the pixel layer");
    assert!(!crate::menus::can_run(&app, "type.openType.fractions"), "its shortcut is refused too");

    app.run("type.openType.fractions", json!({"layers": [text, other]})).unwrap();
    assert_eq!(crate::view_cmds::checked(&app, "type.openType.fractions"), Some(true), "the named layers are formatted");
}
