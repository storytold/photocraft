//! #30382: Image › Adjustments › Equalize reads Equalize… while it opens its dialog, which it does with a selection.

use serde_json::json;

use super::items::translated_equalize_label;
use super::*;

const EQUALIZE: &str = crate::equalize_ui::COMMAND;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

/// The entry's label and state in the menu, which `ui.menu.list` must list the same way.
fn entry(app: &mut PhotocraftApp) -> (String, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == EQUALIZE).unwrap();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("the list replies at once") };
    let listed = answer["result"].as_array().unwrap().iter().find(|r| r["id"] == EQUALIZE).unwrap();
    let enabled = row.enabled && allows(app, &row.command);
    assert_eq!((&listed["label"], &listed["enabled"]), (&json!(row.label), &json!(enabled)));
    (row.label, enabled)
}

#[test]
fn the_entry_has_an_ellipsis_only_while_it_asks() {
    let mut app = app();
    assert_eq!(entry(&mut app), ("Equalize".into(), true));
    app.run("select.all", json!({})).unwrap();
    assert_eq!(entry(&mut app), ("Equalize…".into(), true));
    // The menu gate greys it under a dialog, of the dialog host or not, and the held model follows both ways.
    let ctx = app.ctx().clone();
    for command in ["image.imageSize", "edit.keyboardShortcuts"] {
        let dialog = crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap()["dialog"].clone();
        assert_eq!(entry(&mut app), ("Equalize".into(), false), "{command}");
        let (request, _reply) = crate::ControlRequest::new("ui.dialog.cancel", json!({"dialog": dialog}));
        crate::control::handle(&mut app, &ctx, &request);
        assert_eq!(entry(&mut app), ("Equalize…".into(), true), "{command} closed");
    }
    // Greyed, it keeps the plain name: the reference was not measured there.
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert_eq!(entry(&mut app), ("Equalize".into(), false));
}

#[test]
fn the_translated_name_gets_the_ellipsis() {
    let translated = crate::i18n::fixture_lang("fr", "\tEqualize\tÉgaliser\n");
    assert_eq!(translated_equalize_label(translated, "Equalize…"), "Égaliser…");
    assert_eq!(translated_equalize_label(translated, "Equalize"), "Égaliser");
}
