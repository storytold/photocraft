//! #28249: after Paste Text Attributes in an open type edit, Edit > Undo reads "Undo Paste Formatting".
use craft::keymap::Mods;
use serde_json::json;

use crate::canvas_tool_menu::{PASTE_TEXT_ATTRIBUTES, choose, open_at};
use crate::state::Tool;
use crate::type_tool::commit_tests::{edit_active, frames};
use crate::{PhotocraftApp, Services};

fn menu_undo(app: &PhotocraftApp) -> String {
    crate::menus::menu_rows(app).into_iter().find(|row| row.command.id == "edit.undo").expect("Edit > Undo").label
}

/// Selects `anchor..caret` and picks the entry from the right-click menu.
fn paste_attributes(app: &mut PhotocraftApp, anchor: usize, caret: usize) {
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (anchor, caret);
    assert!(open_at(app, Tool::Type, Mods::NONE, egui::pos2(10.0, 10.0), [150.0, 100.0], None));
    let ctx = app.ctx().clone();
    choose(app, &ctx, PASTE_TEXT_ATTRIBUTES);
}

#[test]
fn pasted_attributes_name_the_undo_entry_until_the_next_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    let layer = app.run("type.create", json!({"text": "Base", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].clone();
    app.run("type.setStyle", json!({"layer": layer, "range": [0, 1], "fauxBold": true})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    edit_active(&mut app);
    super::remember_range(&mut app, 0, 1);

    paste_attributes(&mut app, 4, 4);
    assert_ne!(menu_undo(&app), "Undo Paste Formatting", "nothing changed at a caret");

    paste_attributes(&mut app, 1, 4);
    assert_eq!(menu_undo(&app), "Undo Paste Formatting");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Edit Type Layer"), "the step keeps its own name");

    let app = frames(app, vec![egui::Event::Text("z".into())]);
    assert_ne!(menu_undo(&app), "Undo Paste Formatting", "typing on drops the name");
}

#[test]
fn pasting_attributes_the_selection_already_has_sets_no_name() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    let layer = app.run("type.create", json!({"text": "Base", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].clone();
    app.run("type.setStyle", json!({"layer": layer, "range": [0, 1], "fauxBold": true})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    edit_active(&mut app);
    super::remember_range(&mut app, 0, 1);

    // The first paste settles the run (it also fills in the font's PostScript name).
    paste_attributes(&mut app, 0, 1);
    let revision = app.session.active().unwrap().revision;
    paste_attributes(&mut app, 0, 1);
    assert_ne!(app.session.active().unwrap().revision, revision, "the paste still advances the revision");
    assert_ne!(menu_undo(&app), "Undo Paste Formatting", "the formatting did not change");
}
