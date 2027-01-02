//! Flame captures the selected saved path for the preview and the recorded step (#30270).

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog;

const FLAME: &str = "filter.render.flame";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 128, "height": 96, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    for (name, x) in [("Left", 24), ("Right", 104)] {
        let path = json!({"subpaths": [{"closed": false, "knots": [[x, 84], [x, 12]]}]});
        app.run("path.set", json!({"name": name, "path": path})).unwrap();
    }
    app
}

fn pixels(doc: &photocraft_doc::Document) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(doc).into_px()
}

#[test]
fn preview_ok_and_playback_follow_the_second_path() {
    let mut app = app();
    app.ui.selected_path = Some("Right".into());
    app.run("actions.record", json!({"name": "Fire"})).unwrap();
    let id = filter_dialog::open(&mut app, FLAME).unwrap();
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(fields.text("path"), Some("Right"));
    let mut params = filter_dialog::command_params(FLAME, fields);
    let st = app.session.active().unwrap();
    let preview = |p: &serde_json::Value| pixels(&filter_dialog::preview_document(&st.doc, st.active_layer, FLAME, p, 1).unwrap());
    let right = preview(&params);
    params["path"] = json!("Left");
    assert!(preview(&params) != right, "the two paths give different previews");

    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    assert!(pixels(&app.session.active().unwrap().doc) == right, "OK matches the preview");
    app.run("edit.undo", json!({})).unwrap();
    app.ui.selected_path = Some("Left".into());
    app.run("actions.play", json!({"action": "Fire"})).unwrap();
    assert!(pixels(&app.session.active().unwrap().doc) == right, "the recording names the path");
    let id = filter_dialog::open(&mut app, FLAME).unwrap();
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("path"), Some("Left"));
}

#[test]
fn recorded_editor_keeps_an_omitted_path_through_preview_and_ok() {
    let mut app = app();
    let fresh = filter_dialog::open(&mut app, FLAME).unwrap();
    crate::dialogs::testing::show(&mut app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(fresh).unwrap().fields();
    let mut recorded = filter_dialog::command_params(FLAME, fields);
    recorded.as_object_mut().unwrap().remove("path");
    crate::dialogs::testing::cancel(&mut app, fresh).unwrap();
    let mut action = Action::new("Fallback Flame", vec![ActionStep::new(FLAME, recorded)]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();

    let play = json!({"action": "Fallback Flame"});
    assert_eq!(app.session.execute("actions.play", play.clone()).unwrap()["ran"], 1);
    let direct = pixels(&app.session.active().unwrap().doc);
    app.run("edit.undo", json!({})).unwrap();

    app.ui.selected_path = Some("Right".into());
    let paused = crate::actions::play(&mut app, &play).unwrap();
    let dialog = paused["paused"]["dialog"].as_u64().unwrap();
    let id = app.framework.dialogs.open_dialogs().into_iter().find(|dialog_info| dialog_info.id.value() == dialog).unwrap().id;
    crate::dialogs::testing::show(&mut app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    let params = filter_dialog::command_params(FLAME, fields);
    assert!(params.get("path").is_none());
    let st = app.session.active().unwrap();
    let preview = filter_dialog::preview_document(&st.doc, st.active_layer, FLAME, &params, 1).unwrap();
    assert!(pixels(&preview) == direct, "preview follows the same fallback as direct playback");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(pixels(&app.session.active().unwrap().doc) == direct, "OK follows the same fallback as direct playback");
}

#[test]
fn missing_path_refuses_before_changing_a_floating_selection() {
    let mut app = app();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 2, "width": 8, "height": 8})).unwrap();
    app.run("select.float", json!({"dx": 2})).unwrap();
    let state = app.session.active().unwrap();
    let before = state.doc.clone();
    let steps = state.history.past_len();
    let error = app.run(FLAME, json!({"path": "Gone"})).unwrap_err();
    assert!(error.contains("Gone"), "{error}");
    let state = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &state.doc));
    assert_eq!(state.history.past_len(), steps);
    assert!(photocraft_engine::float_cmds::floating(state).is_some());
}
