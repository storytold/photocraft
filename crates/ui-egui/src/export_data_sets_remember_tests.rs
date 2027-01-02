//! #13765: Data Sets as Files recalls only the last completed export, across dialogs and sessions.

use super::{DATA_SETS, DATA_SETS_MACINTOSH, DATA_SETS_UNIX, DATA_SETS_WINDOWS, remembered_data_sets_fields};
use crate::PhotocraftApp;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, Param};
use photocraft_engine::{Session, prefs::SavedPrefsExt};
use serde_json::{Value, json};
use std::path::Path;

fn document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Set One", "values": []}, {"name": "Set Two", "values": []}]})).unwrap();
    app.sync_views();
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, DATA_SETS, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    crate::dialogs::testing::show(app);
    id
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap()
}

fn expect_settings(app: &PhotocraftApp, id: DialogId, dir: &Path) {
    let fields = fields(app, id);
    assert_eq!(fields["dir"], json!(dir));
    assert_eq!(fields["naming"], json!("Proof {name}"));
    assert_eq!(fields["extension"], json!(".PSD"));
    assert_eq!(fields[DATA_SETS_MACINTOSH], json!(true));
    assert_eq!(fields[DATA_SETS_UNIX], json!(true));
    assert_eq!(fields[DATA_SETS_WINDOWS], json!(true));
}

#[test]
fn completed_export_reopens_across_sessions_and_cancel_or_failure_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    document(&mut app);
    let id = open(&mut app);
    assert_eq!(fields(&app, id)["dir"], json!(""));
    set(&mut app, id, "dir", json!(dir.path()));
    set(&mut app, id, "naming", json!("Proof {name}"));
    set(&mut app, id, "extension", json!(".PSD"));
    set(&mut app, id, DATA_SETS_MACINTOSH, json!(true));
    set(&mut app, id, DATA_SETS_UNIX, json!(true));
    if !cfg!(windows) {
        set(&mut app, id, DATA_SETS_WINDOWS, json!(true));
    }
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(dir.path().join("Proof-Set-One.PSD").is_file());
    assert!(dir.path().join("Proof-Set-Two.PSD").is_file());

    let id = open(&mut app);
    expect_settings(&app, id, dir.path());
    set(&mut app, id, "naming", json!("Canceled {name}"));
    set(&mut app, id, DATA_SETS_UNIX, json!(false));
    // Cancel and Escape share this path.
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    let id = open(&mut app);
    expect_settings(&app, id, dir.path());
    // A regular file cannot hold the exported PSDs.
    set(&mut app, id, "dir", json!(dir.path().join("Proof-Set-One.PSD")));
    set(&mut app, id, "extension", json!(".psd"));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(app.ui.status_error);
    let id = open(&mut app);
    expect_settings(&app, id, dir.path());
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    // Exercise settings serialization and the startup migration in the new app.
    let mut session = Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    let mut restarted = PhotocraftApp::new(session, Default::default());
    document(&mut restarted);
    let id = open(&mut restarted);
    expect_settings(&restarted, id, dir.path());
}

#[test]
fn corrupt_or_removed_values_reopen_at_defaults() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    document(&mut app);
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(
            DATA_SETS.into(),
            json!({
                "dir": 42, "naming": false, "extension": ".invalid",
                DATA_SETS_MACINTOSH: "yes", DATA_SETS_UNIX: 5, DATA_SETS_WINDOWS: "wrong",
                "dataSets": ["Removed"], "format": "png", "missingImage": "skip"
            }),
        );
    });
    let id = open(&mut app);
    let opened = fields(&app, id);
    assert_eq!(opened["dir"], json!(""));
    assert_eq!(opened["naming"], json!("{name}"));
    assert_eq!(opened["extension"], json!(".psd"));
    assert_eq!(opened[DATA_SETS_MACINTOSH], json!(false));
    assert_eq!(opened[DATA_SETS_UNIX], json!(false));
    assert_eq!(opened[DATA_SETS_WINDOWS], json!(cfg!(windows)));
    assert!(opened.get("format").is_none() && opened.get("missingImage").is_none() && opened.get("dataSets").is_none());
}

#[test]
fn selected_set_is_recalled_only_when_the_row_and_named_set_exist() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    document(&mut app);
    // #16244 supplies a custom row with this one-element-array contract.
    let row = Param::custom("dataSets", "Data Sets", |ui, _, _| ui.label("Data Sets"));
    for (saved, expected) in [(json!(["Set Two"]), Some(FieldValue::Json(json!(["Set Two"])))), (json!(["Removed"]), None), (json!("Set Two"), None)] {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(DATA_SETS.into(), json!({"dataSets": saved}));
        });
        let fields = remembered_data_sets_fields(&app, std::slice::from_ref(&row));
        assert_eq!(fields.get("dataSets"), expected.as_ref());
        assert!(remembered_data_sets_fields(&app, &[]).get("dataSets").is_none());
    }
}

#[test]
fn missing_image_question_commits_memory_only_when_export_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    document(&mut app);
    app.run("layer.new.layer", json!({"name": "photo"})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("image.variables.define", json!({"defs": [{"name": "photo", "layer": layer, "type": "pixelReplacement"}]})).unwrap();
    let png = photocraft_io::export(&app.session.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    let replacement = dir.path().join("ok.png");
    std::fs::write(&replacement, png).unwrap();
    app.run(
        "image.variables.dataSets",
        json!({"dataSets": [
            {"name": "Missing", "values": [{"variable": "photo", "kind": "pixels", "value": dir.path().join("missing.png")}]},
            {"name": "Remaining", "values": [{"variable": "photo", "kind": "pixels", "value": replacement}]}
        ]}),
    )
    .unwrap();
    for proceed in [false, true] {
        let id = open(&mut app);
        set(&mut app, id, "dir", json!(dir.path()));
        set(&mut app, id, "naming", json!("Resumed {name}"));
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        let question = crate::dialogs::alerts::prompt_tagged::<super::DataSetsMissingImage>(&app).unwrap();
        assert!(!app.session.prefs().dialogs.contains_key(DATA_SETS));
        if !proceed {
            set(&mut app, question, "choice", json!("cancel"));
        }
        crate::dialogs::testing::confirm(&mut app, question).unwrap();
        assert_eq!(app.session.prefs().dialogs.contains_key(DATA_SETS), proceed);
    }
    assert!(dir.path().join("Resumed Remaining.psd").is_file());
    let id = open(&mut app);
    assert_eq!(fields(&app, id)["naming"], json!("Resumed {name}"));
}
