//! Content Credentials on a document (#16838): only Save and Save As of a file other than
//! `.pcraft` say they could not be attached; Save a Copy and exports stay as they were.

use crate::{PhotocraftApp, Services};
use photocraft_engine::Session;
use serde_json::{Value, json};

/// The app over the desktop exporter, which takes the save's options (`ExportSettings::io_options`).
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(
        Session::new(),
        Services {
            export: Some(Box::new(|doc, path, settings| {
                photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
            })),
            write: Some(Box::new(|_, _| Ok(()))),
            automation_write: Some(Box::new(|_, _| Ok(()))),
            ..Default::default()
        },
    );
    app.run("prefs.set", json!({"path": "historyLog.contentCredentials.document", "value": "all"})).unwrap();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-1"})).unwrap();
    assert!(app.session.active().unwrap().doc.content_credentials);
    app
}

fn says_not_attached(r: &Value) -> bool {
    r["warnings"].as_array().unwrap().iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED)
}

#[test]
fn a_save_of_a_png_with_credentials_on_says_they_could_not_be_attached() {
    let mut app = app();
    assert!(app.save_settings().document_save);
    let r = app.save_automation(Some("credentials.png".into())).unwrap();
    assert!(says_not_attached(&r), "{r}");
}

#[test]
fn a_pcraft_save_keeps_the_credentials_and_says_nothing() {
    let mut app = app();
    let r = app.save_automation(Some("credentials.pcraft".into())).unwrap();
    assert!(!says_not_attached(&r), "{r}");
}

#[test]
fn an_export_with_credentials_on_carries_no_warning() {
    let mut app = app();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exported.png").to_string_lossy().into_owned();
    let r = app.run("file.export.quickExport", json!({"path": path})).unwrap();
    assert!(!says_not_attached(&r), "{r}");
    // Export As's settings are not a save's either.
    assert!(!crate::ExportSettings::default().io_options().document_save);
}

#[test]
fn save_a_copy_with_credentials_on_carries_no_warning() {
    let mut app = app();
    let doc = app.session.active().unwrap().doc.clone();
    let r = crate::view_cmds::write_copy(&mut app, &doc, "credentials copy.png", crate::FormatChoices::default()).unwrap();
    assert!(!says_not_attached(&r), "{r}");
    // A Save a Copy waiting on a format prompt (JPEG, TIFF, Targa, DDS Options) writes with the
    // same settings; Save As and Save waiting on one still warn.
    let id = app.session.active().unwrap().doc.id;
    let parked = |record| crate::format_prompts::ParkedSave {
        doc: id,
        path: "credentials.tga".into(),
        copy: record == "file.saveACopy",
        record,
        format: crate::format_prompts::ParkedFormat::Targa,
    };
    assert!(!parked("file.saveACopy").settings(&mut app).document_save);
    assert!(parked("file.saveAs").settings(&mut app).document_save);
    assert!(parked("file.save").settings(&mut app).document_save);
}

/// `app.save` as the control channel takes it.
fn app_save(app: &mut PhotocraftApp, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = crate::control::ControlRequest::new("app.save", params);
    match crate::control::handle(app, &ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("app.save: expected an immediate reply"),
    }
}

/// The MCP bridge's `doc_export` reaches `app.save` with `documentSave: false`: an export, which says nothing about
/// the credentials, as headless `doc_export` does. `doc_save` sends nothing and stays a document save.
#[test]
fn app_save_with_document_save_false_is_an_export() {
    let mut app = app();
    let saved = app_save(&mut app, json!({"path": "saved.png"}));
    assert!(says_not_attached(&saved["result"]), "{saved}");
    let saved = app_save(&mut app, json!({"path": "saved again.png", "documentSave": true}));
    assert!(says_not_attached(&saved["result"]), "{saved}");
    let exported = app_save(&mut app, json!({"path": "exported.png", "documentSave": false}));
    assert_eq!(exported["result"]["path"], "exported.png", "{exported}");
    assert!(!says_not_attached(&exported["result"]), "{exported}");
    let bad = app_save(&mut app, json!({"path": "bad.png", "documentSave": "no"}));
    assert!(bad["error"].as_str().is_some_and(|e| e.contains("documentSave")), "{bad}");
}

