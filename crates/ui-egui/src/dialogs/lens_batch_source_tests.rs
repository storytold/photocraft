//! #13979: the batch Lens Correction dialog's Source Files group, as in the reference application: the text, Use (Files,
//! Folder), the list by file name and Browse…, Remove and Add Open Files. The list is the command's `input` in both
//! modes: the full paths, in list order.

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::lens_batch_layout_tests::{H, field, open_in, params, set, source_folder};
use super::lens_batch_sources::{SELECTED, UNSAVED, USE};
use crate::PhotocraftApp;

pub(super) fn en<T>(run: impl FnOnce() -> T) -> T {
    crate::i18n::with_language(crate::i18n::Lang::EN, run)
}

/// An app whose file pickers answer `answers` and which opens image files.
pub(super) fn app_answering(answers: impl IntoIterator<Item = Picked>) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::answering(answers));
    let services = crate::Services {
        files: Some(files.clone()),
        import: Some(Box::new(|name, bytes, opts| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), files)
}

/// The dialog over [`app_answering`].
pub(super) fn opened_answering(answers: impl IntoIterator<Item = Picked>) -> (H, DialogId, Arc<ScriptedFiles>) {
    let (app, files) = app_answering(answers);
    let (h, id) = open_in(app);
    (h, id, files)
}

