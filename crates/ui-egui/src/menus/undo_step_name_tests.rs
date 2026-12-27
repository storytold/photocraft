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

/// A step made after going back keeps the History Brush's source in the list; Redo can't step to it.
#[test]
fn a_kept_source_state_is_not_named_by_redo() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    let source = app.session.active().unwrap().history.past_len();
    app.run("history.setSource", json!({"state": source})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    assert_eq!(app.session.active().unwrap().history.redo_label(), Some("Fill"), "the source is still listed");
    assert_eq!(labels(&mut app).1, "Redo");
}

/// Undo only puts a floating piece back, so it doesn't name the step before the move.
#[test]
fn a_floating_piece_keeps_undo_plain() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("select.float", json!({"dx": 2})).unwrap();
    assert_eq!(labels(&mut app).0, "Undo");
    app.run("edit.undo", json!({})).unwrap();
    assert_ne!(labels(&mut app).0, "Undo", "the piece is back: Undo names the step again");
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
    let language = crate::i18n::fixture_lang(
        "fr",
        "@id\tedit.undo\tAnnuler\n@id\tedit.redo\tRétablir\n\tRipple\tOndulation\n\tUndo Clear All Actions\tAnnuler Tout effacer\n",
    );
    crate::i18n::with_language(language, || {
        assert_eq!(labels(&mut app), ("Annuler Fill".into(), "Rétablir Ondulation".into()));
    });
    assert_eq!(super::translated_menu_label(language, "edit.undo", "Undo Clear All Actions"), "Annuler Tout effacer");
}

/// Text editing keeps what main did: only the layer-opacity step is named, every other step and Redo stay plain.
#[test]
fn text_editing_names_only_the_opacity_step() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: 0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "undo-names".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    assert_eq!(labels(&mut app), ("Undo".into(), "Redo".into()), "a Fill step is not named while text is edited");
    app.ui.text_edit = None;
    app.run("layer.setProps", json!({"opacity": 0.4})).unwrap();
    assert_eq!(labels(&mut app).0, "Undo Master Opacity Change");
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: 0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "undo-names".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    assert_eq!(labels(&mut app), ("Undo Master Opacity Change".into(), "Redo".into()));
}
