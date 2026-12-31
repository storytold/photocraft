//! #30559: with several layers selected, the Layers panel row menu offers Create or Release Clipping Mask as the Layer
//! menu and its key do (`clip_key_releases`), not by the clicked row alone.

use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::LayerRowKey;
use photocraft_doc::LayerId;
use serde_json::json;

use super::{PhotoLayers, row_menu};
use crate::PhotocraftApp;

/// Base, A and B from the bottom over a white Background, with A and B selected (B active) and `clipped` clipped.
fn app(clipped: &[&str]) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let [_, a, b] = ["Base", "A", "B"].map(|name| {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    for (name, id) in [("A", a), ("B", b)] {
        if clipped.contains(&name) {
            app.run("layer.createClippingMask", json!({"layer": id.0})).unwrap();
        }
    }
    app.run("layer.select", json!({"layer": a.0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    (app, b)
}

/// The clipping entry of B's row menu with the selection.
fn clip_entry(app: &PhotocraftApp, b: LayerId) -> Vec<String> {
    let mut target = MenuTarget::new(Some(LayerRowKey::Layer(b)));
    target.on_selection = true;
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    row_menu(app, &tree, &target).iter().filter_map(|e| e.value().cloned()).filter(|id| id.ends_with("ClippingMask")).collect()
}

#[test]
fn a_selection_with_an_unclipped_layer_offers_create_as_the_layer_menu_does() {
    let (app, b) = app(&["B"]);
    assert!(!crate::shortcut_dispatch::clip_key_releases(&app), "premise: the key would create");
    assert_eq!(clip_entry(&app, b), ["layer.createClippingMask"]);
}

#[test]
fn a_selection_clipped_throughout_offers_release() {
    let (app, b) = app(&["A", "B"]);
    assert!(crate::shortcut_dispatch::clip_key_releases(&app), "premise: the key would release");
    assert_eq!(clip_entry(&app, b), ["layer.releaseClippingMask"]);
}
