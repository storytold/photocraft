//! #27577: the panel menu entry, its file dialog and the question for names the document already has.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::text::ui::style_panel::TextStyleCommand;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _};

use super::*;
use crate::Services;
use crate::control::{ControlRequest, Reply, handle};

/// An app whose document has the character style "Big" at 20 pt, and a saved PSD whose "Big" has 48 pt and which has
/// "Small" too.
fn app(dir: &std::path::Path) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, String) {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    let path = dir.join("styles.psd").to_string_lossy().into_owned();
    document(&mut app, &[("Big", 48.0), ("Small", 6.0)]);
    app.run("file.saveACopy", json!({"path": path})).unwrap();
    document(&mut app, &[("Big", 20.0)]);
    (app, files, path)
}

fn document(app: &mut PhotocraftApp, styles: &[(&str, f64)]) {
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("type.create", json!({"x": 4, "y": 32, "text": "Abc", "size": 12})).unwrap();
    for (name, size) in styles {
        app.run("type.characterStyle.new", json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap();
    }
}

fn sizes(app: &PhotocraftApp) -> Vec<(String, f64)> {
    let styles = &app.session.active().unwrap().doc.text_styles.character;
    styles.iter().map(|d| (d.name.clone(), d.attrs["size_pt"].as_f64().unwrap().round())).collect()
}

fn list(styles: &[(&str, f64)]) -> Vec<(String, f64)> {
    styles.iter().map(|(name, size)| ((*name).to_owned(), *size)).collect()
}

fn enabled(app: &PhotocraftApp) -> bool {
    crate::type_panels_ui::styles::character_source_states(app, "characterStyles")
        .iter()
        .any(|(command, state)| command.id == LOAD_CHARACTER_STYLES && state.is_enabled())
}

/// Clicks the menu row and picks `path` in the file dialog.
fn pick_file(app: &mut PhotocraftApp, files: &ScriptedFiles, path: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, LOAD_CHARACTER_STYLES, json!({})).unwrap();
    files.answer(Picked::Paths(vec![path.into()])).expect("a file dialog is open");
    app.poll_file_dialog();
}

#[test]
fn only_the_character_styles_menu_offers_the_load_after_redefine() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, ..) = app(temp.path());
    let ids = |rows: Vec<PanelRow>| -> Vec<String> {
        rows.iter().filter_map(crate::panels::panel_docking::panel_row_command).map(|command| command.id.to_string()).collect()
    };
    let character = ids(crate::panels::panel_docking::customized_rows(&app, "characterStyles"));
    let at = character.iter().position(|id| id == LOAD_CHARACTER_STYLES).expect("the entry");
    assert_eq!(character[at - 1], CommandRef::from(TextStyleCommand::Redefine).id.to_string());
    assert!(!ids(crate::panels::panel_docking::customized_rows(&app, "paragraphStyles")).iter().any(|id| id == LOAD_CHARACTER_STYLES));

    assert!(enabled(&app));
    app.ui.type_panels.style_selection[0].items = vec![1, 2];
    assert!(!enabled(&app), "two styles are selected");
    let empty = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert!(!enabled(&empty), "no document");
    assert!(TextStyleCommand::from_ref(&CommandRef::new(LOAD_CHARACTER_STYLES)).is_none());
}

#[test]
fn a_file_with_known_names_asks_and_each_answer_does_what_it_says() {
    for (choice, expected) in [
        (Some("proceed"), [("Big", 48.0), ("Small", 6.0)].as_slice()),
        (Some("alternate"), [("Big", 20.0), ("Small", 6.0)].as_slice()),
        (None, [("Big", 20.0)].as_slice()),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, files, path) = app(temp.path());
        pick_file(&mut app, &files, &path);
        let id = alerts::prompt_tagged::<HeldLoad>(&app).expect("the question is open");
        assert_eq!(sizes(&app), list(&[("Big", 20.0)]), "nothing is loaded before the answer");
        let ctx = app.ctx().clone();
        match choice {
            Some("alternate") => {
                let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": "choice", "value": "alternate"}));
                let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("an immediate reply") };
                assert_eq!(reply["ok"], true, "{reply}");
                crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            }
            // Replace is the default answer.
            Some(_) => crate::dialogs::confirm(&mut app, &ctx, id).unwrap(),
            None => crate::dialogs::cancel(&mut app, &ctx, id).unwrap(),
        }
        assert_eq!(sizes(&app), list(expected), "{choice:?}");
        assert!(!app.ui.status_error, "{}", app.ui.status);
    }
}

