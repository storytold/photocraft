//! #17360: a group cannot apply a layer mask, so Apply Layer Mask is greyed on its mask
//! thumbnail's menu; pixel layers keep it live and adjustment layers keep it greyed.

use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::contract::Entry;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::{PhotoLayers, row_menu};

const APPLY: &str = "layer.layerMask.apply";

/// The menu a right-click on `id`'s layer mask thumbnail builds for the panel.
fn mask_menu(app: &PhotocraftApp, id: LayerId) -> Vec<Entry<String>> {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    let mut target = MenuTarget::new(Some(LayerRowKey::Layer(id)));
    target.part = Some(LayerPart::LayerMask);
    row_menu(app, &tree, &target)
}

fn enabled_of(menu: &[Entry<String>], value: &str) -> bool {
    menu.iter().find(|e| e.value().is_some_and(|v| v == value)).is_some_and(|e| e.is_enabled())
}

/// A 60 x 40 document with a pixel layer, a group and an adjustment layer, each with a layer mask.
fn masked_layers() -> (Box<PhotocraftApp>, LayerId, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    let created = |app: &mut PhotocraftApp| app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({"name": "Pix"})).unwrap();
    let pixel = created(&mut app);
    app.run("layer.new.group", json!({"name": "G"})).unwrap();
    let group = created(&mut app);
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let adjust = created(&mut app);
    for id in [pixel, group, adjust] {
        app.run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
    }
    (app, pixel, group, adjust)
}

/// The entry follows the clicked row's kind, not the active layer's: a group greys Apply Layer Mask, also with the pixel
/// layer active, and keeps Disable and Delete live, as the reference does.
#[test]
fn apply_layer_mask_is_live_on_a_pixel_layers_mask_and_greyed_on_a_groups_and_an_adjustments() {
    let (mut app, pixel, group, adjust) = masked_layers();
    for (case, active, clicked, live) in
        [("pixel", pixel, pixel, true), ("adjustment", adjust, adjust, false), ("group", group, group, false), ("group, pixel active", pixel, group, false)]
    {
        app.run("layer.select", json!({"layer": active.0, "mode": "replace"})).unwrap();
        let menu = mask_menu(&app, clicked);
        assert!(menu.iter().any(|e| e.value().is_some_and(|v| v == APPLY)), "{case}: listed");
        assert_eq!(enabled_of(&menu, APPLY), live, "{case}: {menu:?}");
        assert!(enabled_of(&menu, "layer.layerMask.delete") && enabled_of(&menu, "layer.layerMask.enabled"), "{case}: Delete and Disable stay live");
    }
}
