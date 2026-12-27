use serde_json::json;

use super::{app_harness, label_rect, layer};
use egui_kittest::kittest::{NodeT, Queryable};

/// #25677: a new Invert adjustment keeps its Properties page even when its path has a vector mask.
#[test]
fn a_new_invert_adjustment_shows_its_properties_before_an_explicit_mask_target() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.properties_layer = Some(id.0);
    h.state_mut().ui.vector_mask_target = true;
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "new Invert shows its Adjustment page");
}

/// #34496: targeting the mask of an Invert or Posterize layer shows the plain mask editor under the
/// layer's name header, not the kind header that belongs to the Adjustment/Mask tabs.
#[test]
fn a_targeted_mask_of_a_tabbed_layer_keeps_the_layer_name_header() {
    for kind in ["invert", "posterize"] {
        let mut h = app_harness(kind, "rgb", 8);
        let id = layer(&h).0;
        let name = h.state().session.active().unwrap().doc.layer(id).unwrap().name.clone();
        h.state_mut().run("channel.target.composite", json!({})).unwrap();
        h.state_mut().ui.properties_layer = None;
        h.state_mut().ui.mask_target = true;
        h.state_mut().ui.vector_mask_target = false;
        h.run_steps(2);
        let labels: Vec<String> = h.query_all(egui_kittest::kittest::by().include_labels()).filter_map(|n| n.accesskit_node().label()).collect();
        assert!(labels.iter().any(|l| l == &name), "{kind}: the layer-name header is shown: {labels:?}");
        assert!(!labels.iter().any(|l| l == "Adjustment"), "{kind}: the tabs' Adjustment kind header is not: {labels:?}");
        assert!(h.query_all_by_label("Layer Mask").next().is_some(), "{kind}: the mask editor shows");
    }
}

#[test]
fn invert_properties_header_uses_the_locale_translation() {
    let lang = crate::i18n::fixture_lang("fr", "\tInvert\tInversion\n");
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 96, "height": 64, "mode": "rgb", "depth": 8})).unwrap();
    session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    let mut app = crate::PhotocraftApp::new(session, Default::default());
    app.ui.properties_layer = Some(id.0);
    let body = crate::panels::registry::entry("properties").unwrap().body;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<crate::PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(lang, || body(app, ui));
        },
        app,
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(label_rect(&h, "Inversion").is_some(), "the Invert Properties header is translated");
}

#[test]
fn the_mask_tab_shows_the_vector_editor_for_vector_only_invert() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    if h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_some() {
        h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    }
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
    assert!(layer.mask.is_none() && layer.vector_mask.is_some(), "the fixture has only a vector mask");

    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().ui.vector_mask_target = false;
    h.run_steps(2);
    h.query_all_by_role(egui::accesskit::Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Mask")).unwrap().click();
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "Invert vector-only Mask tab shows vector controls");
    assert!(h.query_all_by_label("Feather").next().is_some(), "Invert vector-only Mask tab retains feather control");
}
