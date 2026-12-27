//! #30523: after Hide All Effects the Layer › Layer Style entry reads Show All Effects and runs it; the Layers
//! panel's fx menu says the same. The label belongs to the document, follows undo and redo, and a layer's own
//! Effects eye does not change it.

use super::*;
use crate::panels::layers_tree::{PhotoLayers, row_menu};
use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::LayerRowKey;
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

/// The Hide / Show All Effects entry of the active layer's fx menu, as the Layers panel builds it: (command id, label).
fn panel_entry(app: &crate::PhotocraftApp) -> (String, String) {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    let target = MenuTarget::new(Some(LayerRowKey::Effects(st.active_layer.unwrap(), None)));
    let menu = row_menu(app, &tree, &target);
    let item = menu.iter().find(|e| e.value().is_some_and(|v| v == HIDE || v == SHOW)).expect("the fx menu entry");
    (item.value().unwrap().clone(), item.label().as_str().to_string())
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
fn the_entry_shows_the_key_of_the_command_it_runs() {
    let key = |text: &str| Some(craft::keymap::Chord::parse(text).unwrap());
    let shown = |app: &crate::PhotocraftApp| menu_rows(app).into_iter().find(|r| r.command.id == HIDE || r.command.id == SHOW).unwrap().shortcut;
    let mut session = photocraft_engine::Session::new();
    session.prefs.edit(|p| {
        p.shortcuts.insert(HIDE.into(), "Cmd+Alt+Shift+J".into());
    });
    let mut h = crate::shortcut_dispatch::tests::app_harness(crate::PhotocraftApp::new(session, Default::default()));
    h.state_mut().run("file.new", json!({"width": 64, "height": 48})).unwrap();
    h.run_steps(2);
    assert_eq!(shown(h.state()), key("Cmd+Alt+Shift+J"), "Hide All Effects shows its key");
    h.state_mut().run(HIDE, json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(shown(h.state()), None, "Show All Effects has no key of its own");
    h.state_mut().run("prefs.set", json!({"path": format!("shortcuts.{SHOW}"), "value": "Cmd+Alt+Shift+K"})).unwrap();
    h.run_steps(2);
    assert_eq!(shown(h.state()), key("Cmd+Alt+Shift+K"), "Show All Effects shows its own key");
}

/// Whether the fx menu's Hide / Show All Effects entry is live, as the Layers panel builds it.
fn panel_enabled(app: &crate::PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    let target = MenuTarget::new(Some(LayerRowKey::Effects(st.active_layer.unwrap(), None)));
    let menu = row_menu(app, &tree, &target);
    menu.iter().find(|e| e.value().is_some_and(|v| v == HIDE || v == SHOW)).expect("the fx menu entry").is_enabled()
}

#[test]
fn an_open_transform_box_greys_show_all_effects_in_the_menu_bar_and_the_fx_menu() {
    let mut app = app();
    // Free Transform needs pixels to move.
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run(HIDE, json!({})).unwrap();
    assert_eq!(entry(&app), (SHOW.into(), "Show All Effects".into(), true), "live before the box");
    assert!(panel_enabled(&app), "live in the fx menu before the box");
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    assert!(app.ui.transform.is_some(), "Free Transform opens a box");
    assert_eq!(entry(&app), (SHOW.into(), "Show All Effects".into(), false), "greyed in the menu bar under the box");
    assert!(!panel_enabled(&app), "greyed in the fx menu under the box");
    assert!(!crate::menus::is_enabled(&app, SHOW));
    let steps = app.session.active().unwrap().history.entries().len();
    assert!(crate::transform_tool::greys_layer_menu(&app, SHOW), "the control channel and shortcuts refuse it too");
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": SHOW}));
    let crate::control::Reply::Done(denied) = crate::control::handle(&mut app, &ctx, &request) else { panic!("ui.menu.invoke replies immediately") };
    assert_eq!(denied["errorCode"], "command_disabled", "{denied}");
    assert!(app.ui.transform.is_some(), "the box stays open");
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps);
}

#[test]
fn the_layers_panel_menu_follows_the_document() {
    let mut app = app();
    for (step, id, label) in [(HIDE, SHOW, "Show All Effects"), (SHOW, HIDE, "Hide All Effects"), ("edit.undo", SHOW, "Show All Effects")] {
        app.run(step, json!({})).unwrap();
        let bar = entry(&app);
        assert_eq!((bar.0.as_str(), bar.1.as_str()), (id, label), "the menu bar after {step}");
        assert_eq!(panel_entry(&app), (bar.0, bar.1), "the panel after {step}");
    }
}
