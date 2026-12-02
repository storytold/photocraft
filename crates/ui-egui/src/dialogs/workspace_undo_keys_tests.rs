//! #18553: ⌘Z and ⇧⌘Z, sent as keys through the app's frame, step the history of the open workspace or dialog and
//! never the document's.

use craft::imaging::ui::select_mask::SelectMaskWorkspace;
use craft::ui::dialog::HostedWorkspace;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, key};

fn grey_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.sync_views();
    app
}

fn frames(app: &mut PhotocraftApp, n: usize) {
    for _ in 0..n {
        frame(app);
    }
}

fn press(app: &mut PhotocraftApp, mods: Modifiers) {
    key(app, Key::Z, mods);
    frames(app, 3);
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// What the open workspace `key` holds of the edits the test makes.
fn state(app: &PhotocraftApp, key: &str) -> Value {
    match key {
        // The picked row is a view of the stack, not a step of its history.
        "filter.filterGallery" => crate::distort_ui::workspace_fields(app, key).map_or(Value::Null, |f| f["effects"].clone()),
        "filter.vanishingPoint" => crate::distort_ui::workspace_fields(app, key).map_or(Value::Null, |f| f["planes"].clone()),
        "filter.liquify" => crate::liquify_ui::describe(app).map_or(Value::Null, |d| d["strokes"].clone()),
        "select.selectAndMask" => {
            let (id, ..) = app.select_mask_target.as_ref().expect("Select and Mask is open");
            let session = app.framework.dialogs.get_by_id::<HostedWorkspace<SelectMaskWorkspace>>(*id).expect("open").workspace().session();
            json!([session.edits.len(), session.strokes.len()])
        }
        _ => crate::distort_ui::workspace_fields(app, key).unwrap_or(Value::Null),
    }
}

#[test]
fn undo_and_redo_keys_step_each_workspace_history() {
    let warp = craft::imaging::ui::liquify::LiquifyStroke::new(
        craft::imaging::ui::liquify::LiquifyTool::ForwardWarp,
        &craft::imaging::ui::liquify::LiquifySettings::default().brush,
        vec![[60.0, 80.0, 1.0], [90.0, 82.0, 1.0], [120.0, 80.0, 1.0]],
    );
    let cases = [
        ("filter.liquify", json!({"stroke": warp})),
        ("select.selectAndMask", json!({"stroke": {"points": [[120.0, 50.0], [130.0, 50.0]]}})),
        ("filter.filterGallery", json!({"add": true})),
        (photocraft_engine::lens_cmds::WIDE, json!({"add": {"a": [20, 50], "b": [140, 50]}})),
        ("filter.vanishingPoint", json!({"planes": [{"corners": [[70, 60], [170, 60], [220, 150], [20, 150]]}]})),
        ("filter.cameraRaw", json!({"set": {"exposure": 1.0}})),
    ];
    for (key, edit) in cases {
        let mut app = grey_layer();
        if key == "select.selectAndMask" {
            app.run("select.rect", json!({"x": 40, "y": 30, "width": 120, "height": 80})).unwrap();
        }
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, key, json!({})).unwrap_or_else(|e| panic!("{key}: {e}"));
        frames(&mut app, 4);
        let document = history(&app);
        let before = state(&app, key);
        crate::control::dialogs::workspace_ui(&mut app, &ctx, key, &edit).unwrap_or_else(|e| panic!("{key}: {e}"));
        frames(&mut app, 4);
        let edited = state(&app, key);
        assert_ne!(edited, before, "{key}: the edit changed the workspace");

        press(&mut app, Modifiers::COMMAND);
        assert_eq!(state(&app, key), before, "{key}: ⌘Z undid the edit");
        press(&mut app, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(state(&app, key), edited, "{key}: ⇧⌘Z redid it");
        assert_eq!(history(&app), document, "{key}: the document's history is untouched");
    }
}

/// A parameter dialog's values step back by key once focus has left the text field (here by Tab), not only while a text
/// field takes the key as its own edit.
#[test]
fn a_parameter_dialog_takes_undo_off_its_text_field() {
    let mut app = grey_layer();
    let id = crate::filter_dialog::open(&mut app, "filter.blur.gaussianBlur").unwrap();
    frames(&mut app, 3);
    let radius =
        |app: &PhotocraftApp| serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open").fields()).unwrap()["radius"].clone();
    let ctx = app.ctx().clone();
    let before = radius(&app);
    app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(37.0)).unwrap();
    frames(&mut app, 3);
    assert_ne!(radius(&app), before);
    let field = ctx.memory(|m| m.focused());
    key(&mut app, Key::Tab, Modifiers::NONE);
    frames(&mut app, 2);
    let focused = ctx.memory(|m| m.focused());
    assert!(focused.is_some() && focused != field, "Tab moved focus to the next control");
    press(&mut app, Modifiers::COMMAND);
    assert_eq!(radius(&app), before);
}

/// Under a dialog with no history of its own, ⌘Z undoes nothing in the document.
#[test]
fn undo_key_under_a_dialog_without_history_leaves_the_document() {
    let mut app = grey_layer();
    let document = history(&app);
    assert!(document > 0, "the document has steps to undo");
    crate::dialogs::alerts::alert(&mut app, "Test");
    frames(&mut app, 3);
    press(&mut app, Modifiers::COMMAND);
    assert!(app.dialog_open(), "the alert is still open");
    assert_eq!(history(&app), document);
}
