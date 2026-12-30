//! #11645: one key for converting a type layer between point and paragraph text. Keyboard Shortcuts
//! lists Toggle Point/Paragraph Text under Type, and a key the user gives it converts point text to
//! paragraph text and back, each press one history state.

use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerContent;
use photocraft_doc::text::TextShape;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const TOGGLE: &str = "type.togglePointParagraph";

/// The whole app with a document whose active layer is point text.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
        app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 30})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn shape(h: &H) -> TextShape {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(t) => t.shape.clone(),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

fn history_len(h: &H) -> usize {
    h.state().session.active().map_or(0, |st| st.history.past_len())
}

/// Alt+Shift+F8 down and up; the runtime takes the key in the first frame and the app runs its command in the next.
fn tap(h: &mut H) {
    let m = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
    h.event(Event::ModifiersChanged(m));
    h.event(Event::Key { key: Key::F8, physical_key: None, pressed: true, repeat: false, modifiers: m });
    h.event(Event::Key { key: Key::F8, physical_key: None, pressed: false, repeat: false, modifiers: m });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn keyboard_shortcuts_lists_the_toggle_under_type() {
    let h = harness();
    let rows = crate::shortcut_dispatch::command_rows(h.state());
    let row = rows.iter().find(|r| r.command.id == TOGGLE).expect("a Toggle Point/Paragraph Text row");
    assert_eq!(row.paths.first().and_then(|p| p.first()).map(String::as_str), Some("Type"), "in the Type set: {:?}", row.paths);
}

/// The key pressed while the type layer is being edited ends the edit first, so the typing is kept and
/// the edit is not left open over the converted layer.
#[test]
fn the_key_during_a_text_edit_commits_it_before_converting() {
    use craft::text::ui::editor::{EditKind, TextEditorHost};
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    let len = "Hello world".len();
    crate::type_tool::LayerHost::new(h.state_mut(), id).replace(0..len, "Changed", EditKind::Typed);
    assert!(h.state().ui.text_edit.is_some(), "the edit is running");

    tap(&mut h);
    assert!(h.state().ui.text_edit.is_none(), "the key ended the edit");
    assert!(matches!(shape(&h), TextShape::Box { .. }), "and converted the layer: {:?}", shape(&h));
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(id).unwrap().content {
        LayerContent::Text(t) => assert_eq!(t.text, "Changed", "the typing is kept"),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

/// The key pressed in a new type layer left empty ends the edit, which deletes that layer and selects the
/// layer below. The key then refuses: it does not convert that other layer.
#[test]
fn the_key_in_an_empty_new_layer_leaves_the_layer_below_alone() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    let below = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("type.create", json!({"x": 20, "y": 160, "text": "New", "size": 30})).unwrap();
    let new = h.state().session.active().unwrap().active_layer.unwrap();
    assert_ne!(new, below);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    {
        use craft::text::ui::editor::{EditKind, TextEditorHost};
        crate::type_tool::LayerHost::new(h.state_mut(), new).replace(0.."New".len(), "", EditKind::Deleted);
    }
    // A layer the type tool made with this edit: ending it with no text deletes the layer.
    h.state_mut().ui.text_edit.as_mut().unwrap().created = true;
    let before = history_len(&h);

    tap(&mut h);
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(new).is_none(), "ending the edit deleted the empty layer");
    match &st.doc.layer(below).unwrap().content {
        LayerContent::Text(t) => assert_eq!(t.shape, TextShape::Point, "the layer below is still point text"),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
    assert!(history_len(&h) <= before + 1, "nothing but the deletion was recorded");
    assert!(h.state().ui.status_error, "the key reports that it did not run: {}", h.state().ui.status);
}

/// A Type Mask edit is not ended by the key: committing it would turn its glyphs into a selection and delete the
/// working layer, and the command would then have no layer to act on.
#[test]
fn the_key_during_a_type_mask_edit_does_not_commit_it() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().ui.tool = crate::state::Tool::HorizontalTypeMask;
    h.state_mut().ui.text_edit.as_mut().unwrap().mask = true;
    let selection = h.state().session.active().unwrap().doc.selection.clone();

    tap(&mut h);
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|e| e.mask), "the mask edit is still open");
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(id).is_some(), "the working layer is still there");
    assert_eq!(st.doc.selection, selection, "no selection was made from the glyphs");
    assert!(matches!(shape(&h), TextShape::Box { .. }), "the command ran on the layer: {:?}", shape(&h));
}

/// Cancelling a Type Mask edit after the key still removes the hidden working layer: the conversion is part of the
/// session's history state, which Cancel undoes.
#[test]
fn cancelling_a_type_mask_edit_after_the_key_removes_its_working_layer() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    h.run_steps(2);
    let layers = h.state().session.active().unwrap().doc.layers.len();
    let before = history_len(&h);
    // The session the Type Mask tool opens with a click: a hidden working layer made under the session's key.
    let key = "mask-session-test";
    let app = h.state_mut();
    app.ui.tool = crate::state::Tool::HorizontalTypeMask;
    let id = app.run("type.create", json!({"x": 20, "y": 160, "text": "Mask", "size": 30, "coalesce": key})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.setProps", json!({"layer": id, "visible": false, "coalesce": key})).unwrap();
    let document = app.session.active().map(|st| st.doc.id.0);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id,
        document,
        caret: 4,
        anchor: 0,
        session: key.into(),
        created: true,
        mask: true,
        mask_start_mode: None,
        vertical_mask: false,
    });
    h.run_steps(2);

    tap(&mut h);
    assert!(matches!(shape(&h), TextShape::Box { .. }), "the key converted the working layer: {:?}", shape(&h));
    crate::type_tool::cancel(h.state_mut());
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(photocraft_doc::LayerId(id)).is_none(), "Cancel removed the working layer");
    assert_eq!(st.doc.layers.len(), layers, "no layer is left behind");
    assert_eq!(history_len(&h), before, "nothing is left in the history");
}

/// A key the host's automation policy refuses leaves the running edit open: the policy decides before the edit ends.
#[test]
fn a_refused_automated_key_leaves_the_text_edit_open() {
    let mut h = harness();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let app = h.state_mut();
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
    assert!(h.state().ui.text_edit.is_some(), "the edit is still open");
    assert_eq!(shape(&h), TextShape::Point, "the layer was not converted");
    assert!(h.state().ui.status_error, "the key reports the refusal: {}", h.state().ui.status);
}

#[test]
fn one_assigned_key_converts_point_text_to_paragraph_text_and_back() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(TOGGLE.into(), "Alt+Shift+F8".into());
    });
    h.run_steps(2);
    assert_eq!(shape(&h), TextShape::Point);
    let before = history_len(&h);

    tap(&mut h);
    assert!(matches!(shape(&h), TextShape::Box { .. }), "the key makes point text paragraph text: {:?}", shape(&h));
    assert_eq!(history_len(&h), before + 1, "one history state");

    tap(&mut h);
    assert_eq!(shape(&h), TextShape::Point, "the same key makes it point text again");
    assert_eq!(history_len(&h), before + 2, "one history state");
}
