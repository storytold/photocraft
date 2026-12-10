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