/// The answer is about the styles the question counted: a file that changed since is asked about again.
#[test]
fn a_file_that_changed_while_the_question_was_open_is_asked_about_again() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, files, path) = app(temp.path());
    pick_file(&mut app, &files, &path);
    let first = alerts::prompt_tagged::<HeldLoad>(&app).expect("the question is open");
    let own = app.session.active().unwrap().doc.id;
    document(&mut app, &[("Big", 30.0)]);
    app.run("file.saveACopy", json!({"path": path})).unwrap();
    let ctx = app.ctx().clone();
    let big = |app: &PhotocraftApp| {
        let doc = &app.session.documents().iter().find(|st| st.doc.id == own).unwrap().doc;
        doc.text_styles.character.iter().map(|d| (d.name.clone(), d.attrs["size_pt"].as_f64().unwrap().round())).collect::<Vec<_>>()
    };
    crate::dialogs::confirm(&mut app, &ctx, first).unwrap();
    assert_eq!(big(&app), list(&[("Big", 20.0)]), "the answer was about another file");
    let second = alerts::prompt_tagged::<HeldLoad>(&app).expect("the question is open again");
    crate::dialogs::confirm(&mut app, &ctx, second).unwrap();
    assert_eq!(big(&app), list(&[("Big", 30.0)]));
}

/// #31490: the Paragraph Styles menu's entry loads that kind, through the same question.
#[test]
fn the_paragraph_styles_entry_asks_and_replaces_paragraph_styles_only() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, files, path) = app(temp.path());
    let head = |app: &mut PhotocraftApp, align: &str| {
        app.run("type.paragraphStyle.new", json!({"name": "Head", "attrs": {"align": align}, "fromSelection": false})).unwrap();
    };
    head(&mut app, "center");
    app.run("file.saveACopy", json!({"path": path})).unwrap();
    document(&mut app, &[]);
    head(&mut app, "right");
    let load_enabled = |app: &PhotocraftApp| {
        let states = crate::type_panels_ui::styles::paragraph_source_states(app, "paragraphStyles");
        states.iter().any(|(command, state)| command.id == LOAD_PARAGRAPH_STYLES && state.is_enabled())
    };
    app.ui.type_panels.style_selection[1].items = vec![0, 1];
    assert!(!load_enabled(&app), "two styles are selected");
    app.ui.type_panels.style_selection[1].items = vec![1];
    assert!(load_enabled(&app));

    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, LOAD_PARAGRAPH_STYLES, json!({})).unwrap();
    files.answer(Picked::Paths(vec![path.into()])).expect("a file dialog is open");
    app.poll_file_dialog();
    let id = alerts::prompt_tagged::<HeldLoad>(&app).expect("the question is open");
    assert_eq!(held_command(&app, id).unwrap().0, LOAD_PARAGRAPH_STYLES, "what automation is judged by");
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let styles = &app.session.active().unwrap().doc.text_styles;
    assert_eq!(styles.paragraph.len(), 1);
    assert_eq!(styles.paragraph[0].para_attrs["align"], "Center");
    assert!(styles.character.is_empty(), "character styles stay out");
}

#[test]
fn new_names_load_without_a_question_and_a_bad_file_reports_an_error() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, files, path) = app(temp.path());
    document(&mut app, &[]);
    pick_file(&mut app, &files, &path);
    assert!(alerts::prompt_tagged::<HeldLoad>(&app).is_none());
    assert_eq!(sizes(&app), list(&[("Big", 48.0), ("Small", 6.0)]));

    let bad = temp.path().join("bad.psd");
    std::fs::write(&bad, b"not a layered file").unwrap();
    pick_file(&mut app, &files, &bad.to_string_lossy());
    assert!(app.ui.status_error, "{}", app.ui.status);
    assert_eq!(sizes(&app).len(), 2);
}

#[test]
fn automation_that_may_not_run_the_load_is_told_so_when_it_confirms_the_question() {
    let temp = tempfile::tempdir().unwrap();
    let (mut app, files, path) = app(temp.path());
    app.services.automation_command = Some(Box::new(|id, _| {
        assert_eq!(id, LOAD_CHARACTER_STYLES);
        Err(photocraft_engine::EngineError::Other("load denied".into()))
    }));
    pick_file(&mut app, &files, &path);
    let id = alerts::prompt_tagged::<HeldLoad>(&app).expect("the question is open");
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": id}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("an immediate reply") };
    assert!(reply["error"].as_str().is_some_and(|error| error.contains("load denied")), "{reply}");
    assert!(alerts::prompt_tagged::<HeldLoad>(&app).is_some(), "the question stays for the user");
    assert_eq!(sizes(&app), list(&[("Big", 20.0)]));

    // Cancel loads nothing, so it is not judged as the load.
    let (request, _reply) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": id, "choice": "cancel"}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(alerts::prompt_tagged::<HeldLoad>(&app).is_none(), "the question is answered");
    assert_eq!(sizes(&app), list(&[("Big", 20.0)]));
}
