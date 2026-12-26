//! #32431: a warped type layer's row has a glyph of its own and tells a screen reader that the text is warped.

use craft::behavior::IconId;
use craft::layers::ui::tree::{LayerInfo, LayerTree};
use photocraft_doc::LayerContent;
use photocraft_doc::text::TextShape;
use serde_json::json;

use super::{PhotoLayers, is_warped_type};
use crate::PhotocraftApp;

#[test]
fn a_type_layers_row_shows_its_warp_until_it_is_removed_or_undone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("type.create", json!({"text": "Hi", "x": 2, "y": 12, "size": 10})).unwrap();
    let id = app.session.active().unwrap().active_layer().unwrap();
    let row = |app: &PhotocraftApp| -> LayerInfo { PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None).info(&id) };
    let plain = row(&app);

    app.run("type.warpText", json!({"style": "arc"})).unwrap();
    let warped = row(&app);
    crate::icons::register();
    assert_ne!(warped.icon, plain.icon, "a warped layer has its own glyph");
    assert_eq!(warped.icon, Some(IconId::new(crate::icons::TYPE_WARPED)));
    assert!(warped.icon.is_some_and(|icon| craft::ui::primitives::has_icon(&icon)), "and it is one the app has");
    assert!(warped.description.is_some_and(|said| said.contains("Warped text")));

    // With its font missing, the layer keeps the plain T beside the warning and still says that it is warped.
    let mut tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    tree.missing_fonts.insert(id);
    let missing = tree.info(&id);
    assert_eq!(missing.icon, plain.icon);
    assert!(missing.description.is_some_and(|said| said.contains("Warped text")));

    // On a path the stored warp is not drawn, so it does not count.
    let mut on_path = tree.layer(&id).unwrap().clone();
    assert!(is_warped_type(&on_path));
    let LayerContent::Text(text) = &mut on_path.content else { panic!("a type layer") };
    text.shape = TextShape::Path { path: Default::default(), start: 0.0, end: None, flip: false, lower_half: false };
    assert!(!is_warped_type(&on_path));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((row(&app).icon, row(&app).description), (plain.icon.clone(), plain.description.clone()), "undo brings the plain T back");

    app.run("type.warpText", json!({"style": "flag"})).unwrap();
    app.run("type.warpText", json!({"style": "none"})).unwrap();
    assert_eq!((row(&app).icon, row(&app).description), (plain.icon, plain.description), "so does the style None");

    // In a locked group the row says both.
    app.run("type.warpText", json!({"style": "arc"})).unwrap();
    app.run("layer.new.groupFromLayers", json!({"name": "Group 1"})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let said = row(&app).description.unwrap_or_default();
    assert!(said.contains("Locked by group") && said.contains("Warped text"), "{said}");
}
