//! #30523: after Hide All Effects the Layer › Layer Style entry reads Show All Effects and runs it; the Layers
//! panel's fx menu says the same. The label belongs to the document, follows undo and redo, and a layer's own
//! Effects eye does not change it.

use super::*;
use serde_json::json;

const HIDE: &str = "layer.layerStyle.hideAllEffects";
const SHOW: &str = "layer.layerStyle.showAllEffects";

fn app() -> Box<crate::PhotocraftApp> {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerStyle.dropShadow", json!({"distance": 6, "size": 3})).unwrap();
    app
}

/// The Layer › Layer Style entry that sits in Hide All Effects' slot: (command id, label, enabled).
fn entry(app: &crate::PhotocraftApp) -> (String, String, bool) {
    let rows = menu_rows(app);
    let row = rows.iter().find(|r| r.command.id == HIDE || r.command.id == SHOW).expect("Hide / Show All Effects");
    assert_eq!(row.path, ["Layer", "Layer Style"]);
    assert_eq!(rows.iter().filter(|r| r.command.id == HIDE || r.command.id == SHOW).count(), 1, "one entry, never both");
    (row.command.id.clone(), row.label.clone(), row.enabled)
}

fn panel_entry(all_hidden: bool) -> (String, String) {
    let all = crate::layer_menu_ui::effects_entries(true, all_hidden);
    let pair = all.into_iter().flatten().find(|(_, id)| id.ends_with("AllEffects")).expect("the fx menu entry");
    (pair.1.to_string(), pair.0.to_string())
}

#[test]
fn a_fresh_document_reads_hide_all_effects() {
    let app = app();
    assert_eq!(entry(&app), (HIDE.into(), "Hide All Effects".into(), true));
}

#[test]
fn hide_then_show_swaps_the_label_and_the_command() {
    let mut app = app();
    app.run(HIDE, json!({})).unwrap();
    assert_eq!(entry(&app), (SHOW.into(), "Show All Effects".into(), true));
    app.run(SHOW, json!({})).unwrap();
    assert_eq!(entry(&app), (HIDE.into(), "Hide All Effects".into(), true));
    let steps = app.session.active().unwrap().history.entries().to_vec();
    assert_eq!(&steps[steps.len() - 2..], ["Hide All Effects", "Show All Effects"]);
}

#[test]
fn undo_and_redo_switch_the_label() {
    let mut app = app();
    app.run(HIDE, json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(entry(&app).1, "Hide All Effects");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(entry(&app).1, "Show All Effects");
    app.run(SHOW, json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(entry(&app).1, "Show All Effects", "undoing Show All Effects hides them again");
}

#[test]
fn another_document_keeps_its_own_label() {
    let mut app = app();
    app.run(HIDE, json!({})).unwrap();
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(entry(&app).1, "Hide All Effects", "the new document");
    assert!(app.session.set_active(0));
    assert_eq!(entry(&app).1, "Show All Effects", "back in the first");
}

#[test]
fn a_layers_own_effects_eye_does_not_change_the_label() {
    let mut app = app();
    app.run("layer.setEffectsVisible", json!({"visible": false})).unwrap();
    assert_eq!(entry(&app).1, "Hide All Effects");
}

#[test]
fn a_layers_eye_turning_effects_on_does_not_clear_the_hidden_state() {
    let mut app = app();
    app.run(HIDE, json!({})).unwrap();
    app.run("layer.setEffectsVisible", json!({"visible": true})).unwrap();
    assert_eq!(entry(&app).1, "Show All Effects", "the eye turning one layer's effects on does not clear it");
}

#[test]
fn the_entry_is_enabled_without_effects_on_the_background_and_on_a_locked_layer() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    assert!(app.session.active().unwrap().doc.background().is_some());
    assert_eq!(entry(&app), (HIDE.into(), "Hide All Effects".into(), true), "no effect in the document, on the Background");
    app.run(HIDE, json!({})).unwrap();
    assert_eq!(entry(&app), (SHOW.into(), "Show All Effects".into(), true), "Show All Effects on the Background");
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(entry(&app).2);
}

#[test]
fn the_layers_panel_menu_follows_the_document() {
    assert_eq!(panel_entry(false), (HIDE.into(), "Hide All Effects".into()));
    assert_eq!(panel_entry(true), (SHOW.into(), "Show All Effects".into()));
}
