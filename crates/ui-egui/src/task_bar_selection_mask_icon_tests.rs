//! #29093: the selection bar's Create mask from selection icon is greyed on a layer with Lock all and with several
//! layers selected, and live on every other single layer. Driven through the real canvas.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

const ICON: &str = "Create mask from selection";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with the pixel layer "Pixels" over the Background, the `setup` commands run on it, then a
/// 120 x 80 selection at 50,60.
fn harness(setup: &[(&str, serde_json::Value)]) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    for (id, params) in setup {
        app.run(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    app.run("select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80})).unwrap();
    app.sync_views();
    app.ui.panels.context_task_bar = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Whether the icon is greyed, and how many history steps and new masks a click on it makes.
fn click_icon(h: &mut AppHarness) -> (bool, usize, usize) {
    let state = |h: &AppHarness| {
        let st = h.state().session.active().unwrap();
        (st.history.past_len(), st.doc.walk().iter().filter(|(_, _, l)| l.mask.is_some()).count())
    };
    let before = state(h);
    let greyed = h.get_by_label(ICON).accesskit_node().is_disabled();
    h.get_by_label(ICON).click();
    h.run_steps(4);
    let after = state(h);
    (greyed, after.0 - before.0, after.1 - before.1)
}

const GREYED: (bool, usize, usize) = (true, 0, 0);
const LIVE: (bool, usize, usize) = (false, 1, 1);

#[test]
fn lock_all_greys_the_icon() {
    let mut h = harness(&[("layer.lockLayers", json!({"all": true}))]);
    assert_eq!(click_icon(&mut h), GREYED, "Lock all");

    // The command refuses a layer in a group with Lock all as well.
    let mut h = harness(&[("layer.new.groupFromLayers", json!({})), ("layer.lockLayers", json!({"all": true})), ("layer.select", json!({"name": "Pixels"}))]);
    assert_eq!(click_icon(&mut h), GREYED, "Lock all on the group around the layer");

    let mut h = harness(&[("layer.lockLayers", json!({"pixels": true, "position": true}))]);
    assert_eq!(click_icon(&mut h), LIVE, "the other locks leave a mask possible");
}

#[test]
fn several_selected_layers_grey_the_icon() {
    let mut h = harness(&[("layer.select", json!({"name": "Background", "mode": "add"}))]);
    assert_eq!(click_icon(&mut h), GREYED, "with the Background");

    let mut h = harness(&[("layer.new.layer", json!({"name": "Second"})), ("layer.select", json!({"name": "Pixels", "mode": "add"}))]);
    assert_eq!(click_icon(&mut h), GREYED, "two pixel layers");
}

#[test]
fn the_icon_stays_live_on_one_layer_of_any_kind() {
    let kinds = [
        ("a pixel layer", vec![]),
        ("a hidden layer", vec![("layer.hideLayers", json!({}))]),
        ("a smart object", vec![("layer.smartObjects.convertToSmartObject", json!({}))]),
        ("a shape layer", vec![("shape.create", json!({"kind": "ellipse", "rect": [200, 100, 60, 40], "fill": "#00ff00"}))]),
        ("a group", vec![("layer.new.groupFromLayers", json!({}))]),
    ];
    for (kind, setup) in kinds {
        let mut h = harness(&setup);
        assert_eq!(click_icon(&mut h), LIVE, "{kind}");
    }
}
