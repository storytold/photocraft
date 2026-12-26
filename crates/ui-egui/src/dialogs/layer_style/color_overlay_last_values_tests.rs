//! #14870: a new Color Overlay starts with the values of the last Color Overlay committed with OK,
//! also on another document and after a restart; Cancel doesn't change them, and Reset to Default
//! still gives the factory (or Make Default) values.

use craft::imaging::layer_style::{EffectKind, StyleValue};
use craft::theme::Srgba;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::tests::{app_with_layer, cancel, draft, edit, first_of, harness, ok};
use super::{DialogId, last_committed_key, open, reset_to_default, style_params_json};
use crate::PhotocraftApp;

/// Opens the dialog on a new Color Overlay of the active layer.
fn new_overlay(app: &mut PhotocraftApp) -> DialogId {
    open(app, Some(EffectKind::ColorOverlay.key())).unwrap()
}

fn values(app: &PhotocraftApp, id: DialogId) -> Value {
    let overlay = first_of(app, id, EffectKind::ColorOverlay);
    style_params_json(&draft(app, id).style.effect(overlay).unwrap().params)
}

/// OK on a new Color Overlay with Multiply, #0000ff, 40%; returns the committed values.
fn commit_overlay(app: &mut PhotocraftApp) -> Value {
    let id = new_overlay(app);
    let overlay = first_of(app, id, EffectKind::ColorOverlay);
    edit(app, id, |d| {
        d.set_param(overlay, "blend", StyleValue::Text("Multiply".into()));
        d.set_param(overlay, "color", StyleValue::Color(Srgba::from_rgb_array([0.0, 0.0, 1.0])));
        d.set_param(overlay, "opacity", StyleValue::Number(40.0));
    });
    let committed = values(app, id);
    ok(app, id);
    committed
}

/// A new document with a pixel layer.
fn other_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 48, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
}

#[test]
fn a_new_color_overlay_starts_with_the_last_committed_values_on_another_document() {
    let mut app = app_with_layer(48);
    let first = new_overlay(&mut app);
    let factory = values(&app, first);
    cancel(&mut app, first);

    let committed = commit_overlay(&mut app);
    assert_eq!(committed["blend"], json!("Multiply"));
    assert_eq!(committed["color"], json!("#0000ff"));
    assert_eq!(committed["opacity"], json!(40.0));
    assert_ne!(committed, factory, "the committed overlay differs from the factory one");

    other_document(&mut app);
    let id = new_overlay(&mut app);
    assert_eq!(values(&app, id), committed);
    ok(&mut app, id);

    // Reopening the committed layer keeps the applied values.
    let reopen = new_overlay(&mut app);
    assert_eq!(values(&app, reopen), committed);
}

#[test]
fn remembered_color_overlay_values_survive_a_restart() {
    let mut app = app_with_layer(48);
    let committed = commit_overlay(&mut app);
    let key = last_committed_key(EffectKind::ColorOverlay);
    let stored = saved_value::<Option<Value>>(app.ctx(), &key);
    assert!(stored.is_some(), "the last committed Color Overlay is stored in saved memory");

    let mut restarted = app_with_layer(48);
    set_saved_value(restarted.ctx(), &key, stored);
    let id = new_overlay(&mut restarted);
    assert_eq!(values(&restarted, id), committed);
}

#[test]
fn cancel_does_not_change_the_starting_values() {
    let mut app = app_with_layer(48);
    let committed = commit_overlay(&mut app);
    other_document(&mut app);

    let id = new_overlay(&mut app);
    let overlay = first_of(&app, id, EffectKind::ColorOverlay);
    edit(&mut app, id, |d| {
        d.set_param(overlay, "blend", StyleValue::Text("Screen".into()));
        d.set_param(overlay, "color", StyleValue::Color(Srgba::from_rgb_array([0.0, 1.0, 0.0])));
        d.set_param(overlay, "opacity", StyleValue::Number(80.0));
    });
    cancel(&mut app, id);

    let id = new_overlay(&mut app);
    assert_eq!(values(&app, id), committed, "the cancelled edits are not reused");
}

/// The values Reset to Default gives a new Color Overlay.
fn reset_values(app: &mut PhotocraftApp) -> Value {
    let id = new_overlay(app);
    let overlay = first_of(app, id, EffectKind::ColorOverlay);
    reset_to_default(app, id, overlay);
    let reset = values(app, id);
    cancel(app, id);
    reset
}

#[test]
fn reset_to_default_still_gives_the_factory_values() {
    let mut before = app_with_layer(48);
    let factory = reset_values(&mut before);
    let mut app = app_with_layer(48);
    let committed = commit_overlay(&mut app);
    other_document(&mut app);
    let reset = reset_values(&mut app);
    assert_ne!(reset, committed);
    assert_eq!(reset, factory, "the last OK does not change what Reset to Default gives");
}

#[test]
fn reset_to_a_partial_saved_default_replaces_every_remembered_field() {
    let mut before = app_with_layer(48);
    let mut want = reset_values(&mut before);
    want["opacity"] = json!(25.0);
    let mut app = app_with_layer(48);
    commit_overlay(&mut app);
    app.run("layer.layerStyle.makeDefault", json!({"kind": "colorOverlay", "params": {"opacity": 25.0}})).unwrap();
    other_document(&mut app);
    assert_eq!(reset_values(&mut app), want, "the saved Opacity over the factory values, none of the last OK's");
}

#[test]
fn a_make_default_after_the_last_ok_wins_for_a_new_color_overlay() {
    let mut app = app_with_layer(48);
    commit_overlay(&mut app);
    other_document(&mut app);
    let id = new_overlay(&mut app);
    let overlay = first_of(&app, id, EffectKind::ColorOverlay);
    edit(&mut app, id, |d| {
        d.set_param(overlay, "blend", StyleValue::Text("Screen".into()));
        d.set_param(overlay, "color", StyleValue::Color(Srgba::from_rgb_array([0.0, 1.0, 0.0])));
        d.set_param(overlay, "opacity", StyleValue::Number(80.0));
    });
    let user = values(&app, id);
    let mut h = harness(app);
    h.get_by_label("Make Default").click();
    h.run_steps(3);
    cancel(h.state_mut(), id);
    let next = new_overlay(h.state_mut());
    assert_eq!(values(h.state(), next), user, "the Make Default is newer than the last OK");
}
