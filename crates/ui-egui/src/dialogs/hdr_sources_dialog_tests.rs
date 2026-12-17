//! #14010: File › Automate › Merge to HDR Pro opens the reference application's source dialog: Use: Files / Folder,
//! the file list with Browse…, Remove and Add Open Files, and the align box; OK and the box need two files. Its OK
//! hands the list to the settings form as `paths`, and sources of different sizes are refused with the measured text.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::{EngineError, error::AutomationErrorCode};
use serde_json::json;

use super::*;

const ALIGN_LABEL: &str = "Attempt to Automatically Align Source Images";

/// A fresh folder for `tag` with a `w`×`h` PNG per `(name, grey)`, and the files' paths.
fn pngs(tag: &str, files: &[(&str, u8)], w: u32, h: u32) -> (String, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("photocraft-hdr-sources-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paths = files
        .iter()
        .map(|(name, grey)| {
            let mut s = photocraft_engine::Session::new();
            let colour = [f64::from(*grey) / 255.0; 3];
            s.execute("file.new", json!({"width": w, "height": h, "background": "backgroundColor", "backgroundColor": colour})).unwrap();
            let p = dir.join(name).to_string_lossy().into_owned();
            s.execute("file.saveACopy", json!({"path": p})).unwrap();
            p
        })
        .collect();
    (dir.to_string_lossy().into_owned(), paths)
}

/// An app whose file dialogs answer `answers` in order.
fn app_answering(answers: impl IntoIterator<Item = Picked>) -> Box<PhotocraftApp> {
    let files = Arc::new(ScriptedFiles::answering(answers));
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() })
}

/// Invokes the menu item and returns the dialog it opened, after one pass.
fn open_from_menu(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, COMMAND, Value::Null).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    crate::dialogs::testing::show(app);
    id
}