/// Only `.pcraft` stores the setting, so a save to anything else is a copy: the document takes no file and stays
/// unsaved, also a single plain layer that a flat file would otherwise hold.
#[test]
fn only_a_pcraft_save_leaves_a_document_with_credentials_on_saved() {
    for name in ["a.psd", "a.psb", "a.ora", "a.tif", "a.png"] {
        for automation in [false, true] {
            let mut app = app();
            app.run("layer.new.layer", json!({})).unwrap();
            if name == "a.png" {
                app.run("edit.undo", json!({})).unwrap();
            }
            let saved = if automation {
                app.save_automation(Some(name.into())).unwrap()
            } else {
                // A TIFF would ask for its options and write only once answered.
                let choices = crate::FormatChoices { tiff: Some(Default::default()), ..Default::default() };
                app.save_as_with(Some(name.into()), choices).unwrap()
            };
            assert!(says_not_attached(&saved), "{name}, automation {automation}: written, {saved}");
            let st = app.session.active().unwrap();
            assert!(st.is_dirty() && st.path.is_none(), "{name}, automation {automation}: {:?}", st.path);
        }
    }
    let mut app = app();
    app.save_as(Some("a.pcraft".into())).unwrap();
    let st = app.session.active().unwrap();
    assert!(!st.is_dirty() && st.path.as_deref() == Some("a.pcraft"));
}

/// A recorded Save replays on the document's own flat file only while it holds the document, as File › Save does:
/// with the credentials on it is refused, instead of writing a copy over the file without asking.
#[test]
fn a_replayed_save_does_not_write_over_a_flat_file_with_credentials_on() {
    let mut app = app();
    app.run("file.setContentCredentials", json!({"enabled": false})).unwrap();
    app.save_as(Some("flat.png".into())).unwrap();
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("flat.png"));
    assert!(app.replay_save("file.save", &json!({})).is_ok(), "without the credentials the flat file is written back");
    app.run("file.setContentCredentials", json!({"enabled": true})).unwrap();
    let error = app.replay_save("file.save", &json!({})).unwrap_err();
    assert!(error.contains("with Content Credentials on only .pcraft"), "{error}");
}

/// A save waiting on its format options has decided whether it is a copy from the setting, so the setting stays
/// as it was until the options are answered or canceled.
#[test]
fn the_credentials_stay_while_a_save_waits_on_its_format_options() {
    let mut app = app();
    crate::tiff_options_ui::park(&mut app, "a.tif".into(), true, "file.saveAs").unwrap();
    let error = app.run("file.setContentCredentials", json!({"enabled": false})).unwrap_err();
    assert!(error.contains("Answer the TIFF"), "{error}");
    assert!(app.session.active().unwrap().doc.content_credentials);
}

/// An action step plays engine commands directly, so a recorded switch is refused too while a save waits on its options.
#[test]
fn a_played_action_cannot_switch_the_credentials_while_a_save_waits_on_its_format_options() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut app = app();
    let step = ActionStep::new("file.setContentCredentials", json!({"enabled": false}));
    app.session.actions_mut().list.push(Action::new("Off", vec![step])).unwrap();
    crate::tiff_options_ui::park(&mut app, "a.tif".into(), true, "file.saveAs").unwrap();
    let _ = app.run("actions.play", json!({"action": "Off"}));
    assert!(app.session.active().unwrap().doc.content_credentials, "refused while the options wait");
    app.parked_save = None;
    app.run("actions.play", json!({"action": "Off"})).unwrap();
    assert!(!app.session.active().unwrap().doc.content_credentials, "played once nothing waits");
}

/// File › Save writes a flat file straight back only while it holds the document: switching the credentials on
/// ends that, and Save asks for a name instead.
#[test]
fn credentials_end_saving_a_flat_file_in_place() {
    let mut app = app();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(!crate::saves_flat_in_place(&doc, "a.png"));
    app.run("file.setContentCredentials", json!({"enabled": false})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(crate::saves_flat_in_place(&doc, "a.png"));
}
