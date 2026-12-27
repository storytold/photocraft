//! #10879: setting a Layers panel filter deselects the selected layers it hides, against the cases
//! measured in Photoshop. The panel's own filter row does the same in craft-layers; these set the
//! filter as the control channel's `ui.set {layerFilter}` does: through `patched` and `apply`.

use egui::vec2;
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// "Red" and "Deep Pixel" (pixel layers) and "Hello" (type) over the Background, in the panel.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Deep Pixel"})).unwrap();
    let text = s.execute("type.create", json!({"text": "Hello", "x": 4, "y": 20, "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": text, "name": "Hello"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(8);
    h
}

fn id(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> LayerId {
    h.state().session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap()
}

fn select(h: &mut Harness<'_, Box<PhotocraftApp>>, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        let layer = id(h, name).0;
        h.state_mut().session.execute("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    h.run_steps(4);
}

/// The selected layers' names, bottom to top, and the active layer's.
fn selection(h: &Harness<'_, Box<PhotocraftApp>>) -> (Vec<String>, Option<String>) {
    let st = h.state().session.active().unwrap();
    let name = |id: LayerId| st.doc.layer(id).unwrap().name.clone();
    (st.selected_layers().iter().copied().map(name).collect(), st.active_layer.map(name))
}

/// The listed layers stay selected, one of them active; new criteria act again; turning the filter off does not bring the
/// selection back.
#[test]
fn setting_a_filter_deselects_the_layers_it_hides() {
    let mut h = harness();
    select(&mut h, &["Red", "Hello", "Deep Pixel"]);
    let history = h.state().session.active().unwrap().history.entries().len();
    let steps: [(Value, &[&str]); 3] =
        [(json!({"kinds": ["type"]}), &["Hello"]), (json!({"by": "name", "name": "zzzz"}), &[]), (json!({"by": "kind", "kinds": []}), &[])];
    for (patch, listed) in steps {
        let filter = crate::layer_filter_ui::patched(&h.state().ui.layer_filter, &patch).unwrap();
        crate::layer_filter_ui::apply(h.state_mut(), filter).unwrap();
        h.run_steps(4);
        let want = (listed.iter().map(|name| name.to_string()).collect::<Vec<_>>(), listed.last().map(|name| name.to_string()));
        assert_eq!(selection(&h), want, "{patch}");
    }
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), history, "deselecting is no history step");
}