fn values(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

fn key_of(app: &PhotocraftApp, id: DialogId) -> String {
    StackDialog::key(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a parameter dialog")).unwrap_or_default().to_owned()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    crate::dialogs::testing::show(app);
}

fn act(app: &mut PhotocraftApp, id: DialogId, action: &str) {
    let ctx = app.ctx().clone();
    footer(app, &ctx, id, action);
    app.poll_file_dialog();
    crate::dialogs::testing::show(app);
}

fn alert_message(app: &PhotocraftApp) -> Option<String> {
    app.framework.dialogs.get::<HostedAlert>().and_then(|alert| alert.json_fields()).and_then(|f| f["message"].as_str().map(str::to_owned))
}

fn names(list: &[String]) -> Vec<String> {
    list.iter().map(|p| file_name(Path::new(p))).collect()
}

#[test]
fn the_menu_item_opens_the_source_dialog_with_an_empty_files_list() {
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    assert_eq!(key_of(&app, id), KEY, "the source dialog, not the settings form");
    let fields = values(&app, id);
    assert_eq!(fields.text(USE), Some("files"), "Use: Files by default");
    assert!(files(&fields).is_empty(), "the list starts empty");
    assert_eq!(fields.bool(ALIGN), Some(true), "align is on");
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "OK needs two files");
}

#[test]
fn browse_appends_picked_files_in_pick_order_and_skips_listed_ones() {
    let (_, p) = pngs("browse", &[("c.png", 10), ("a.png", 20), ("b.png", 30)], 8, 6);
    let mut app =
        app_answering([Picked::Paths(vec![PathBuf::from(&p[0]), PathBuf::from(&p[1])]), Picked::Paths(vec![PathBuf::from(&p[1]), PathBuf::from(&p[2])])]);
    let id = open_from_menu(&mut app);
    act(&mut app, id, BROWSE);
    assert_eq!(names(&files(&values(&app, id))), ["c.png", "a.png"], "pick order, not name order");
    act(&mut app, id, BROWSE);
    assert_eq!(names(&files(&values(&app, id))), ["c.png", "a.png", "b.png"], "a file already listed is skipped");
}

#[test]
fn browse_in_folder_mode_appends_the_folders_images_by_name_and_keeps_the_list_across_modes() {
    let (dir, p) = pngs("folder", &[("b.png", 10), ("a.png", 20), ("c.png", 30)], 8, 6);
    let mut app = app_answering([Picked::Paths(vec![PathBuf::from(&p[2])]), Picked::Paths(vec![PathBuf::from(&dir)])]);
    let id = open_from_menu(&mut app);
    act(&mut app, id, BROWSE);
    set(&mut app, id, USE, json!("folder"));
    assert_eq!(names(&files(&values(&app, id))), ["c.png"], "switching the mode keeps the list");
    act(&mut app, id, BROWSE);
    assert_eq!(names(&files(&values(&app, id))), ["c.png", "a.png", "b.png"], "the folder's files by name, c.png not twice");
    set(&mut app, id, USE, json!("files"));
    assert_eq!(files(&values(&app, id)).len(), 3, "back to Files keeps the list");
}

#[test]
fn browse_answered_with_file_contents_is_reported_not_silently_dropped() {
    let mut app = app_answering([Picked::Contents(vec![("a.png".into(), vec![1]), ("b.png".into(), vec![2])])]);
    let id = open_from_menu(&mut app);
    act(&mut app, id, BROWSE);
    assert!(files(&values(&app, id)).is_empty(), "contents have no path to list");
    assert!(app.ui.status_error, "the error is shown: {}", app.ui.status);
    assert!(app.ui.status.contains(CONTENTS), "{}", app.ui.status);
}

/// A document as if opened from `path`, then saved (`clean`) or edited since.
fn opened(app: &mut PhotocraftApp, path: &str, clean: bool) {
    app.run("file.new", json!({"width": 8, "height": 6})).unwrap();
    let st = app.session.active_mut().unwrap();
    st.path = Some(path.to_owned());
    st.saved_revision = if clean { st.revision } else { st.revision.wrapping_add(1) };
}

#[test]
fn a_folder_that_cannot_be_read_is_reported_not_silently_empty() {
    let missing = std::env::temp_dir().join(format!("photocraft-hdr-sources-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&missing);
    let mut app = app_answering([Picked::Paths(vec![missing])]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, USE, json!("folder"));
    act(&mut app, id, BROWSE);
    assert!(files(&values(&app, id)).is_empty());
    assert!(app.ui.status_error, "the error is shown: {}", app.ui.status);
}

#[test]
fn add_open_files_adds_saved_documents_and_alerts_for_new_or_modified_ones() {
    let (_, p) = pngs("open", &[("saved.png", 40), ("edited.png", 80)], 8, 6);
    let mut app = app_answering([]);
    opened(&mut app, &p[0], true);
    opened(&mut app, &p[1], false);
    app.run("file.new", json!({"width": 8, "height": 6})).unwrap();
    let id = open_from_menu(&mut app);
    act(&mut app, id, ADD_OPEN);
    assert_eq!(names(&files(&values(&app, id))), ["saved.png"], "only the saved, unmodified document");
    assert_eq!(alert_message(&app).as_deref(), Some(UNSAVED));

    // With every open document saved there is no alert.
    let mut app = app_answering([]);
    opened(&mut app, &p[0], true);
    let id = open_from_menu(&mut app);
    act(&mut app, id, ADD_OPEN);
    assert_eq!(names(&files(&values(&app, id))), ["saved.png"]);
    assert_eq!(alert_message(&app), None);
}

#[test]
fn ok_hands_the_list_to_the_settings_form_as_paths() {
    let (_, p) = pngs("ok", &[("dark.png", 40), ("mid.png", 110), ("bright.png", 200)], 8, 6);
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(p));
    set(&mut app, id, ALIGN, json!(false));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    // The PNGs carry no exposure data: Manually Set EV comes first (#14013); every image shown, its defaults kept.
    let ev = app.framework.dialogs.get::<HostedParamDialog>().expect("Manually Set EV opened").id();
    crate::dialogs::testing::show(&mut app);
    for at in 1..p.len() {
        let fields = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(ev).unwrap().fields().clone();
        let mut fields = fields;
        crate::dialogs::hdr_manual_ev::go(&mut fields, at, p.len());
        for (key, value) in fields.iter() {
            app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(ev).unwrap().set_field(key, value.clone());
        }
    }
    crate::dialogs::testing::confirm(&mut app, ev).unwrap();
    let form = app.framework.dialogs.get::<HostedParamDialog>().expect("the settings form opened");
    assert_eq!(StackDialog::key(form), Some(COMMAND));
    let form_id = form.id();
    crate::dialogs::testing::show(&mut app);
    let fields = values(&app, form_id);
    assert_eq!(fields.get("paths"), Some(&FieldValue::Json(json!(p))));
    assert_eq!(fields.get("useOpenDocuments"), Some(&FieldValue::Json(json!(false))));
    assert_eq!(fields.get(ALIGN), Some(&FieldValue::Json(json!(false))));
    let before = app.session.documents().len();
    crate::dialogs::testing::confirm(&mut app, form_id).unwrap();
    assert_eq!(app.session.documents().len(), before + 1, "the merge made one document");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// The hosted parameter dialogs open, by key, bottom first.
fn open_keys(app: &PhotocraftApp) -> Vec<String> {
    let host = &app.framework.dialogs;
    host.open_dialogs().into_iter().filter(|d| host.get_by_id::<HostedParamDialog>(d.id).is_some()).filter_map(|d| d.key).collect()
}

#[test]
fn sources_of_different_sizes_are_refused_and_return_to_the_same_list() {
    let (_, mut p) = pngs("size", &[("a.png", 40), ("b.png", 200)], 8, 6);
    let (_, small) = pngs("size-small", &[("c.png", 120)], 4, 3);
    p.extend(small);
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(p));
    set(&mut app, id, USE, json!("folder"));
    set(&mut app, id, ALIGN, json!(false));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    crate::dialogs::testing::show(&mut app);
    // Since #14013 the sources are read at OK, so the alert comes before any settings.
    assert_eq!(alert_message(&app).as_deref(), Some(DIFFERENT_SIZES));
    assert_eq!(DIFFERENT_SIZES, "Images to be merged must be the same size");
    assert_eq!(open_keys(&app), [KEY.to_owned()], "the source dialog under the alert: no Manually Set EV, no settings form");
    assert!(app.session.documents().is_empty(), "no document is left open");

    // OK on the alert leaves the source dialog with the list, Use: and the align box as they were confirmed.
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.confirm::<HostedAlert>(&ctx), "the alert's OK");
    crate::dialogs::testing::show(&mut app);
    assert!(alert_message(&app).is_none(), "one alert");
    let sources = app.framework.dialogs.get::<HostedParamDialog>().expect("the source dialog is open again");
    assert_eq!(StackDialog::key(sources), Some(KEY));
    let fields = sources.fields().clone();
    assert_eq!(files(&fields), p, "the same list, in order");
    assert_eq!(fields.text(USE), Some("folder"));
    assert_eq!(fields.bool(ALIGN), Some(false));
    assert_eq!(open_keys(&app), [KEY.to_owned()]);
    assert!(app.session.documents().is_empty());
}

#[test]
fn a_source_that_cannot_be_read_is_alerted_and_closes_the_dialog_as_before() {
    let (_, mut p) = pngs("unreadable", &[("a.png", 40)], 8, 6);
    p.push(std::env::temp_dir().join(format!("photocraft-hdr-sources-none-{}.png", std::process::id())).to_string_lossy().into_owned());
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(p));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    crate::dialogs::testing::show(&mut app);
    let message = alert_message(&app).expect("an alert");
    assert_ne!(message, DIFFERENT_SIZES);
    assert!(open_keys(&app).is_empty(), "only the alert: the not-measured case keeps today's behaviour");
    assert!(app.session.documents().is_empty());
}

