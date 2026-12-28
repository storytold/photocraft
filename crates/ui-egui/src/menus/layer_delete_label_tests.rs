//! Layer › Delete's first entry names what it deletes: Layer, Layers or Group (#30493).

use serde_json::{Value, json};

use super::*;

/// The entry's (label, enabled) as the menu bar and `ui.menu.list` show it.
fn entry(app: &PhotocraftApp) -> (String, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == "layer.delete").expect("Layer › Delete");
    (row.label, row.enabled)
}

#[test]
fn the_delete_entry_follows_the_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    assert_eq!(entry(&app), ("Layer".into(), false), "the lone Background cannot be deleted (#30492)");
    let mut new = |id: &str| app.run(id, json!({})).unwrap()["layer"].clone();
    let layer: Value = new("layer.new.layer");
    let first = new("layer.new.group");
    app.run("layer.select", json!({"layer": layer})).unwrap();
    let second = app.run("layer.new.group", json!({})).unwrap()["layer"].clone();
    for (selected, label) in [(vec![&layer], "Layer"), (vec![&first], "Group"), (vec![&first, &second], "Layers"), (vec![&layer, &first], "Layers")] {
        app.run("layer.select", json!({"layers": selected})).unwrap();
        assert_eq!(entry(&app), (label.into(), true), "{selected:?}");
    }
    app.run("select.deselectLayers", json!({})).unwrap();
    assert_eq!(entry(&app), ("Layers".into(), false), "no layer selected");
}
