//! #31826: Edit › Undo and Redo name the step they take back or bring again, "Undo Ripple" and "Redo Ripple", as in the
//! reference application. With nothing to undo or redo, or while a Free Transform box is open, they stay plain.

use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app
}

/// Edit › Undo's and Redo's labels as the cached menu model shows them.
fn labels(app: &mut PhotocraftApp) -> (String, String) {
    let ctx = app.ctx().clone();
    let model = crate::menus::model(app, &ctx);
    let label = |id: &str| model.rows().iter().find(|row| row.command.id == id).unwrap().label.clone();
    (label("edit.undo"), label("edit.redo"))
}

#[test]
fn undo_and_redo_name_the_step() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("filter.distort.ripple", json!({})).unwrap();
    assert_eq!(labels(&mut app), ("Undo Ripple".into(), "Redo".into()), "nothing to redo: plain");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(labels(&mut app), ("Undo Fill".into(), "Redo Ripple".into()));
    // The Menus tab of Keyboard Shortcuts and Menus lists the commands, not the step at hand.
    let commands = crate::menus::base_rows(&app);
    let command = |id: &str| crate::menus::row(&commands, id).unwrap().label.clone();
    assert_eq!((command("edit.undo"), command("edit.redo")), ("Undo".into(), "Redo".into()));
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(labels(&mut app), ("Undo Ripple".into(), "Redo".into()));
}

#[test]
fn nothing_to_undo_or_redo_leaves_them_plain() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    assert_eq!(labels(&mut app), ("Undo".into(), "Redo".into()), "no document");
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(labels(&mut app), ("Undo".into(), "Redo New Layer".into()), "the first state still names the next one");
}

#[test]
fn an_open_free_transform_keeps_both_plain() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.4})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(labels(&mut app), ("Undo Fill".into(), "Redo Master Opacity Change".into()));
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    assert_eq!(labels(&mut app), ("Undo".into(), "Redo".into()));
}

#[test]
fn the_verb_and_the_step_translate_and_an_untranslated_step_stays_english() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("filter.distort.ripple", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let language = crate::i18n::fixture_lang("fr", "@id\tedit.undo\tAnnuler\n@id\tedit.redo\tRétablir\n\tRipple\tOndulation\n");
    crate::i18n::with_language(language, || {
        assert_eq!(labels(&mut app), ("Annuler Fill".into(), "Rétablir Ondulation".into()));
    });
}