#[test]
fn automation_cannot_set_a_list_that_is_not_paths() {
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.set_json_field(&ctx, id, FILES, json!("a.png")).is_err());
    assert!(app.framework.dialogs.set_json_field(&ctx, id, FILES, json!([1, 2])).is_err());
    assert!(app.framework.dialogs.set_json_field(&ctx, id, FILES, json!(vec!["x"; MAX_FILES + 1])).is_err());
    assert!(files(&values(&app, id)).is_empty());
}

fn harness(with_document: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let files: Arc<dyn craft::host::Files> = Arc::new(ScriptedFiles::answering(vec![]));
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() })
    });
    if with_document {
        h.state_mut().run("file.new", json!({"width": 8, "height": 6})).unwrap();
    }
    h
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn ok_align_remove_and_add_open_files_grey_as_measured() {
    let (_, p) = pngs("grey", &[("a.png", 40), ("b.png", 200)], 8, 6);
    let mut h = harness(false);
    let id = open(h.state_mut());
    h.run_steps(3);
    assert!(h.query_by_label_contains("Use").is_some(), "the Use: row");
    for label in ["Browse…", "Remove", "Add Open Files", ALIGN_LABEL, "OK", "Cancel"] {
        let _ = h.get_by_label(label);
    }
    assert!(disabled(&h, "OK") && disabled(&h, ALIGN_LABEL), "empty list");
    assert!(disabled(&h, "Remove"), "no row selected");
    assert!(disabled(&h, "Add Open Files"), "no document open");
    assert!(!disabled(&h, "Browse…"));

    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, FILES, json!(p[..1])).unwrap();
    h.run_steps(3);
    assert!(disabled(&h, "OK") && disabled(&h, ALIGN_LABEL), "one file");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, FILES, json!(p)).unwrap();
    h.run_steps(3);
    assert!(!disabled(&h, "OK") && !disabled(&h, ALIGN_LABEL), "two files");

    h.state_mut().framework.dialogs.set_json_field(&ctx, id, SELECTED, json!(p[0])).unwrap();
    h.run_steps(3);
    assert!(!disabled(&h, "Remove"), "a row is selected");
    h.get_by_label("Remove").click();
    h.run_steps(3);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    assert_eq!(files(&fields), p[1..].to_vec(), "Remove took the selected row");
    assert!(disabled(&h, "OK") && disabled(&h, "Remove"), "one file left, nothing selected");

    let mut h = harness(true);
    open(h.state_mut());
    h.run_steps(3);
    assert!(!disabled(&h, "Add Open Files"), "a document is open");
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("{method} answers at once"),
    }
}

