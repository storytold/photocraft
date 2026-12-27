//! #10879: setting a Layers panel filter deselects the selected layers it hides, against the cases
//! measured in Photoshop. The panel's own filter row does the same in craft-layers; these set the
//! filter as the control channel's `ui.set {layerFilter}` does: through `patched` and `apply`.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// "Red" and "Deep Pixel" (pixel layers) and "Hello" (type) over the Background.
fn fixture() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Deep Pixel"})).unwrap();
    let text = s.execute("type.create", json!({"text": "Hello", "x": 4, "y": 20, "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": text, "name": "Hello"})).unwrap();
    PhotocraftApp::new(s, crate::Services::default())
}

fn id(app: &PhotocraftApp, name: &str) -> LayerId {
    app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap()
}

fn select(app: &mut PhotocraftApp, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        let layer = id(app, name).0;
        app.session.execute("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

/// The selected layers' names, bottom to top, and the active layer's.
fn selection(app: &PhotocraftApp) -> (Vec<String>, Option<String>) {
    let st = app.session.active().unwrap();
    let name = |id: LayerId| st.doc.layer(id).unwrap().name.clone();
    (st.selected_layers().iter().copied().map(name).collect(), st.active_layer.map(name))
}

/// The listed layers stay selected, one of them active; new criteria act again; turning the filter off does not bring the
/// selection back.
#[test]
fn setting_a_filter_deselects_the_layers_it_hides() {
    let mut app = fixture();
    select(&mut app, &["Red", "Hello", "Deep Pixel"]);
    let history = app.session.active().unwrap().history.entries().len();
    let steps: [(Value, &[&str]); 3] =
        [(json!({"kinds": ["type"]}), &["Hello"]), (json!({"by": "name", "name": "zzzz"}), &[]), (json!({"by": "kind", "kinds": []}), &[])];
    for (patch, listed) in steps {
        let filter = crate::layer_filter_ui::patched(&app.ui.layer_filter, &patch).unwrap();
        crate::layer_filter_ui::apply(&mut app, filter).unwrap();
        let want = (listed.iter().map(|name| name.to_string()).collect::<Vec<_>>(), listed.last().map(|name| name.to_string()));
        assert_eq!(selection(&app), want, "{patch}");
    }
    assert_eq!(app.session.active().unwrap().history.entries().len(), history, "deselecting is no history step");
}