/// The listed paths.
fn listed(h: &H, id: DialogId) -> Vec<String> {
    field(h, id, "input").as_array().map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

fn names(h: &H, id: DialogId) -> Vec<String> {
    listed(h, id).iter().map(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned()).collect()
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

/// Clicks the group's button `label`: the topmost one, as Output has a Browse… of its own below.
pub(super) fn press(h: &mut H, label: &str) {
    h.query_all_by_label(label).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap_or_else(|| panic!("no {label}")).click();
    h.run_steps(3);
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

fn enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

/// The message of the open alert, if one is open.
fn alert(h: &H) -> Option<String> {
    let alert = h.state().framework.dialogs.get::<HostedAlert>()?;
    alert.json_fields()?.get("message").and_then(Value::as_str).map(str::to_owned)
}

#[test]
fn the_group_reads_choose_files_then_use_with_files_then_folder_on_files() {
    en(|| {
        let (mut h, _, _) = opened_answering([]);
        let top = |h: &H, label: &str| h.get_by_label(label).rect().top();
        let text = top(&h, "Choose files for batch lens correction.");
        let combo =
            h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Use")).expect("a Use dropdown");
        assert!(text < combo.rect().top(), "the text is above Use");
        assert_eq!(combo.value().as_deref(), Some("Files"), "Files by default");
        combo.click();
        h.run_steps(3);
        let bottom = |label: &str| h.query_all_by_label(label).map(|n| n.rect().top()).fold(f32::MIN, f32::max);
        assert!(bottom("Files") < bottom("Folder"), "Files, then Folder");
    });
}

/// The reference case: a folder with `gray.psd, grid.jpg, grid16.tif, notes.txt` (and here a sub-folder) lists
/// `gray.psd, grid.jpg, grid16.tif`, by name only.
#[test]
fn folder_browse_asks_for_a_folder_and_lists_its_images_by_name() {
    en(|| {
        let dir = tempfile::tempdir().unwrap();
        for name in ["grid16.tif", "notes.txt", "gray.psd", "grid.jpg"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("deep.png"), b"x").unwrap();
        let (mut h, id, files) = opened_answering([Picked::Paths(vec![dir.path().to_path_buf()])]);
        set(&mut h, id, USE, json!("folder"));
        press(&mut h, "Browse…");
        let asked = files.requests();
        assert_eq!(asked.iter().map(|r| r.kind).collect::<Vec<_>>(), [PickKind::Folder]);
        assert_eq!(asked[0].title.as_deref(), Some("Select folder"));
        assert_eq!(names(&h, id), ["gray.psd", "grid.jpg", "grid16.tif"]);
        assert!(h.query_by_label("gray.psd").is_some(), "the row shows the name");
        assert!(h.query_by_label(&path(dir.path(), "gray.psd")).is_none(), "not the path");
    });
}

/// The reference case: `grid.jpg` listed, then Browse… picking `grid16.tif, gray.psd, grid.jpg` gives
/// `grid.jpg, grid16.tif, gray.psd`.
#[test]
fn files_browse_appends_the_picked_files_once() {
    en(|| {
        let dir = tempfile::tempdir().unwrap();
        let picked = ["grid16.tif", "gray.psd", "grid.jpg"].map(|n| dir.path().join(n)).to_vec();
        let (mut h, id, files) = opened_answering([Picked::Paths(picked)]);
        set(&mut h, id, "input", json!([path(dir.path(), "grid.jpg")]));
        press(&mut h, "Browse…");
        assert_eq!(files.requests().iter().map(|r| r.kind).collect::<Vec<_>>(), [PickKind::OpenMany]);
        assert_eq!(names(&h, id), ["grid.jpg", "grid16.tif", "gray.psd"]);
    });
}

#[test]
fn remove_is_greyed_until_a_row_is_selected_and_removes_it_in_both_modes() {
    en(|| {
        for mode in ["files", "folder"] {
            let (mut h, id, _) = opened_answering([]);
            set(&mut h, id, USE, json!(mode));
            set(&mut h, id, "input", json!(["/a/one.png", "/a/two.png", "/a/three.png"]));
            assert!(!enabled(&h, "Remove"), "{mode}: no row selected");
            h.get_by_label("two.png").click();
            h.run_steps(3);
            assert!(enabled(&h, "Remove"), "{mode}: a row selected");
            press(&mut h, "Remove");
            assert_eq!(names(&h, id), ["one.png", "three.png"], "{mode}");
            assert!(!enabled(&h, "Remove"), "{mode}: the selection went with the row");
        }
    });
}

#[test]
fn add_open_files_is_greyed_without_a_document() {
    en(|| {
        let (h, _, _) = opened_answering([]);
        assert!(!enabled(&h, "Add Open Files"));
    });
}

/// The reference case: a saved `a.png` and an untitled document open: `a.png` is added, the untitled one is not and
/// the alert says why. A second click adds nothing twice and alerts again.
#[test]
fn add_open_files_adds_saved_documents_once_and_alerts_for_the_others() {
    en(|| {
        let dir = source_folder();
        let (mut app, _) = app_answering([]);
        app.open_file(&path(dir.path(), "a.png"), &std::fs::read(dir.path().join("a.png")).unwrap()).unwrap();
        app.run("file.new", json!({"width": 10, "height": 10})).unwrap();
        let (mut h, id) = open_in(app);
        assert!(enabled(&h, "Add Open Files"));
        for click in 1..=2 {
            press(&mut h, "Add Open Files");
            assert_eq!(listed(&h, id), [path(dir.path(), "a.png")], "click {click}");
            assert_eq!(alert(&h).as_deref(), Some(UNSAVED), "click {click}");
            let alert = h.state().framework.dialogs.get::<HostedAlert>().map(StackDialog::id).unwrap();
            crate::dialogs::testing::confirm(h.state_mut(), alert).unwrap();
            h.run_steps(3);
        }
    });
}

/// OK sends the listed paths in list order in Folder mode too: a row removed from a folder's listing is not
/// corrected.
#[test]
fn ok_sends_the_listed_paths_in_folder_mode_too() {
    en(|| {
        let dir = source_folder();
        std::fs::copy(dir.path().join("a.png"), dir.path().join("b.png")).unwrap();
        let out = tempfile::tempdir().unwrap();
        let (mut h, id, _) = opened_answering([Picked::Paths(vec![dir.path().to_path_buf()])]);
        set(&mut h, id, USE, json!("folder"));
        press(&mut h, "Browse…");
        h.get_by_label("a.png").click();
        h.run_steps(3);
        press(&mut h, "Remove");
        set(&mut h, id, "output", json!(out.path().to_string_lossy()));
        let sent = params(&h, id);
        assert_eq!(sent["input"], json!([path(dir.path(), "b.png")]), "the list, not the folder");
        assert!(sent.get(USE).is_none(), "only the command's keys: {sent}");
        crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
        h.run_steps(4);
        assert!(out.path().join("b.psd").exists() && !out.path().join("a.psd").exists(), "only the listed file was corrected");
    });
}

/// A list set through `ui.dialog.set` holds each path once, as Browse… keeps it: the rows are keyed by path, so Remove
/// takes out the one row.
#[test]
fn a_path_set_twice_is_listed_once() {
    en(|| {
        let (mut h, id, _) = opened_answering([]);
        set(&mut h, id, "input", json!(["/a/one.png", "/a/two.png", "/a/one.png"]));
        assert_eq!(listed(&h, id), ["/a/one.png", "/a/two.png"]);
        h.get_by_label("one.png").click();
        h.run_steps(3);
        press(&mut h, "Remove");
        assert_eq!(listed(&h, id), ["/a/two.png"]);
    });
}

/// A selected row that a new list leaves out is no longer selected: listing the path again does not bring the
/// selection (and Remove) back without a click.
#[test]
fn a_selection_a_new_list_leaves_out_does_not_come_back() {
    en(|| {
        let dir = source_folder();
        let (mut h, id, _) = opened_answering([Picked::Paths(vec![dir.path().to_path_buf()])]);
        set(&mut h, id, "input", json!(["/a/one.png", "/a/two.png"]));
        h.get_by_label("two.png").click();
        h.run_steps(3);
        assert_eq!(field(&h, id, SELECTED), json!("/a/two.png"));
        set(&mut h, id, "input", json!(["/a/one.png"]));
        assert_eq!(field(&h, id, SELECTED), json!(""), "ui.dialog.set dropped the row");
        set(&mut h, id, "input", json!(["/a/one.png", "/a/two.png"]));
        assert!(!enabled(&h, "Remove"), "listed again, but not selected");

        h.get_by_label("two.png").click();
        h.run_steps(3);
        set(&mut h, id, USE, json!("folder"));
        press(&mut h, "Browse…");
        assert_eq!(names(&h, id), ["a.png"]);
        assert_eq!(field(&h, id, SELECTED), json!(""), "Browse… in Folder mode replaced the list");
    });
}

/// A recorded step's folder string still reaches the command; anything else that is not a list is sent as no files.
#[test]
fn a_folder_string_input_reaches_the_command_unchanged() {
    let sent = |input: Value| {
        let mut map = serde_json::Map::new();
        map.insert("input".into(), input);
        super::command_params(&mut map);
        map["input"].clone()
    };
    assert_eq!(sent(json!("/photos")), json!("/photos"));
    assert_eq!(sent(json!(["/a/one.png"])), json!(["/a/one.png"]));
    assert_eq!(sent(json!("")), json!([]));
    assert_eq!(sent(json!(5)), json!([]));
}
