//! The footer keeps the adjustment labels' ellipses except on Invert, and still creates a layer directly (#25891).

use craft::layers::ui::panel::{LayersEvent, LayersFooterAction};
use craft::layers::ui::tree::LayerTree;
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

#[test]
fn the_footer_uses_the_menu_labels_and_posterize_creates_a_layer_immediately() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let menu = tree.footer().adjustment_menu;
    for &(path, label, _, id) in crate::menu_catalog::CATALOG {
        if path == ["Layer", "New Adjustment Layer"] && id != "---" {
            let entry = menu.iter().find(|e| e.value().is_some_and(|v| v == id)).unwrap();
            assert_eq!(entry.label().as_str(), if id == "layer.newAdjustmentLayer.invert" { "Invert" } else { label }, "{id}");
        }
    }
    let id = menu.iter().find(|e| e.label().as_str() == "Posterize…").unwrap().value().unwrap().clone();
    let pick = LayersEvent::Footer(LayersFooterAction::Adjustment(id));
    super::layers_events::apply_layers_events(&mut app, &egui::Context::default(), vec![pick]);
    let st = app.session.active().unwrap();
    assert!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, LayerContent::Adjustment(Adjustment::Posterize { .. })));
    assert!(app.framework.dialogs.is_empty());
}