/// The source dialog reads the files it lists, so automation confirming it is judged as the merge command: a policy
/// that refuses the merge refuses the confirm, and nothing is read.
#[test]
fn automation_confirming_the_sources_is_judged_as_the_merge_command() {
    let (_, p) = pngs("policy", &[("a.png", 40), ("b.png", 200)], 8, 6);
    let mut app = app_answering([]);
    let seen = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let log = seen.clone();
    app.services.automation_command = Some(Box::new(move |command, params| {
        log.lock().unwrap().push((command.to_owned(), params.clone()));
        if command == COMMAND {
            Err(EngineError::Automation { code: AutomationErrorCode::PathNotAuthorized, message: "file commands are denied".into() })
        } else {
            Ok(())
        }
    }));
    let id = open_from_menu(&mut app);
    let dialog = id.value().to_string();
    let set = control(&mut app, "ui.dialog.set", json!({"dialog": dialog, "field": FILES, "value": p}));
    assert_eq!(set["ok"], true, "{set}");
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": dialog}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["errorCode"], "path_not_authorized", "{reply}");
    let judged = seen.lock().unwrap().iter().find(|(command, _)| command == COMMAND).cloned();
    let (_, params) = judged.expect("the confirm is judged as the merge");
    assert_eq!(params["paths"], json!(p));
    crate::dialogs::testing::show(&mut app);
    let open: Vec<String> = app.framework.dialogs.open_dialogs().into_iter().filter_map(|d| d.key).collect();
    assert_eq!(open, [KEY.to_owned()], "only the source dialog: no Manually Set EV, no settings form");
}

/// Synthetic input pressing the rendered OK closes the dialog through the host, not `dialogs::confirm`: the merge's
/// policy still refuses it before any source is read, so neither Manually Set EV nor the settings form opens.
#[test]
fn automation_pressing_the_rendered_ok_is_judged_as_the_merge_command() {
    let (_, p) = pngs("policy-rendered", &[("a.png", 40), ("b.png", 200)], 8, 6);
    let mut app = app_answering([]);
    let seen = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let log = seen.clone();
    app.services.automation_command = Some(Box::new(move |command, params| {
        log.lock().unwrap().push((command.to_owned(), params.clone()));
        if command == COMMAND {
            Err(EngineError::Automation { code: AutomationErrorCode::PathNotAuthorized, message: "file commands are denied".into() })
        } else {
            Ok(())
        }
    }));
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(p));
    app.automation_input = true;
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.confirm_by_id(&ctx, id), "the rendered OK closes the dialog");
    crate::dialogs::testing::show(&mut app);
    let judged = seen.lock().unwrap().iter().find(|(command, _)| command == COMMAND).cloned();
    let (_, params) = judged.expect("the rendered OK is judged as the merge");
    assert_eq!(params["paths"], json!(p));
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no Manually Set EV, no settings form");
    assert!(app.ui.status_error && app.ui.status.contains("denied"), "{}", app.ui.status);
}

