//! #30520: Layer › Layer Style greys Copy Layer Style, Create Layer and Global Light… with several layers selected.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const COPY: &str = "layer.layerStyle.copyLayerStyle";
const CREATE: &str = "layer.layerStyle.createLayer";
const LIGHT: &str = "layer.layerStyle.globalLight";
const PASTE: &str = "layer.layerStyle.pasteLayerStyle";
const CLEAR: &str = "layer.layerStyle.clear";
const HIDE: &str = "layer.layerStyle.hideAllEffects";

/// Two pixel layers above the Background, with a drop shadow each if `styled`, and a copied style.
fn app(styled: bool) -> (Box<PhotocraftApp>, [LayerId; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let mut add = |shadow: bool| {
        app.run("layer.new.layer", json!({})).unwrap();
        if shadow {
            app.run("layer.layerStyle.dropShadow", json!({"size": 4})).unwrap();
        }
        app.session.active().unwrap().active_layer.unwrap()
    };
    let source = add(true);
    let layers = [add(styled), add(styled)];
    app.run(COPY, json!({"layer": source.0})).unwrap();
    (app, layers)
}

/// The entries the Layer menu enables, in the order asked.
fn enabled(app: &PhotocraftApp, ids: &[&'static str]) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    ids.iter().copied().filter(|id| crate::menus::row(&rows, id).expect("in the Layer menu").enabled).collect()
}

fn select(app: &mut PhotocraftApp, first: LayerId, active: LayerId) {
    app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
}

#[test]
fn several_selected_layers_grey_copy_create_layer_and_global_light() {
    let (mut app, [a, b]) = app(true);
    for (first, active) in [(a, b), (b, a)] {
        select(&mut app, first, active);
        assert_eq!(enabled(&app, &[COPY, CREATE, LIGHT]), [""; 0], "two styled layers");
        assert_eq!(enabled(&app, &[PASTE, CLEAR, HIDE]), [PASTE, CLEAR, HIDE], "these stay");
    }
    // A named layer still works, also while it is one of several selected ones.
    app.run(COPY, json!({"layer": a.0})).unwrap();
    app.run(LIGHT, json!({"angle": 30})).unwrap();
    app.run("layer.select", json!({"layer": a.0, "mode": "replace"})).unwrap();
    assert_eq!(enabled(&app, &[COPY, CREATE, LIGHT]), [COPY, CREATE, LIGHT], "reduced to one layer");
}

#[test]
fn two_plain_layers_keep_paste_and_hide_all_effects() {
    let (mut app, [a, b]) = app(false);
    select(&mut app, a, b);
    assert_eq!(enabled(&app, &[COPY, PASTE, CLEAR, CREATE, HIDE, LIGHT]), [PASTE, HIDE]);
}
