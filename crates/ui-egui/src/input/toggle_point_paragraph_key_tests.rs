//! #11645: one key for converting a type layer between point and paragraph text. Keyboard Shortcuts
//! lists Toggle Point/Paragraph Text under Type, and a key the user gives it converts point text to
//! paragraph text and back, each press one history state.

use egui::{Key, Modifiers};
use photocraft_doc::LayerContent;
use photocraft_doc::text::TextShape;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

const TOGGLE: &str = "type.togglePointParagraph";

/// A document whose active layer is point text.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 30})).unwrap();
    app
}

/// [`app`] with Alt+Shift+F8 given to the toggle.
fn app_with_key() -> Box<PhotocraftApp> {
    let mut app = app();
    app.session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    app
}

/// Opens the active layer in the editor, which shows and takes the keyboard in the next frames.
fn edit(app: &mut PhotocraftApp) {
    let ctx = testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    testing::shown(app);
    assert!(ctx.memory(|m| m.focused()).is_some(), "the editor has the keyboard");
}

fn shape(app: &PhotocraftApp) -> TextShape {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(t) => t.shape.clone(),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().map_or(0, |st| st.history.past_len())
}

/// Alt+Shift+F8 down and up, through the app's keymap.
fn tap(app: &mut PhotocraftApp) {
    testing::key(app, Key::F8, Modifiers { alt: true, shift: true, ..Modifiers::NONE });
}

#[test]
fn keyboard_shortcuts_lists_the_toggle_under_type() {
    let rows = crate::shortcut_dispatch::command_rows(&app());
    let row = rows.iter().find(|r| r.command.id == TOGGLE).expect("a Toggle Point/Paragraph Text row");
    assert_eq!(row.paths.first().and_then(|p| p.first()).map(String::as_str), Some("Type"), "in the Type set: {:?}", row.paths);
}

