//! #29043: the last successful conversion sets up the next Indexed Color dialog.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

use super::filter_dialog::{command_params, open, rows::INDEXED_COLOR};
use super::testing::{cancel, confirm, show};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set};

fn document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    document(&mut app);
    app
}

fn opened(app: &mut PhotocraftApp, preview: bool) -> DialogId {
    let id = open(app, INDEXED_COLOR).unwrap();
    show(app);
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing(), preview);
    id
}

#[test]
fn only_ok_changes_the_preview_used_for_the_next_document() {
    let mut app = app();
    let id = opened(&mut app, true);
    set(&mut app, id, "preview", json!(false)).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let id = opened(&mut app, false);
    let palette = fields(&app, id).text("palette").unwrap().to_owned();
    set(&mut app, id, "preview", json!(true)).unwrap();
    set(&mut app, id, "palette", json!("web")).unwrap();
    cancel(&mut app, id).unwrap();
    let id = opened(&mut app, false);
    assert_eq!(fields(&app, id).text("palette"), Some(palette.as_str()));
    set(&mut app, id, "preview", json!(true)).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    opened(&mut app, true);
}

#[test]
fn scripts_and_actions_merge_their_settings_and_round_trip_custom_and_named_mattes() {
    let mut app = app();
    let passed = json!({"palette":"web","colors":32,"forced":"none","matte":"#3388aa","dither":"none","transparency":false});
    app.run(INDEXED_COLOR, passed.clone()).unwrap();
    document(&mut app);
    assert!(app.run(INDEXED_COLOR, json!({"palette":"uniform","matte":"bad"})).is_err());
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("matte"), Some("custom"));
    let shown = command_params(INDEXED_COLOR, fields(&app, id));
    for (key, value) in passed.as_object().unwrap() {
        assert_eq!(&shown[key], value, "{key}");
    }
    cancel(&mut app, id).unwrap();
    let step = ActionStep::new(INDEXED_COLOR, json!({"matte":"white","palette":"exact","forced":"none"}));
    app.session.actions_mut().list.push(Action::new("Convert", vec![step])).unwrap();
    app.run("actions.play", json!({"action":"Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    let shown = command_params(INDEXED_COLOR, fields(&app, id));
    assert_eq!(shown["palette"], "web");
    assert_eq!(shown["dither"], "none");
    assert_eq!(shown["matte"], "white");
}

#[test]
fn a_background_conversion_stores_its_box_and_fields_only_when_applied() {
    let mut app = app();
    app.background_jobs = true;
    let id = opened(&mut app, true);
    set(&mut app, id, "preview", json!(false)).unwrap();
    set(&mut app, id, "palette", json!("web")).unwrap();
    confirm(&mut app, id).unwrap();
    assert!(app.session.has_jobs());
    let id = opened(&mut app, true);
    assert_ne!(fields(&app, id).text("palette"), Some("web"));
    cancel(&mut app, id).unwrap();
    let ctx = app.ctx().clone();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    document(&mut app);
    let id = opened(&mut app, false);
    assert_eq!(fields(&app, id).text("palette"), Some("web"));
}
