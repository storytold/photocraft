//! #31398: the Density and Feather rows of Properties › Masks carry a tooltip that says what they set.
use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

#[test]
fn density_and_feather_carry_their_tooltips() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 1600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            super::properties::panel(app, ui)
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);

    let described: Vec<(String, Option<String>)> = h
        .query_all_by_role(Role::SpinButton)
        .map(|n| (n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned(), n.accesskit_node().description().map(|d| d.to_string())))
        .collect();
    for (label, tip) in [("Density", "Set the density of the mask"), ("Feather", "Set the feather of the mask")] {
        let field = described.iter().find(|(l, _)| l == label);
        assert_eq!(field.map(|(_, t)| t.as_deref()), Some(Some(tip)), "{label}: {described:?}");
    }
}

/// The description of the Density and Feather spin buttons of the Properties panel over `session`.
fn descriptions(session: photocraft_engine::Session, vector_target: bool) -> Vec<(String, Option<String>)> {
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.vector_mask_target = vector_target;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 1600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            super::properties::panel(app, ui)
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.query_all_by_role(Role::SpinButton)
        .map(|n| (n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned(), n.accesskit_node().description().map(|d| d.to_string())))
        .collect()
}

/// The vector mask carries the tooltips too; a shape layer's path keeps today's rows without one.
#[test]
fn vector_mask_has_the_tooltips_and_the_shape_path_has_none() {
    let mut vector = photocraft_engine::Session::new();
    vector.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    vector.execute("layer.new.layer", json!({})).unwrap();
    vector.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    let described = descriptions(vector, true);
    for (label, tip) in [("Density", "Set the density of the mask"), ("Feather", "Set the feather of the mask")] {
        let field = described.iter().find(|(l, _)| l == label);
        assert_eq!(field.map(|(_, t)| t.as_deref()), Some(Some(tip)), "vector mask {label}: {described:?}");
    }

    let mut shape = photocraft_engine::Session::new();
    shape.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    shape.execute("shape.create", json!({"kind": "rect", "rect": [16, 16, 32, 32]})).unwrap();
    let described = descriptions(shape, false);
    for label in ["Density", "Feather"] {
        let field = described.iter().find(|(l, _)| l == label);
        assert_eq!(field.map(|(_, t)| t.as_deref()), Some(None), "shape {label}: {described:?}");
    }
}