/// The key pressed while the type layer is being edited ends the edit first, so the typing is kept and
/// the edit is not left open over the converted layer.
#[test]
fn the_key_during_a_text_edit_commits_it_before_converting() {
    use craft::text::ui::editor::{EditKind, TextEditorHost};
    let mut a = app_with_key();
    edit(&mut a);
    let id = a.session.active().unwrap().active_layer.unwrap();
    let len = "Hello world".len();
    crate::type_tool::LayerHost::new(&mut a, id).replace(0..len, "Changed", EditKind::Typed);
    assert!(a.ui.text_edit.is_some(), "the edit is running");

    tap(&mut a);
    assert!(a.ui.text_edit.is_none(), "the key ended the edit");
    assert!(matches!(shape(&a), TextShape::Box { .. }), "and converted the layer: {:?}", shape(&a));
    let st = a.session.active().unwrap();
    match &st.doc.layer(id).unwrap().content {
        LayerContent::Text(t) => assert_eq!(t.text, "Changed", "the typing is kept"),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

/// The key pressed in a new type layer left empty ends the edit, which deletes that layer and selects the
/// layer below. The key then refuses: it does not convert that other layer.
#[test]
fn the_key_in_an_empty_new_layer_leaves_the_layer_below_alone() {
    let mut a = app_with_key();
    let below = a.session.active().unwrap().active_layer.unwrap();
    a.run("type.create", json!({"x": 20, "y": 160, "text": "New", "size": 30})).unwrap();
    let new = a.session.active().unwrap().active_layer.unwrap();
    assert_ne!(new, below);
    edit(&mut a);
    {
        use craft::text::ui::editor::{EditKind, TextEditorHost};
        crate::type_tool::LayerHost::new(&mut a, new).replace(0.."New".len(), "", EditKind::Deleted);
    }
    // A layer the type tool made with this edit: ending it with no text deletes the layer.
    a.ui.text_edit.as_mut().unwrap().created = true;
    let before = history_len(&a);

    tap(&mut a);
    let st = a.session.active().unwrap();
    assert!(st.doc.layer(new).is_none(), "ending the edit deleted the empty layer");
    match &st.doc.layer(below).unwrap().content {
        LayerContent::Text(t) => assert_eq!(t.shape, TextShape::Point, "the layer below is still point text"),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
    assert!(history_len(&a) <= before + 1, "nothing but the deletion was recorded");
    assert!(a.ui.status_error, "the key reports that it did not run: {}", a.ui.status);
}

/// A Type Mask edit is not ended by the key: committing it would turn its glyphs into a selection and delete the
/// working layer, and the command would then have no layer to act on.
#[test]
fn the_key_during_a_type_mask_edit_does_not_commit_it() {
    let mut a = app_with_key();
    edit(&mut a);
    let id = a.session.active().unwrap().active_layer.unwrap();
    a.ui.tool = crate::state::Tool::HorizontalTypeMask;
    a.ui.text_edit.as_mut().unwrap().mask = true;
    let selection = a.session.active().unwrap().doc.selection.clone();

    tap(&mut a);
    assert!(a.ui.text_edit.as_ref().is_some_and(|e| e.mask), "the mask edit is still open");
    let st = a.session.active().unwrap();
    assert!(st.doc.layer(id).is_some(), "the working layer is still there");
    assert_eq!(st.doc.selection, selection, "no selection was made from the glyphs");
    assert!(matches!(shape(&a), TextShape::Box { .. }), "the command ran on the layer: {:?}", shape(&a));
}

/// Cancelling a Type Mask edit after the key still removes the hidden working layer: the conversion is part of the
/// session's history state, which Cancel undoes.
#[test]
fn cancelling_a_type_mask_edit_after_the_key_removes_its_working_layer() {
    let mut a = app_with_key();
    testing::shown(&mut a);
    let layers = a.session.active().unwrap().doc.layers.len();
    let before = history_len(&a);
    // The session the Type Mask tool opens with a click: a hidden working layer made under the session's key.
    let key = "mask-session-test";
    let app = &mut *a;
    app.ui.tool = crate::state::Tool::HorizontalTypeMask;
    let id = app.run("type.create", json!({"x": 20, "y": 160, "text": "Mask", "size": 30, "coalesce": key})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.setProps", json!({"layer": id, "visible": false, "coalesce": key})).unwrap();
    let document = app.session.active().map(|st| st.doc.id.0);
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer: id, document, caret: 4, anchor: 0, session: key.into(), created: true, mask: true, mask_start_mode: None });
    testing::shown(&mut a);

    tap(&mut a);
    assert!(matches!(shape(&a), TextShape::Box { .. }), "the key converted the working layer: {:?}", shape(&a));
    crate::type_tool::cancel(&mut a);
    let st = a.session.active().unwrap();
    assert!(st.doc.layer(photocraft_doc::LayerId(id)).is_none(), "Cancel removed the working layer");
    assert_eq!(st.doc.layers.len(), layers, "no layer is left behind");
    assert_eq!(history_len(&a), before, "nothing is left in the history");
}

/// A key the host's automation policy refuses leaves the running edit open: the policy decides before the edit ends.
#[test]
fn a_refused_automated_key_leaves_the_text_edit_open() {
    let mut a = app();
    edit(&mut a);
    let ctx = testing::ctx(&a);
    let app = &mut *a;
    app.services.automation_command = Some(Box::new(|id, _| {
        if id == TOGGLE {
            Err(photocraft_engine::EngineError::Automation {
                code: photocraft_engine::error::AutomationErrorCode::CommandDisabled,
                message: "command denied".into(),
            })
        } else {
            Ok(())
        }
    }));
    app.automation_input = true;
    crate::shortcut_dispatch::dispatch(app, &ctx, TOGGLE);
    app.automation_input = false;
    assert!(a.ui.text_edit.is_some(), "the edit is still open");
    assert_eq!(shape(&a), TextShape::Point, "the layer was not converted");
    assert!(a.ui.status_error, "the key reports the refusal: {}", a.ui.status);
}

#[test]
fn one_assigned_key_converts_point_text_to_paragraph_text_and_back() {
    let mut a = app_with_key();
    testing::shown(&mut a);
    assert_eq!(shape(&a), TextShape::Point);
    let before = history_len(&a);

    tap(&mut a);
    assert!(matches!(shape(&a), TextShape::Box { .. }), "the key makes point text paragraph text: {:?}", shape(&a));
    assert_eq!(history_len(&a), before + 1, "one history state");

    tap(&mut a);
    assert_eq!(shape(&a), TextShape::Point, "the same key makes it point text again");
    assert_eq!(history_len(&a), before + 2, "one history state");
}
