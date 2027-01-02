//! #28204: Load… in Color Settings and Proof Setup shows an alert over the dialog when the picked profile can't be
//! loaded, with or without a document open. The alert is titled with the dialog's name and names the file and the
//! reason without a command id. OK closes only the alert; the dialog keeps its values and nothing is copied.
//! Cancelling the file dialog shows nothing.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

fn app_with(document: bool) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    if document {
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    }
    (app, files)
}

/// The open alerts: id, parent and message.
fn alerts(app: &PhotocraftApp) -> Vec<(DialogId, Option<DialogId>, String)> {
    let dialogs = &app.framework.dialogs;
    dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| {
            let fields = dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?;
            Some((d.id, d.parent, fields.get("message").and_then(Value::as_str)?.to_owned()))
        })
        .collect()
}

fn is_open(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    let fields = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).expect("the dialog is open");
    // Without the dialog's own bookkeeping (`__…`), which fills in as it runs.
    let Value::Object(map) = fields else { return fields };
    Value::Object(map.into_iter().filter(|(key, _)| !key.starts_with("__")).collect())
}

/// A file named `name` with `bytes` in a fresh folder.
fn file(name: &str, bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// Opens `command`, presses Load… and answers the picker with `picked`.
fn load(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str, picked: Picked) -> DialogId {
    let id = crate::filter_dialog::open(app, command).unwrap();
    let ctx = app.ctx().clone();
    crate::filter_dialog::profile_load(app, &ctx, id, "load");
    files.answer(picked).expect("a file dialog is open");
    app.poll_file_dialog();
    id
}

#[test]
fn a_refused_file_gives_an_alert_over_color_settings_with_and_without_a_document() {
    for document in [false, true] {
        let (mut app, files) = app_with(document);
        let (_dir, path) = file("broken.icc", b"short");
        let id = crate::filter_dialog::open(&mut app, "edit.colorSettings").unwrap();
        let before = fields(&app, id);
        let ctx = app.ctx().clone();
        crate::filter_dialog::profile_load(&mut app, &ctx, id, "load");
        files.answer(Picked::Paths(vec![path])).expect("a file dialog is open");
        app.poll_file_dialog();

        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "document: {document}");
        let (alert, parent, message) = &shown[0];
        assert_eq!(*parent, Some(id), "the alert is a child of the dialog");
        assert!(message.starts_with("Could not load broken.icc: "), "{message}");
        assert!(!message.contains("edit.importProfile") && !message.contains("invalid parameters"), "{message}");
        assert!(is_open(&app, id) && fields(&app, id) == before, "the dialog keeps its values");

        crate::dialogs::testing::confirm(&mut app, *alert).unwrap();
        assert!(alerts(&app).is_empty() && is_open(&app, id), "OK closes only the alert");
        assert_eq!(fields(&app, id), before);
    }
}

#[test]
fn escape_closes_only_the_alert() {
    let (mut app, files) = app_with(false);
    let (_dir, path) = file("broken.icc", b"short");
    let id = load(&mut app, &files, "edit.colorSettings", Picked::Paths(vec![path]));
    let alert = alerts(&app)[0].0;
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, alert).unwrap();
    assert!(alerts(&app).is_empty() && is_open(&app, id));
}

#[test]
fn enter_closes_only_the_alert() {
    let (mut app, files) = app_with(false);
    let (_dir, path) = file("broken.icc", b"short");
    let id = crate::filter_dialog::open(&mut app, "edit.colorSettings").unwrap();
    let ctx = app.ctx().clone();
    crate::filter_dialog::profile_load(&mut app, &ctx, id, "load");
    files.answer(Picked::Paths(vec![path])).expect("a file dialog is open");
    app.poll_file_dialog();
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let (id, before) = {
        let app = h.state();
        let shown = alerts(app);
        assert_eq!(shown.len(), 1, "the alert is open");
        let id = shown[0].1.expect("the alert is a child of the dialog");
        (id, fields(app, id))
    };
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(alerts(h.state()).is_empty(), "Enter closed the alert");
    assert!(is_open(h.state(), id) && fields(h.state(), id) == before, "the dialog stays open with its values");
}

#[test]
fn a_device_link_file_gives_the_alert() {
    // The engine refuses the class before it stores anything.
    let mut link = craft::cms::Builtin::Srgb.profile().clone();
    link.class = craft::cms::ProfileClass::DeviceLink;
    let (_dir, path) = file("link.icc", link.with_encoded_bytes().to_bytes().as_slice());
    let (mut app, files) = app_with(false);
    let id = load(&mut app, &files, "edit.colorSettings", Picked::Paths(vec![path]));
    let shown = alerts(&app);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, Some(id));
    assert!(shown[0].2.starts_with("Could not load link.icc: "), "{}", shown[0].2);
    assert!(is_open(&app, id));
}

#[test]
fn empty_and_oversized_files_give_the_alert() {
    for (name, size) in [("empty.icc", 0_u64), ("huge.icc", (32 << 20) + 1)] {
        let (mut app, files) = app_with(false);
        let (_dir, path) = file(name, b"");
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(size).unwrap();
        load(&mut app, &files, "edit.colorSettings", Picked::Paths(vec![path]));
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "{name}");
        assert!(shown[0].2.starts_with(&format!("Could not load {name}: ")), "{}", shown[0].2);
    }
}

#[test]
fn proof_setup_gives_the_alert_too() {
    let (mut app, files) = app_with(true);
    let (_dir, path) = file("broken.icc", b"short");
    let id = load(&mut app, &files, "view.proofSetup", Picked::Paths(vec![path]));
    let shown = alerts(&app);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, Some(id));
    assert_eq!(crate::filter_dialog::profile_alert_title("view.proofSetup"), "Proof Setup");
    assert_eq!(crate::filter_dialog::profile_alert_title("edit.colorSettings"), "Color Settings");
    assert!(is_open(&app, id));
}

#[test]
fn cancelling_the_file_dialog_shows_no_alert() {
    let (mut app, files) = app_with(false);
    let id = load(&mut app, &files, "edit.colorSettings", Picked::Cancelled);
    assert!(alerts(&app).is_empty() && is_open(&app, id));
}
