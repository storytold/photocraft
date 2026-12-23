//! #25850: the Properties Reset of a Photo Filter layer sets Warming Filter (85) and density 25 but leaves Preserve
//! Luminosity as it is, in one "Modify Photo Filter Layer" history state.

use craft::behavior::dock::Action;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
use photocraft_engine::adjust_params;
use serde_json::json;

use crate::PhotocraftApp;

/// The whole app over a new document with a Photo Filter layer, the Properties panel tall enough for its editor.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.edit_prefs(|p| p.general.automatically_check_updates = false);
        s.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
        s.execute("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        crate::panel_docking::apply(&mut app, vec![Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
        app
    });
    let ctx = h.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
    h
}

fn layer(h: &Harness<'_, Box<PhotocraftApp>>) -> (LayerId, Adjustment) {
    let st = h.state().session.active().unwrap();
    let id = st.active_layer.unwrap();
    match &st.doc.layer(id).unwrap().content {
        LayerContent::Adjustment(a) => (id, a.clone()),
        other => panic!("not an adjustment layer: {other:?}"),
    }
}

fn history(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

/// The Photo Filter defaults with Preserve Luminosity set to `preserve`.
fn defaults_with(preserve: bool) -> Adjustment {
    match adjust_params::default_for("photoFilter", ColorMode::Rgb).unwrap() {
        Adjustment::PhotoFilter { color, density, .. } => Adjustment::PhotoFilter { color, density, preserve_luminosity: preserve },
        other => panic!("not a Photo Filter: {other:?}"),
    }
}

#[test]
fn properties_reset_restores_warming_85_and_25_and_keeps_preserve_luminosity() {
    for preserve in [false, true] {
        let mut h = harness();
        let (id, _) = layer(&h);
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "color": "#006dff", "density": 60, "preserveLuminosity": preserve})).unwrap();
        h.run_steps(4);
        assert!(matches!(layer(&h).1, Adjustment::PhotoFilter { preserve_luminosity, .. } if preserve_luminosity == preserve));
        let before = history(&h).len();

        let reset = h.get_by_label("Reset to defaults").rect().center();
        h.hover_at(reset);
        h.run_steps(1);
        h.drag_at(reset);
        h.run_steps(1);
        h.drop_at(reset);
        h.run_steps(4);

        let (_, after) = layer(&h);
        let Adjustment::PhotoFilter { color, .. } = &after else { panic!("not a Photo Filter: {after:?}") };
        let rgb = color.map(|c| (c * 255.0).round() as u8);
        assert_eq!(rgb, [0xec, 0x8a, 0x00], "Warming Filter (85) after Reset");
        assert_eq!(after, defaults_with(preserve), "Reset: density 25, Preserve Luminosity kept {preserve}");
        let entries = history(&h);
        assert_eq!(entries.len(), before + 1, "Reset adds one history state: {entries:?}");
        assert_eq!(entries.last().map(String::as_str), Some("Modify Photo Filter Layer"));
    }
}
