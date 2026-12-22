//! #16840: Content Credentials (Beta): Export As Options. The preference (`historyLog.contentCredentials.export`,
//! `none` or `attach`, no cloud choice), its group on the History & Content Credentials page, and Export As following
//! it on a document with Content Credentials on: Attach to file on a JPG or PNG says the credentials could not be
//! attached (no C2PA writer yet, #1050), None and other formats export as before, and Cancel changes nothing.

use std::sync::{Arc, Mutex};

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::*;

const NOT_ATTACHED: &str = photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED_TO_EXPORT;

// ---- the preference ----

fn session() -> photocraft_engine::Session {
    photocraft_engine::Session::new()
}

fn export_pref(s: &mut photocraft_engine::Session) -> Value {
    s.prefs().get("historyLog.contentCredentials.export").unwrap()
}

fn set_export(s: &mut photocraft_engine::Session, value: Value) -> Result<Value, String> {
    s.execute("prefs.set", json!({"path": "historyLog.contentCredentials.export", "value": value})).map_err(|e| e.to_string())
}

#[test]
fn the_export_preference_is_none_by_default_and_takes_attach() {
    let mut s = session();
    assert_eq!(export_pref(&mut s), json!("none"));
    set_export(&mut s, json!("attach")).unwrap();
    assert_eq!(export_pref(&mut s), json!("attach"));
    set_export(&mut s, json!("none")).unwrap();
    assert_eq!(export_pref(&mut s), json!("none"));
    // The Document Settings values beside it are untouched.
    assert_eq!(s.prefs().get("historyLog.contentCredentials.document").unwrap(), json!("none"));
    assert_eq!(s.prefs().get("historyLog.contentCredentials.askWhenOpening").unwrap(), json!(true));
}

#[test]
fn an_unknown_export_value_is_an_error_that_changes_nothing() {
    let mut s = session();
    set_export(&mut s, json!("attach")).unwrap();
    // `cloud` and `local` are the reference's stored values: no cloud here, and Attach to file is `attach`.
    for bad in [json!("cloud"), json!("local"), json!("publish"), json!(""), json!(2), json!(null), json!(["attach"]), json!(true)] {
        assert!(set_export(&mut s, bad.clone()).is_err(), "{bad}");
        assert_eq!(export_pref(&mut s), json!("attach"), "{bad}");
    }
    // The values Export As accepts are the same two.
    assert_eq!(CONTENT_CREDENTIALS, ["none", "attach"]);
}

#[test]
fn reset_section_and_older_saved_preferences_give_none() {
    let mut s = session();
    set_export(&mut s, json!("attach")).unwrap();
    s.execute("prefs.reset", json!({"path": "historyLog"})).unwrap();
    assert_eq!(export_pref(&mut s), json!("none"));
    // Saved preferences from before the value load the default, and the value round-trips.
    let old: photocraft_engine::prefs::ContentCredentials = serde_json::from_value(json!({"document": "all", "askWhenOpening": false})).unwrap();
    assert_eq!(old.export, photocraft_engine::prefs::CredentialsExport::None);
    let attach = photocraft_engine::prefs::ContentCredentials { export: photocraft_engine::prefs::CredentialsExport::Attach, ..old };
    let back: photocraft_engine::prefs::ContentCredentials = serde_json::from_value(serde_json::to_value(&attach).unwrap()).unwrap();
    assert_eq!(back, attach);
}

// ---- Export As ----

/// Every export's warnings and bytes, as the desktop exporter gives them.
type Written = Arc<Mutex<Vec<(String, Vec<u8>, Vec<String>)>>>;

