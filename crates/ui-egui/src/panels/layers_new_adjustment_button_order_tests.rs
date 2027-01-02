//! The footer follows Layer > New Adjustment Layer, down to the group boundaries (#25585).

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

#[test]
fn the_layer_menu_groups_precede_the_fills() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let footer = tree.footer();
    let groups: Vec<_> = footer.adjustment_menu.iter().take_while(|e| !e.is_emphasized_separator()).map(|e| e.value().map_or("---", String::as_str)).collect();
    let menu: Vec<_> = crate::menu_catalog::CATALOG.iter().filter(|row| row.0 == ["Layer", "New Adjustment Layer"]).map(|row| row.3).collect();
    assert_eq!(groups, menu);
}
