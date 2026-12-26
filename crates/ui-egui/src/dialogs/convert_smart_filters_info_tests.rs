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
    app.run("layer.new.layer", json!({})).unwrap();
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
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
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
        assert!(!alerts::dismissed(&app, PREF));
    }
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
fn another_active_document_is_not_converted() {
    let mut app = app();
    menu(&mut app);
    add_document(&mut app);
    press(&mut app, egui::Key::Enter, false);
    assert_eq!(smart_layers(&app), 0);
    assert!(app.ui.status_error);
}

#[test]
fn automation_converts_without_the_box() {
    let mut app = app();
    app.programmatic_playback = true;
    menu(&mut app);
    assert!(!asking(&app));
    assert_eq!(smart_layers(&app), 1);
}
