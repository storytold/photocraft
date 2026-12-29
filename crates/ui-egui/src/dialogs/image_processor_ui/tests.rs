use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

/// The app with one document and the Image Processor open.
fn open() -> (Box<PhotocraftApp>, egui::Context, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, super::COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    // These format/action controls exercise the existing automation current-source route explicitly.
    set(&mut app, &ctx, id, "source", json!("current"));
    (app, ctx, id)
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, key: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

#[test]
fn values_nest_per_format() {
    let mut map = json!({"output": "o", "jpeg/enabled": true, "jpeg/quality": 5.0, "psd/enabled": false, "tiff/lzw": true}).as_object().unwrap().clone();
    super::nest(&mut map);
    assert_eq!(Value::Object(map), json!({"output": "o", "jpeg": {"enabled": true, "quality": 5.0}, "psd": {"enabled": false}, "tiff": {"lzw": true}}));
}

#[test]
fn ok_with_no_file_type_ticked_keeps_the_dialog() {
    let (mut app, ctx, id) = open();
    set(&mut app, &ctx, id, "jpeg/enabled", json!(false));
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "OK is refused");
    assert!(app.framework.dialogs.open_dialogs().iter().any(|d| d.id == id), "the dialog stays open");
}

#[test]
fn folder_validation_keeps_the_entered_values_and_checks_file_types_first() {
    let (mut app, ctx, id) = open();
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    set(&mut app, &ctx, id, "source", json!("folder"));
    set(&mut app, &ctx, id, "input", json!(""));
    set(&mut app, &ctx, id, "saveInSameLocation", json!(false));
    set(&mut app, &ctx, id, "keepFolderStructure", json!(true));
    set(&mut app, &ctx, id, "output", json!(missing));
    set(&mut app, &ctx, id, "jpeg/enabled", json!(false));
    assert_eq!(crate::dialogs::confirm(&mut app, &ctx, id).unwrap_err(), "You must save to at least one file type.");
    set(&mut app, &ctx, id, "jpeg/enabled", json!(true));
    let fields = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<super::HostedParamDialog>(id).unwrap().fields().clone();
    let before = fields(&app);
    assert_eq!(crate::dialogs::confirm(&mut app, &ctx, id).unwrap_err(), "Please specify a destination folder.");
    let alert = app.framework.dialogs.stack().top().unwrap();
    assert_ne!(alert, id);
    crate::dialogs::confirm(&mut app, &ctx, alert).unwrap();
    assert_eq!(app.framework.dialogs.stack().top(), Some(id));
    assert_eq!(fields(&app), before);
    assert!(!missing.exists());
    set(&mut app, &ctx, id, "output", json!(directory.path()));
    assert_eq!(crate::dialogs::confirm(&mut app, &ctx, id).unwrap_err(), "Choose a source folder.");
}

#[test]
fn run_dispatches_all_enabled_formats_with_their_own_dimensions() {
    let (mut app, ctx, id) = open();
    set(&mut app, &ctx, id, "source", json!("current"));
    let directory = tempfile::tempdir().unwrap();
    set(&mut app, &ctx, id, "output", json!(directory.path()));
    for (key, value) in [
        ("jpeg/resize", json!(true)),
        ("jpeg/width", json!(20)),
        ("jpeg/height", json!(20)),
        ("psd/enabled", json!(true)),
        ("psd/resize", json!(true)),
        ("psd/width", json!(10)),
        ("psd/height", json!(10)),
        ("tiff/enabled", json!(true)),
    ] {
        set(&mut app, &ctx, id, key, value);
    }
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let mut sizes: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let ext = path.extension().unwrap().to_str().unwrap().to_owned();
            let bytes = std::fs::read(&path).unwrap();
            let doc = photocraft_io::import(path.to_str().unwrap(), &bytes).unwrap().document;
            (ext, doc.size.width, doc.size.height)
        })
        .collect();
    sizes.sort();
    assert_eq!(sizes, [("jpg".into(), 20, 10), ("psd".into(), 10, 5), ("tif".into(), 40, 20)]);
}

#[test]
fn run_action_rows_count_only_while_ticked() {
    let row = |ticked: bool| json!({"output": "o", "runAction": ticked, "set": "Mine", "action": "Invert"}).as_object().unwrap().clone();
    let mut off = row(false);
    super::nest(&mut off);
    assert_eq!(Value::Object(off), json!({"output": "o"}), "an unticked Run Action sends no action");
    let mut on = row(true);
    super::nest(&mut on);
    assert_eq!(Value::Object(on), json!({"output": "o", "set": "Mine", "action": "Invert"}));
}

#[test]
fn ok_with_run_action_and_no_action_keeps_the_dialog() {
    let (mut app, ctx, id) = open();
    set(&mut app, &ctx, id, "runAction", json!(true));
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "there is no action to run");
    assert!(app.framework.dialogs.open_dialogs().iter().any(|d| d.id == id), "the dialog stays open");
}

/// The first pixel's red channel of the one JPEG a run wrote into `directory`.
fn written_red(directory: &std::path::Path) -> f32 {
    let path = std::fs::read_dir(directory).unwrap().next().unwrap().unwrap().path();
    let doc = photocraft_io::import(path.to_str().unwrap(), &std::fs::read(&path).unwrap()).unwrap().document;
    photocraft_compose::render(&doc, photocraft_geom::Rect::new(1, 1, 2, 2)).px[0][0]
}

#[test]
fn run_plays_the_ticked_action_and_only_then() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut reds = Vec::new();
    for ticked in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 40, "height": 20, "background": "#ff0000"})).unwrap();
        app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
        let ctx = app.ctx().clone();
        let reply = crate::menus::invoke(&mut app, &ctx, super::COMMAND, json!({})).unwrap();
        let want = reply["dialog"].as_str().unwrap().to_owned();
        let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).unwrap();
        set(&mut app, &ctx, id, "source", json!("current"));
        let directory = tempfile::tempdir().unwrap();
        set(&mut app, &ctx, id, "output", json!(directory.path()));
        if ticked {
            set(&mut app, &ctx, id, "runAction", json!(true));
        }
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        reds.push(written_red(directory.path()));
    }
    assert!(reds[0] > 0.8 && reds[1] < 0.2, "only the ticked run inverts the red image: {reds:?}");
}

#[test]
fn an_action_outside_any_set_runs_beside_actions_in_a_set() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 20, "background": "#ff0000"})).unwrap();
    let invert = || vec![ActionStep::new("image.adjustments.invert", json!({}))];
    app.session.actions_mut().list.push(Action::new("Invert", invert())).unwrap();
    app.session.actions_mut().list.push(Action { set: Some("Mine".into()), ..Action::new("Other", invert()) }).unwrap();
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, super::COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).unwrap();
    set(&mut app, &ctx, id, "source", json!("current"));
    let directory = tempfile::tempdir().unwrap();
    set(&mut app, &ctx, id, "output", json!(directory.path()));
    set(&mut app, &ctx, id, "runAction", json!(true));
    // The dialog starts on the first action, Invert, which is in no set.
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(written_red(directory.path()) < 0.2, "the ungrouped action ran");
}

#[test]
fn the_no_set_choice_sends_no_set() {
    let mut map = json!({"output": "o", "runAction": true, "set": "", "action": "Invert"}).as_object().unwrap().clone();
    super::nest(&mut map);
    assert_eq!(Value::Object(map), json!({"output": "o", "action": "Invert"}));
}
