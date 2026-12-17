use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

/// The app with one document and the Image Processor open.
fn open() -> (Box<PhotocraftApp>, egui::Context, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    let (ctx, id) = open_dialog(&mut app);
    (app, ctx, id)
}

fn open_dialog(app: &mut PhotocraftApp) -> (egui::Context, DialogId) {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, super::COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    (ctx, id)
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
fn run_dispatches_all_enabled_formats_with_their_own_dimensions() {
    let (mut app, ctx, id) = open();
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
fn changing_set_limits_the_hosted_action_row_and_runs_its_choice() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 20, "background": "#ff0000"})).unwrap();
    let list = &mut app.session.actions_mut().list;
    list.push(Action { set: Some("First".into()), ..Action::new("Leave red", Vec::new()) }).unwrap();
    list.new_set("Empty").unwrap();
    list.push(Action { set: Some("Second".into()), ..Action::new("Invert red", vec![ActionStep::new("image.adjustments.invert", json!({}))]) }).unwrap();
    let (ctx, id) = open_dialog(&mut app);
    let output = tempfile::tempdir().unwrap();
    set(&mut app, &ctx, id, "output", json!(output.path()));
    set(&mut app, &ctx, id, "runAction", json!(true));
    set(&mut app, &ctx, id, "set", json!("Second"));
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "action", json!("Leave red")).is_err(), "an action from the previous set must not be offered");
    set(&mut app, &ctx, id, "set", json!("Empty"));
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "action", json!("Invert red")).is_err(), "an empty set offers no action");
    set(&mut app, &ctx, id, "set", json!("Second"));
    set(&mut app, &ctx, id, "action", json!("Invert red"));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(written_red(output.path()) < 0.2, "the chosen set's action inverts the export");
}

#[test]
fn action_rows_keep_duplicates_in_panel_order_with_distinct_targets() {
    use craft::ui::patterns::form_dialogs::{DialogFields, ParamKind};
    use photocraft_engine::actions_cmds::Action;

    let make = |set: &str, name: &str| Action { set: Some(set.into()), ..Action::new(name, Vec::new()) };
    // The picker receives library rows. The pinned SDK currently renames repeats on import, so supply repeated rows here.
    let long = "A deliberately long action name for the Image Processor";
    let long_set = "A deliberately long set name for the Image Processor";
    let choices = super::ActionChoices::from_actions(
        7,
        vec![long_set, "Other"],
        &[make(long_set, "Repeat"), make("Other", "Elsewhere"), make(long_set, long), make(long_set, "Repeat")],
    );
    let mut fields = DialogFields::new();
    let rows = choices.rows(&mut fields);
    let options = |ix: usize| match &rows[ix].kind {
        ParamKind::Choice { options, .. } => options.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect::<Vec<_>>(),
        other => panic!("expected a choice row, got {other:?}"),
    };
    assert_eq!(options(2).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [long_set, "Other"]);
    assert!(options(2)[0].1.ends_with("..."));
    let action_options = options(3);
    assert_eq!(action_options.iter().map(|(_, label)| *label).collect::<Vec<_>>(), ["Repeat", "A deliberately long acti...", "Repeat"]);
    assert_ne!(action_options[0].0, action_options[2].0);
    let mut map = json!({"runAction": true, "set": long_set, "action": action_options[2].0}).as_object().unwrap().clone();
    super::nest(&mut map);
    assert_eq!(Value::Object(map), json!({"action": 3}), "the second Repeat addresses its own library slot");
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
