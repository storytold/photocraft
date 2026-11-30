//! #18364: a Color Lookup layer's Properties show the LUT picker in its "3D LUT File" row and a Dither checkbox, with no
//! interpolation choice, and their Reset returns the layer to a new layer's state.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use super::*;

/// The Properties panel over a document with one new Color Lookup layer, drawn in the Pro theme.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    session.execute("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap();
    let app = PhotocraftApp::new(session, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1200.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

/// `n` frames as the app's frame runs them, so the commands a frame fired have run.
fn frames(h: &mut Harness<'_, Box<PhotocraftApp>>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
    }
}

/// The active layer's LUT, interpolation and dither.
fn look(h: &Harness<'_, Box<PhotocraftApp>>) -> (bool, bool, bool) {
    let s = h.state().session.active().unwrap();
    match &s.doc.layer(s.active_layer.unwrap()).unwrap().content {
        LayerContent::Adjustment(Adjustment::ColorLookup { lut, tetrahedral, dither, .. }) => (lut.is_some(), *tetrahedral, *dither),
        other => panic!("not a Color Lookup layer: {}", other.kind_name()),
    }
}

/// The row's label is drawn beside the picker (the field names the picker after it rather than adding a node), so the
/// picker starts right of the panel's content edge, where Dither's switch starts.
#[test]
fn the_picker_sits_in_a_labelled_row_with_dither_and_no_interpolation_choice() {
    let h = harness();
    let picker = h.get_by_role(egui::accesskit::Role::ComboBox);
    assert_eq!(picker.accesskit_node().label().as_deref(), Some("3D LUT File"));
    let dither = h.get_by_label("Dither");
    assert_eq!(dither.accesskit_node().role(), egui::accesskit::Role::CheckBox, "Dither is a checkbox, as in the reference application");
    let dither = dither.rect();
    assert!(picker.rect().min.x > dither.min.x + 20.0, "room for the row's label: picker {:?}, Dither {dither:?}", picker.rect());
    assert!(picker.rect().max.y <= dither.min.y, "Dither comes after the picker");
    for gone in ["Trilinear", "Tetrahedral", "Interpolation"] {
        assert!(h.query_by_label(gone).is_none(), "{gone} is no choice of the layer's Properties");
    }
}

#[test]
fn reset_clears_the_lut_and_restores_dither_and_tetrahedral() {
    let mut h = harness();
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    let edit = json!({"layer": layer, "lut": "warm", "interpolation": "trilinear", "dither": false});
    h.state_mut().run("layer.setAdjustment", edit).unwrap();
    frames(&mut h, 2);
    assert_eq!(look(&h), (true, false, false));
    h.get_by_label("Reset to defaults").click();
    frames(&mut h, 4);
    assert_eq!(look(&h), (false, true, true), "no LUT, tetrahedral, Dither on");
}
