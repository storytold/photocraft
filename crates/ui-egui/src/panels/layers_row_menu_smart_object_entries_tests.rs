//! An embedded smart object's row menu lists New Smart Object via Copy, Export Contents… and
//! Convert to Linked… in the measured order, and keeps Convert to Smart Object available (#18485).

use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::LayerRowKey;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{menu_position as at, row_menu_values as menu};

fn setup() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "SO"})).unwrap();
    app.session
        .edit("setup", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let id = LayerId(app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().expect("smart object id"));
    (app, id)
}

fn values(menu: &[Option<(String, bool)>]) -> Vec<Option<String>> {
    menu.iter().map(|e| e.as_ref().map(|(v, _)| v.clone())).collect()
}

#[test]
fn embedded_smart_object_row_lists_the_measured_entries() {
    let (app, id) = setup();
    let m = menu(&app, id);
    let convert = at(&m, "layer.smartObjects.convertToSmartObject");
    let via_copy = at(&m, "layer.smartObjects.newSmartObjectViaCopy");
    let relink = at(&m, "layer.smartObjects.relinkToFile");
    let replace = at(&m, "layer.smartObjects.replaceContents");
    let export = at(&m, "layer.smartObjects.exportContents");
    let to_linked = at(&m, "layer.smartObjects.convertToLinked");
    let to_layers = at(&m, "layer.smartObjects.convertToLayers");
    assert_eq!(via_copy, convert + 1, "New Smart Object via Copy follows Convert to Smart Object");
    assert!(relink < replace, "Relink to File… before Replace Contents… (#18908)");
    assert!(export > replace, "Export Contents… after Replace Contents…");
    assert!(to_linked < to_layers, "Convert to Linked… before Convert to Layers");
    assert_eq!(m[convert].as_ref().map(|(_, on)| *on), Some(true), "Convert to Smart Object stays live on a smart object");
}

#[test]
fn clear_smart_filters_from_the_layer_row_keeps_the_object_and_undo_restores_the_stack() {
    const CLEAR: &str = "layer.smartFilter.clearSmartFilters";
    let (mut app, id) = setup();
    let listed = |app: &PhotocraftApp| menu(app, id).into_iter().flatten().find(|(key, _)| key == CLEAR).map(|(_, enabled)| enabled);
    let count = |app: &PhotocraftApp| {
        let layer = app.session.active().unwrap().doc.layer(id).expect("the smart object stays");
        let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { panic!("the layer stays smart") };
        sm.smart_filters.len()
    };
    assert_eq!(listed(&app), None, "nothing to clear");
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app.run("filter.other.offset", json!({"horizontal": 2})).unwrap();
    assert_eq!(count(&app), 2);
    assert_eq!(listed(&app), Some(true));
    let doc = app.session.active().unwrap().doc.id;
    crate::smart_ui::pick(&mut app.smart_filter_picks, doc, (id.0, Some(0)));
    let ctx = app.ctx().clone();
    let pick = craft::layers::ui::panel::LayersEvent::menu(MenuTarget::new(Some(LayerRowKey::Layer(id))), CLEAR);
    crate::panels::layers_events::apply_layers_events(&mut app, &ctx, vec![pick]);
    assert_eq!(count(&app), 0);
    assert_eq!(listed(&app), None);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(count(&app), 2, "one Undo brings both filters back");
    assert!(crate::panels::listed_filter(&app).is_none(), "Delete must not follow an old filter index");
    app.run("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    assert_eq!(listed(&app), None, "Lock All keeps the stack");
}

#[test]
fn convert_to_smart_object_from_a_smart_object_row_nests_it() {
    let (mut app, id) = setup();
    let ctx = app.ctx().clone();
    let pick = craft::layers::ui::panel::LayersEvent::menu(MenuTarget::new(Some(LayerRowKey::Layer(id))), "layer.smartObjects.convertToSmartObject");
    crate::panels::layers_events::apply_layers_events(&mut app, &ctx, vec![pick]);
    let st = app.session.active().unwrap();
    assert!(st.doc.layer(id).is_none(), "the smart object moved into a new one");
    let outer = st.active_layer.expect("the new smart object is active");
    assert!(matches!(st.doc.layer(outer).unwrap().content, photocraft_doc::LayerContent::Smart(_)));
}

#[test]
fn a_pixel_layer_row_does_not_gain_the_smart_object_block() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    let id = app.session.active().and_then(|st| st.active_layer).unwrap();
    let ids = values(&menu(&app, id));
    assert!(!ids.iter().any(|v| v.as_deref() == Some("layer.smartObjects.newSmartObjectViaCopy")));
    assert!(!ids.iter().any(|v| v.as_deref() == Some("layer.smartObjects.exportContents")));
    assert!(!ids.iter().any(|v| v.as_deref() == Some("layer.smartObjects.convertToLinked")));
}
