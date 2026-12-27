//! #27209: after a paste into an open type edit, Edit > Undo reads "Undo Paste Text".
use photocraft_doc::LayerId;
use serde_json::json;

use crate::type_tool::commit_tests::{edit_active, frames};
use crate::{PhotocraftApp, Services};

fn editing() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    let id = LayerId(app.run("type.create", json!({"text": "Base", "size": 24, "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap());
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    edit_active(&mut app);
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (4, 4);
    (app, id)
}

fn menu_undo(app: &PhotocraftApp) -> String {
    crate::menus::menu_rows(app).into_iter().find(|row| row.command.id == "edit.undo").expect("Edit > Undo").label
}

#[test]
fn a_paste_names_the_undo_entry_until_the_next_edit() {
    let (app, _) = editing();
    let app = frames(app, vec![egui::Event::Text("a".into())]);
    let steps = app.session.active().unwrap().history.entries().len();
    let app = frames(app, vec![egui::Event::Paste("xy".into())]);
    assert_eq!(menu_undo(&app), "Undo Paste Text");
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.entries().len(), steps, "the paste stays in the edit's history step");
    assert_ne!(history.undo_label(), Some("Paste Text"), "the step keeps its own name");
    let app = frames(app, vec![egui::Event::Text("z".into())]);
    assert_ne!(menu_undo(&app), "Undo Paste Text", "typing on drops the name");
}

#[test]
fn a_style_change_at_the_caret_drops_the_name() {
    let (app, _) = editing();
    let mut app = frames(app, vec![egui::Event::Paste("xy".into())]);
    assert_eq!(menu_undo(&app), "Undo Paste Text");
    let revision = app.session.active().unwrap().revision;
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.increaseSize", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().revision, revision, "the size waits at the caret");
    assert_ne!(menu_undo(&app), "Undo Paste Text");
}

#[test]
fn leaving_the_type_layer_drops_the_name() {
    let (app, _) = editing();
    let mut app = frames(app, vec![egui::Event::Paste("xy".into())]);
    assert_eq!(menu_undo(&app), "Undo Paste Text");
    crate::type_tool::commit(&mut app);
    assert_ne!(menu_undo(&app), "Undo Paste Text");
}