/// An app over the real exporter with a 4 × 4 document whose Content Credentials are `on` and the Export As Options
/// preference `export`.
fn app_with(on: bool, export: &str) -> (Box<PhotocraftApp>, Written) {
    let written: Written = Arc::default();
    let log = written.clone();
    let services = crate::Services {
        export: Some(Box::new(move |doc, path, settings| {
            let r = photocraft_io::export(doc, path, &settings.io_options()).map_err(|e| e.to_string())?;
            log.lock().unwrap().push((path.to_string(), r.bytes.clone(), r.warnings.clone()));
            Ok((r.bytes, r.warnings))
        })),
        write: Some(Box::new(|_, _| Ok(()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("prefs.set", json!({"path": "historyLog.contentCredentials.document", "value": if on { "all" } else { "none" }})).unwrap();
    app.run("prefs.set", json!({"path": "historyLog.contentCredentials.export", "value": export})).unwrap();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "credentials"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.content_credentials, on);
    (app, written)
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

/// Opens Export As, picks `format` and exports through the dialog's OK. Returns the export's warnings, its bytes and
/// the recorded Export As step.
fn export_as(on: bool, pref: &str, format: &str) -> (Vec<String>, Vec<u8>, Value) {
    let (app, written) = app_with(on, pref);
    let mut h = harness(app);
    let id = open(h.state_mut()).unwrap();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "format", json!(format)).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "path", json!(format!("/out/credentials.{format}"))).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("OK is enabled");
    h.run_steps(3);
    let target = format!("/out/credentials.{format}");
    // The preview's size estimate goes through the exporter too; the file is the one written at the target.
    let (_, bytes, warnings) = written.lock().unwrap().iter().rev().find(|(path, ..)| *path == target).cloned().expect("Export As wrote a file");
    let step = h.state().session.journal.iter().rev().find(|(id, _)| id == COMMAND).map(|(_, step)| step.clone()).expect("a recorded step");
    (warnings, bytes, step)
}

#[test]
fn attach_to_file_on_a_png_or_jpg_says_the_credentials_could_not_be_attached() {
    for format in ["png", "jpg"] {
        let (warnings, bytes, step) = export_as(true, "attach", format);
        assert!(warnings.iter().any(|w| w == NOT_ATTACHED), "{format}: {warnings:?}");
        assert!(!bytes.is_empty(), "{format}: the file is still written");
        assert_eq!(step["contentCredentials"], json!("attach"), "{format}");
    }
}

#[test]
fn none_exports_exactly_as_with_credentials_off() {
    for format in ["png", "jpg"] {
        let (warnings, bytes, step) = export_as(true, "none", format);
        assert!(!warnings.iter().any(|w| w == NOT_ATTACHED), "{format}: {warnings:?}");
        assert_eq!(step["contentCredentials"], json!("none"));
        let (off_warnings, off_bytes, off_step) = export_as(false, "none", format);
        assert_eq!((warnings, bytes), (off_warnings, off_bytes), "{format}: same file and warnings as a document without them");
        assert!(off_step.get("contentCredentials").is_none(), "a document without them records the step as before: {off_step}");
    }
}

#[test]
fn a_document_with_credentials_off_ignores_attach() {
    let (warnings, _, step) = export_as(false, "attach", "png");
    assert!(!warnings.iter().any(|w| w == NOT_ATTACHED), "{warnings:?}");
    assert!(step.get("contentCredentials").is_none(), "{step}");
}

#[test]
fn other_formats_carry_no_credentials_and_no_warning() {
    for format in ["webp", "tif", "tga"] {
        let (warnings, _, _) = export_as(true, "attach", format);
        assert!(!warnings.iter().any(|w| w == NOT_ATTACHED), "{format}: {warnings:?}");
    }
}

#[test]
fn cancel_in_export_as_leaves_the_preference_unchanged() {
    for pref in ["none", "attach"] {
        let (app, written) = app_with(true, pref);
        let mut h = harness(app);
        let id = open(h.state_mut()).unwrap();
        h.run_steps(2);
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "format", json!("jpg")).unwrap();
        h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
        h.run_steps(3);
        assert!(!written.lock().unwrap().iter().any(|(path, ..)| path.starts_with("/out/")), "nothing exported");
        assert_eq!(h.state().session.prefs().get("historyLog.contentCredentials.export").unwrap(), json!(pref));
    }
}

#[test]
fn a_replayed_step_follows_its_choice_and_the_documents_flag() {
    let (mut app, _) = app_with(true, "none");
    let warned = |r: &Value| r["warnings"].as_array().unwrap().iter().any(|w| w == NOT_ATTACHED);
    let r = replay(&mut app, &json!({"path": "/out/a.png", "format": "png", "contentCredentials": "attach"})).unwrap();
    assert!(warned(&r), "{r}");
    let r = replay(&mut app, &json!({"path": "/out/a.png", "format": "png", "contentCredentials": "none"})).unwrap();
    assert!(!warned(&r), "{r}");
    for bad in [json!("cloud"), json!("local"), json!(1), json!(null)] {
        let e = replay(&mut app, &json!({"path": "/out/a.png", "format": "png", "contentCredentials": bad})).unwrap_err();
        assert!(e.contains("contentCredentials"), "{e}");
    }
    // A document with Content Credentials off has nothing to attach.
    let (mut off, _) = app_with(false, "attach");
    let r = replay(&mut off, &json!({"path": "/out/a.png", "format": "png", "contentCredentials": "attach"})).unwrap();
    assert!(!warned(&r), "{r}");
}

// ---- the group on the History & Content Credentials page ----

const GROUP: &str = "Content Credentials (Beta): Export As Options";
const NONE: &str = "None";
const ATTACH: &str = "Attach to file (JPG & PNG)";
const NOTE: &str = "Default Export As options are only available on documents with Content Credentials enabled.";
const DESCRIPTION_START: &str = "When exporting an image as a JPG or PNG using Export As, Attach to file asks for Content Credentials";
const DESCRIPTION_NONE: &str = "With None, Export As writes no Content Credentials and gives no warning about them.";

type Window = Harness<'static, Box<PhotocraftApp>>;

fn window(document: &str, export: &str) -> Window {
    let (document, export) = (document.to_string(), export.to_string());
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1100.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        let values = json!({
            "interface.language": "en",
            "interface.showTooltips": true,
            "historyLog.contentCredentials.document": document,
            "historyLog.contentCredentials.export": export,
        });
        app.run("prefs.set", json!({"values": values})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "historyLog");
        app
    });
    h.run_steps(5);
    h
}

