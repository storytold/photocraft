//! #26030: the Preset Manager's Contours › Load… and Save Set…, clicked in the app's dialog host. Load… asks for one
//! `.shc` file in a picker titled "Load" and appends its contours; Save Set… is greyed until contours are selected,
//! proposes `Untitled Contours.shc` and writes only the selected contours; a damaged file is an error that changes
//! nothing. The file dialogs are scripted (`craft::host::ScriptedFiles`), as the other file-dialog tests do.

use std::sync::Arc;

use craft::host::{FileFilter, PickKind, PickRequest, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The standard contours the Contours list shows before the user's.
const STANDARD: usize = 12;
const LOAD: &str = "Load…";
const SAVE_SET: &str = "Save Set…";

/// The Preset Manager open on Contours, over three user contours, a scripted file service and a writer that writes.
fn manager(files: Arc<ScriptedFiles>) -> (H, DialogId) {
    let services = Services {
        files: Some(files),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    for name in ["Hill", "Valley", "Ridge"] {
        app.run("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": name})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(Vec2::new(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = super::open_manager(h.state_mut());
    h.run_steps(4);
    (h, id)
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a file dialog was asked")
}

fn answer(h: &mut H, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

fn press(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(3);
}

fn save_set_enabled(h: &H) -> bool {
    !h.get_by_role_and_label(Role::Button, SAVE_SET).accesskit_node().is_disabled()
}

fn select(h: &mut H, id: DialogId, rows: &[usize]) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "selected", json!(rows)).unwrap();
    h.run_steps(3);
}

/// The user contours, in order.
fn user_contours(session: &mut photocraft_engine::Session) -> Vec<String> {
    let v = session.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn save_set_is_greyed_without_a_selection_and_writes_only_the_selected_contours() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = manager(files.clone());
    assert!(!save_set_enabled(&h), "Save Set… is greyed with nothing selected");
    select(&mut h, id, &[STANDARD + 1, STANDARD + 2]);
    assert!(save_set_enabled(&h), "a selection makes Save Set… live");
    h.state_mut().session.execute("layer.layerStyle.contours.delete", json!({"name": "Hill"})).unwrap();

    press(&mut h, SAVE_SET);
    let request = last_request(&files);
    assert_eq!(request.kind, PickKind::Save);
    assert!(request.file_name.as_deref().is_some_and(|name| name.ends_with("Untitled Contours.shc")), "{:?}", request.file_name);
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("Mine.shc");
    answer(&mut h, &files, Picked::Saved { path: path.clone(), file_type: None });
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    let mut fresh = photocraft_engine::Session::new();
    fresh.execute("layer.layerStyle.contours.load", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(user_contours(&mut fresh), ["Valley", "Ridge"], "the file holds the two selected contours after their rows moved");
}

#[test]
fn a_multi_delete_removes_only_the_selected_contours() {
    let (mut h, _) = manager(Arc::new(ScriptedFiles::held()));
    let deletes = [STANDARD, STANDARD + 1, STANDARD].map(super::PresetEvent::Delete);
    assert!(super::run_row_events(h.state_mut(), "contours", Vec::from(deletes), &mut []));
    assert_eq!(user_contours(&mut h.state_mut().session), ["Ridge"]);
}

#[test]
fn a_deleted_selected_contour_stops_the_whole_save() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = manager(files.clone());
    let rows = [STANDARD, STANDARD + 1];
    select(&mut h, id, &rows);
    h.state_mut().session.execute("layer.layerStyle.contours.delete", json!({"name": "Valley"})).unwrap();
    press(&mut h, SAVE_SET);
    assert!(files.requests().is_empty());
    assert!(h.state().ui.status_error && h.state().ui.status.contains("Valley"));
    assert_eq!(h.state().framework.dialogs.get::<super::Manager>().unwrap().selected(), rows);

    let stale = super::PresetEvent::Delete(STANDARD + 1);
    assert!(!super::run_row_events(h.state_mut(), "contours", vec![stale], &mut []));
    assert!(h.state().ui.status_error && h.state().ui.status.contains("Select them again"));
    assert_eq!(user_contours(&mut h.state_mut().session), ["Hill", "Ridge"]);
}

#[test]
fn save_set_uses_the_engine_renamed_selection_before_rows_are_deleted() {
    for delete_selected in [false, true] {
        let files = Arc::new(ScriptedFiles::held());
        let (mut h, _) = manager(files.clone());
        let index = STANDARD + 1;
        let mut set = vec![(index, "Valley".to_owned())];
        let events = vec![super::PresetEvent::Delete(if delete_selected { index } else { STANDARD }), super::PresetEvent::rename(index, "Ridge")];
        assert!(super::run_row_events(h.state_mut(), "contours", events, &mut set));
        assert_eq!(set[0].1, "Ridge 2");
        let result = super::save_contour_set(h.state_mut(), set);
        if delete_selected {
            assert!(result.is_err());
            assert!(files.requests().is_empty());
        } else {
            result.unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("renamed.shc");
            answer(&mut h, &files, Picked::Saved { path: path.clone(), file_type: None });
            let mut fresh = photocraft_engine::Session::new();
            fresh.execute("layer.layerStyle.contours.load", json!({"path": path.to_string_lossy()})).unwrap();
            assert_eq!(user_contours(&mut fresh), ["Ridge 2"]);
        }
    }
}

#[test]
fn a_full_library_refuses_the_load_and_a_partial_load_reports_its_counts() {
    assert!(super::contour_load_message("More.shc", &json!({"loaded": [], "skipped": 2})).is_err());
    let partial = super::contour_load_message("More.shc", &json!({"loaded": ["Hill"], "skipped": 2})).unwrap();
    assert_eq!(partial, "Contours from More.shc: 1 loaded, 2 skipped.");
}

#[test]
fn load_asks_for_one_contour_file_and_appends_its_contours() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _) = manager(files.clone());
    let data = h.state_mut().session.execute("layer.layerStyle.contours.save", json!({"names": ["Valley"]})).unwrap()["data"].clone();
    let bytes = photocraft_engine::paint::tile::b64_decode(data.as_str().unwrap()).unwrap();

    press(&mut h, LOAD);
    let request = last_request(&files);
    assert_eq!(request.kind, PickKind::Open);
    assert_eq!(request.title.as_deref(), Some("Load"));
    assert_eq!(request.filters, [FileFilter::new("Contours (*.SHC)", &["shc"])], "the one contour file type");
    answer(&mut h, &files, Picked::Contents(vec![("Valley.shc".to_string(), bytes)]));
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    let after = user_contours(&mut h.state_mut().session);
    assert_eq!(after.len(), 4, "appended, the name already taken kept as a copy: {after:?}");
    assert_eq!(after[..3], ["Hill", "Valley", "Ridge"]);
}

#[test]
fn a_damaged_contour_file_is_an_error_and_changes_nothing() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _) = manager(files.clone());
    let before = user_contours(&mut h.state_mut().session);
    press(&mut h, LOAD);
    answer(&mut h, &files, Picked::Contents(vec![("Broken.shc".to_string(), b"8BFS\0\x01\0\0\0\x09".to_vec())]));
    assert!(h.state().ui.status_error, "the error is shown");
    assert_eq!(user_contours(&mut h.state_mut().session), before);
}
