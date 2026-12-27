//! Filter › Convert for Smart Filters explains itself before it converts (#30216).

use photocraft_doc::LayerContent;
use serde_json::json;

use super::alerts;
use super::convert_smart_filters_info::{ConvertInfo, PREF};
use crate::PhotocraftApp;

const COMMAND: &str = "filter.convertForSmartFilters";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    add_document(&mut app);
    app
}

fn add_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    add_layer(app);
}

/// A new layer with pixels: the engine refuses to convert an empty one.
fn add_layer(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#806040"})).unwrap();
}

fn menu(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<ConvertInfo>(app).is_some()
}

/// Presses `key` in the open box, after ticking "Don't show again" with `skip`.
fn press(app: &mut PhotocraftApp, key: egui::Key, skip: bool) {
    let ctx = app.ctx().clone();
    crate::dialogs::testing::show(app);
    let id = alerts::prompt_tagged::<ConvertInfo>(app).unwrap();
    if skip {
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    crate::testing::run_ui(&ctx, egui::RawInput { events: vec![event], ..Default::default() }, |ui| crate::dialogs::run(app, ui));
    crate::dialogs::testing::show(app);
    assert!(!asking(app), "{key:?} closes the box");
}

fn smart_layers(app: &PhotocraftApp) -> usize {
    app.session.documents().iter().map(|st| st.doc.walk().iter().filter(|(_, _, layer)| matches!(layer.content, LayerContent::Smart(_))).count()).sum()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn enter_and_escape_both_convert_in_one_state() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut app = app();
        let before = steps(&app);
        menu(&mut app);
        assert!(asking(&app));
        assert_eq!((smart_layers(&app), steps(&app)), (0, before), "it waits for the answer");
        press(&mut app, key, false);
        assert_eq!((smart_layers(&app), steps(&app)), (1, before + 1), "{key:?}");
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Convert to Smart Object"));
        assert!(!alerts::dismissed(&app, PREF));
    }
}

#[test]
fn escape_with_dont_show_again_ticked_converts_and_keeps_it() {
    let mut app = app();
    let before = steps(&app);
    menu(&mut app);
    press(&mut app, egui::Key::Escape, true);
    assert_eq!((smart_layers(&app), steps(&app)), (1, before + 1));
    assert!(alerts::dismissed(&app, PREF));
}

#[test]
fn several_selected_layers_become_one_smart_object() {
    let mut app = app();
    add_layer(&mut app);
    app.run("select.allLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().selected_layers().len() > 1);
    let before = steps(&app);
    menu(&mut app);
    press(&mut app, egui::Key::Enter, false);
    assert_eq!((smart_layers(&app), steps(&app)), (1, before + 1));
}

/// The layer is locked while the box is open: the engine refuses, and the ticked box is not kept.
#[test]
fn a_refused_conversion_keeps_no_dont_show_again() {
    let mut app = app();
    menu(&mut app);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    press(&mut app, egui::Key::Enter, true);
    assert_eq!(smart_layers(&app), 0);
    assert!(app.ui.status_error);
    assert!(!alerts::dismissed(&app, PREF));
}

#[test]
fn dont_show_again_lasts_until_the_warnings_are_reset() {
    let mut app = app();
    menu(&mut app);
    press(&mut app, egui::Key::Enter, true);
    app.run("edit.undo", json!({})).unwrap();
    menu(&mut app);
    assert!(!asking(&app));
    assert_eq!(smart_layers(&app), 1);
    app.run("edit.undo", json!({})).unwrap();
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    menu(&mut app);
    assert!(asking(&app));
}

#[test]
fn nothing_changes_when_the_document_or_layer_is_another() {
    for change in ["document", "layer"] {
        let mut app = app();
        menu(&mut app);
        if change == "document" {
            add_document(&mut app);
        } else {
            add_layer(&mut app);
        }
        press(&mut app, egui::Key::Enter, true);
        assert_eq!(smart_layers(&app), 0, "{change}");
        assert!(app.ui.status_error, "{change}");
        assert!(!alerts::dismissed(&app, PREF), "{change}");
    }
}

#[test]
fn automation_converts_without_the_box() {
    for injected in [true, false] {
        let mut app = app();
        app.automation_input = injected;
        app.programmatic_playback = !injected;
        menu(&mut app);
        assert!(!asking(&app));
        assert_eq!(smart_layers(&app), 1);
    }
}

#[test]
fn an_entry_that_cannot_run_opens_no_box() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).is_err(), "already a smart object");
    assert!(!asking(&app));
}