/// The Export As Options radio `label`: (checked, enabled).
fn radio(h: &Window, label: &str) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, label);
    let node = node.accesskit_node();
    (node.toggled() == Some(Toggled::True), !node.is_disabled())
}

fn stored_export(h: &Window) -> Value {
    h.state().session.prefs().get("historyLog.contentCredentials.export").unwrap()
}

fn description_shown(h: &Window) -> bool {
    let boxed = h.get_by_role_and_label(Role::Group, "Description");
    boxed.query_by_label_contains(DESCRIPTION_START).is_some() && boxed.query_by_label(DESCRIPTION_NONE).is_some()
}

/// The text shown while the pointer is on an Export As Options radio.
fn description_text(h: &Window) -> String {
    let boxed = h.get_by_role_and_label(Role::Group, "Description");
    [DESCRIPTION_START, DESCRIPTION_NONE]
        .into_iter()
        .filter_map(|start| boxed.query_by_label_contains(start).and_then(|node| node.accesskit_node().label()))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_group_shows_none_and_attach_with_their_tooltips_and_the_note() {
    let h = window("none", "none");
    let group = h.get_by_role_and_label(Role::Group, GROUP);
    for (label, tooltip) in [(NONE, "Choose publish settings when exporting Content Credentials"), (ATTACH, "Save Content Credentials only at the file level")]
    {
        let radio = group.get_by_role_and_label(Role::RadioButton, label);
        assert_eq!(radio.accesskit_node().description().as_deref(), Some(tooltip), "{label}");
    }
    assert!(group.query_by_label(NOTE).is_some(), "the note right of the radios");
    assert!(group.query_by_label_contains("cloud").is_none(), "no Publish to Content Credentials cloud radio");
    assert_eq!(radio(&h, NONE), (true, true), "None is selected by default");
    assert_eq!(radio(&h, ATTACH), (false, true));
}

#[test]
fn the_radios_stay_enabled_whatever_the_document_setting() {
    for document in ["none", "saved", "all"] {
        for (export, label) in [("none", NONE), ("attach", ATTACH)] {
            let h = window(document, export);
            assert_eq!(radio(&h, label), (true, true), "{document}/{export}");
            let other = if label == NONE { ATTACH } else { NONE };
            assert_eq!(radio(&h, other), (false, true), "{document}/{export}");
        }
    }
}

/// Keyboard users see the export text too: it fills the Description box while an Export As Options radio has keyboard
/// focus, with the pointer elsewhere, and leaves it when the focus moves on.
#[test]
fn focusing_a_radio_fills_the_description_box_with_the_export_text() {
    for label in [NONE, ATTACH] {
        let mut h = window("none", "none");
        h.hover_at(egui::pos2(2.0, 1098.0));
        h.run_steps(3);
        assert!(!description_shown(&h), "empty before {label} has focus");
        h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, label).focus();
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, label).is_focused(), "{label} has focus");
        assert!(description_shown(&h), "focus on {label}");
        h.get_by_label("Cancel").focus();
        h.run_steps(3);
        assert!(!description_shown(&h), "focus left {label}");
    }
}

#[test]
fn hovering_a_radio_fills_the_description_box_with_the_export_text() {
    let mut h = window("none", "none");
    h.hover_at(egui::pos2(2.0, 1098.0));
    h.run_steps(3);
    assert!(!description_shown(&h), "empty while the pointer is elsewhere");
    for label in [NONE, ATTACH] {
        let pos = h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, label).rect().center();
        h.hover_at(pos);
        h.run_steps(3);
        assert!(description_shown(&h), "{label}");
        // Attach only warns: the text promises no cloud and no automatic credentials, which PhotoCraft doesn't have.
        let text = description_text(&h);
        assert!(text.contains("cannot write Content Credentials yet") && text.contains("warning"), "{text}");
        assert!(!text.contains("cloud") && !text.contains("generative AI"), "{text}");
    }
}

#[test]
fn ok_stores_the_choice_and_cancel_leaves_it_unchanged() {
    let mut h = window("none", "none");
    h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, ATTACH).click();
    h.run_steps(4);
    assert_eq!(radio(&h, ATTACH), (true, true));
    assert_eq!(stored_export(&h), json!("none"), "nothing is written before OK");
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(stored_export(&h), json!("none"), "Cancel");

    let mut h = window("saved", "none");
    h.get_by_role_and_label(Role::Group, GROUP).get_by_role_and_label(Role::RadioButton, ATTACH).click();
    h.run_steps(4);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(stored_export(&h), json!("attach"), "OK");
    crate::prefs_ui::open_preferences(h.state_mut(), "historyLog");
    h.run_steps(5);
    assert_eq!(radio(&h, ATTACH), (true, true), "the reopened page shows it");
}