/// The align box confirmed with OK opens the next source dialog as it was left; the list starts empty again.
#[test]
fn the_confirmed_align_box_is_remembered_and_the_list_is_not() {
    let (_, p) = pngs("remember", &[("dark.png", 40), ("bright.png", 200)], 8, 6);
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(p));
    set(&mut app, id, ALIGN, json!(false));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let form_id = app.framework.dialogs.get::<HostedParamDialog>().expect("the next step opened").id();
    crate::dialogs::testing::cancel(&mut app, form_id).unwrap();

    let id = open_from_menu(&mut app);
    let fields = values(&app, id);
    assert_eq!(fields.bool(ALIGN), Some(false), "align stays off");
    assert!(files(&fields).is_empty(), "the list is not remembered");
}

/// An align choice the settings form remembered before this dialog existed carries over once; after that, this
/// dialog's own memory decides.
#[test]
fn an_align_choice_remembered_by_the_settings_form_carries_over() {
    use craft::ui::runtime::memory::{SaveKey, set_saved_value};
    let mut app = app_answering([]);
    let mut before = DialogFields::new();
    before.set(ALIGN, FieldValue::Bool(false));
    set_saved_value(app.ctx(), &SaveKey::named(format!("photocraft.{COMMAND}")), Some(before));
    let id = open_from_menu(&mut app);
    assert_eq!(values(&app, id).bool(ALIGN), Some(false), "the old choice carries over");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    let mut own = DialogFields::new();
    own.set(ALIGN, FieldValue::Bool(true));
    set_saved_value(app.ctx(), &SaveKey::named(format!("photocraft.{KEY}")), Some(own));
    let id = open_from_menu(&mut app);
    assert_eq!(values(&app, id).bool(ALIGN), Some(true), "this dialog's own memory wins");
}

/// The source dialog that opens again after the different-size alert keeps the align box as it was confirmed, even
/// when an earlier run remembered the opposite choice.
#[test]
fn the_reopened_source_dialog_keeps_the_confirmed_align_box_over_a_remembered_one() {
    let (_, same) = pngs("align-earlier", &[("dark.png", 40), ("bright.png", 200)], 8, 6);
    let mut app = app_answering([]);
    let id = open_from_menu(&mut app);
    set(&mut app, id, FILES, json!(same));
    set(&mut app, id, ALIGN, json!(false));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let next = app.framework.dialogs.get::<HostedParamDialog>().expect("the next step opened").id();
    crate::dialogs::testing::cancel(&mut app, next).unwrap();

    let (_, mut mixed) = pngs("align-mixed", &[("a.png", 40), ("b.png", 200)], 8, 6);
    let (_, small) = pngs("align-mixed-small", &[("c.png", 120)], 4, 3);
    mixed.extend(small);
    let id = open_from_menu(&mut app);
    assert_eq!(values(&app, id).bool(ALIGN), Some(false), "the earlier run remembered align off");
    set(&mut app, id, FILES, json!(mixed));
    set(&mut app, id, ALIGN, json!(true));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    crate::dialogs::testing::show(&mut app);
    assert_eq!(alert_message(&app).as_deref(), Some(DIFFERENT_SIZES));
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.confirm::<HostedAlert>(&ctx));
    crate::dialogs::testing::show(&mut app);
    let fields = app.framework.dialogs.get::<HostedParamDialog>().expect("the source dialog is open again").fields().clone();
    assert_eq!(fields.bool(ALIGN), Some(true), "the confirmed choice, not the remembered one");
    assert_eq!(files(&fields), mixed);
}
