//! #25681: a new Bevel & Emboss starts from the last values confirmed in Layer Style in this app session.

use craft::imaging::layer_style::{EffectKind, StyleValue};
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::Effect;
use serde_json::{Value, json};

use super::tests::{app_with_layer, cancel, draft, edit, first_of, harness};
use super::{DialogId, style_params_json};
use crate::PhotocraftApp;

const COMMAND: &str = "layer.layerStyle.bevelEmboss";

fn open_bevel(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    app.layer_style_target.unwrap().0
}

fn values(app: &PhotocraftApp, id: DialogId) -> Value {
    let bevel = first_of(app, id, EffectKind::BevelEmboss);
    style_params_json(&draft(app, id).style.effect(bevel).unwrap().params)
}

fn set_size(app: &mut PhotocraftApp, id: DialogId, size: f64) {
    let bevel = first_of(app, id, EffectKind::BevelEmboss);
    edit(app, id, |draft| draft.set_param(bevel, "size", StyleValue::Number(size)));
}

fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn a_new_bevel_starts_from_the_last_confirmed_size_and_cancel_keeps_it() {
    let mut app = app_with_layer(32);
    let id = open_bevel(&mut app);
    let factory = values(&app, id)["size"].clone();
    set_size(&mut app, id, 12.0);
    confirm(&mut app, id);
    app.run("edit.undo", json!({})).unwrap();

    let id = open_bevel(&mut app);
    assert_eq!(values(&app, id)["size"], json!(12.0));
    set_size(&mut app, id, 20.0);
    cancel(&mut app, id);

    let id = open_bevel(&mut app);
    assert_eq!(values(&app, id)["size"], json!(12.0), "Cancel leaves the last OK alone");

    let mut h = harness(app);
    h.get_by_label("Reset to Default").click();
    h.run_steps(3);
    assert_eq!(values(h.state(), id)["size"], factory, "Reset to Default still gives the default");
}

#[test]
fn a_new_bevel_keeps_its_size_when_canonical_sort_moves_it_before_a_drop_shadow() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.dropShadow", json!({"opacity": 23, "distance": 41, "size": 47})).unwrap();

    let id = open_bevel(&mut app);
    set_size(&mut app, id, 12.0);
    confirm(&mut app, id);

    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.effects.items.as_slice(), [Effect::BevelEmboss(_), Effect::DropShadow(_)]));

    app.run("edit.undo", json!({})).unwrap();
    let id = open_bevel(&mut app);
    assert_eq!(values(&app, id)["size"], json!(12.0), "the new Bevel uses the remembered Bevel size");
}
