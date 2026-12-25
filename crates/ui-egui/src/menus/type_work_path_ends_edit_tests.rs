//! Type > Create Work Path while text is being edited (#28145): the edit is committed first, and the new work path is
//! the selected path, which the canvas draws with the Type tool too.

use craft::text::ui::editor::{EditKind, TextEditorHost};
use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::direct_select::PathRef;
use crate::state::Tool;

/// A document with the type layer "Sample".
fn document() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 320, "height": 120, "background": "white"})).unwrap();
    app.sync_views();
    let layer = app.run("type.create", json!({"x": 8, "y": 110, "text": "Sample", "size": 32})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::Type;
    (app, layer)
}

/// [`document`]'s layer being edited, with "XY" typed into it.
fn editing() -> (Box<PhotocraftApp>, u64) {
    let (mut app, layer) = document();
    menu(&mut app, "type.editText").unwrap();
    let caret = app.ui.text_edit.as_ref().unwrap().caret;
    crate::type_tool::LayerHost::new(&mut app, LayerId(layer)).replace(caret..caret, "XY", EditKind::Typed).unwrap();
    (app, layer)
}

fn menu(app: &mut PhotocraftApp, id: &str) -> Result<serde_json::Value, String> {
    menu_with(app, id, json!({}))
}

fn menu_with(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

/// Clicks a new type layer into the canvas, above any other text and its task bar, and types `text` over its
/// placeholder. Returns the layer.
fn type_new(app: &mut PhotocraftApp, text: &str) -> u64 {
    app.ui.tool = Tool::Type;
    tool_event(app, ToolEvent::Down { x: 20.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 20.0, y: 30.0 }, Modifiers::NONE);
    let edit = app.ui.text_edit.as_ref().expect("a new text edit");
    assert!(edit.created);
    let (layer, placeholder) = (edit.layer, edit.caret.min(edit.anchor)..edit.caret.max(edit.anchor));
    crate::type_tool::LayerHost::new(app, LayerId(layer)).replace(placeholder, text, EditKind::Typed).unwrap();
    layer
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
    for params in [json!({}), json!({"layer": null})] {
        let (mut app, neighbour) = document();
        let empty = type_new(&mut app, "");
        assert!(menu_with(&mut app, "type.createWorkPath", params.clone()).is_err(), "{params}");
        assert_eq!((text(&app, empty), work_path(&app)), (None, None), "{params}");
        assert!(text(&app, neighbour).is_some());
    }
}

/// The commit names a new layer after its text; the name it had when the command was given still finds it.
#[test]
fn create_work_path_finds_a_new_layer_by_its_name_before_the_commit() {
    let (mut app, _) = document();
    let layer = type_new(&mut app, "New");
    let name = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().name.clone();
    let before = name(&app);
    menu_with(&mut app, "type.createWorkPath", json!({"layer": before})).unwrap();
    assert_ne!(name(&app), before, "the commit renamed the layer");
    assert!(app.ui.text_edit.is_none() && work_path(&app).is_some());
}

#[test]
fn refused_params_leave_the_edit_open() {
    for params in
        [json!([1]), json!("x"), json!({"layer": "no such layer"}), json!({"layer": u32::MAX}), json!({"layer": {"background": true}}), json!({"foo": 1})]
    {
        let (mut app, _) = editing();
        assert!(menu_with(&mut app, "type.createWorkPath", params.clone()).is_err(), "{params}");
        assert!(app.ui.text_edit.is_some(), "{params}");
    }
}

/// In these modes a commit turns new text into a selection or ink and deletes its layer, which the path is made from.
#[test]
fn create_work_path_keeps_an_edit_open_whose_commit_removes_the_layer() {
    for mode in ["image.mode.indexedColor", "image.mode.multichannel"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 320, "height": 120, "background": "white"})).unwrap();
        app.run(mode, json!({})).unwrap();
        app.sync_views();
        let layer = type_new(&mut app, "New");
        menu(&mut app, "type.createWorkPath").unwrap();
        assert!(work_path(&app).is_some(), "{mode}");
        assert!(app.ui.text_edit.is_some() && text(&app, layer).is_some(), "{mode}");
    }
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
