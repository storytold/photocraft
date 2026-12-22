//! Type > Create Work Path while text is being edited (#28145): the edit is committed first, and the new work path is
//! the selected path, which the canvas draws with the Type tool too.

use craft::text::ui::editor::{EditKind, TextEditorHost};
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// A type layer "Sample" being edited, with "XY" typed into it.
fn editing() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 320, "height": 120, "background": "white"})).unwrap();
    app.sync_views();
    let layer = app.run("type.create", json!({"x": 8, "y": 60, "text": "Sample", "size": 32})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::Type;
    menu(&mut app, "type.editText").unwrap();
    let caret = app.ui.text_edit.as_ref().unwrap().caret;
    crate::type_tool::LayerHost::new(&mut app, LayerId(layer)).replace(caret..caret, "XY", EditKind::Typed).unwrap();
    (app, layer)
}

fn menu(app: &mut PhotocraftApp, id: &str) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({}))
}

fn text(app: &PhotocraftApp, layer: u64) -> Option<String> {
    match &app.session.active()?.doc.layer(LayerId(layer))?.content {
        LayerContent::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

fn work_path(app: &PhotocraftApp) -> Option<Path> {
    app.session.active()?.doc.work_path.clone()
}

#[test]
fn create_work_path_commits_the_edit_and_shows_the_path_of_the_typed_text() {
    let (mut app, layer) = editing();
    menu(&mut app, "type.createWorkPath").unwrap();
    assert!(app.ui.text_edit.is_none(), "the edit is committed");
    assert!(text(&app, layer).unwrap().contains("XY"), "the typed text stays in the layer");
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Create Work Path"));
    let doc = st.doc.id;
    let shown: Vec<_> = crate::vector_ui::overlay::overlay_paths(&app, doc).into_iter().map(|(path, _, _)| path).collect();
    assert_eq!(shown, [PathRef::Work], "the canvas draws the new path with the Type tool");

    let made = work_path(&app).expect("a work path");
    app.run("type.createWorkPath", json!({"layer": layer})).unwrap();
    assert_eq!(work_path(&app), Some(made), "the path is the committed text's outline");
}

/// Ending the edit deletes a new layer left empty and selects a neighbour, which must not be outlined instead.
#[test]
fn create_work_path_in_a_new_empty_layer_leaves_the_neighbour_alone() {
    let (mut app, neighbour) = editing();
    crate::type_tool::commit(&mut app);
    let empty = app.run("type.create", json!({"x": 8, "y": 100, "text": ""})).unwrap()["layer"].as_u64().unwrap();
    menu(&mut app, "type.editText").unwrap();
    app.ui.text_edit.as_mut().unwrap().created = true;
    assert!(menu(&mut app, "type.createWorkPath").is_err());
    assert_eq!((text(&app, empty), work_path(&app)), (None, None));
    assert!(text(&app, neighbour).is_some());
}

/// A Type Mask's commit deletes the layer the path is made from, so its edit stays open.
#[test]
fn create_work_path_keeps_a_type_mask_edit_open() {
    let (mut app, _) = editing();
    app.ui.text_edit.as_mut().unwrap().mask = true;
    app.ui.tool = Tool::HorizontalTypeMask;
    menu(&mut app, "type.createWorkPath").unwrap();
    assert!(app.ui.text_edit.is_some());
    assert!(work_path(&app).is_some());
}
