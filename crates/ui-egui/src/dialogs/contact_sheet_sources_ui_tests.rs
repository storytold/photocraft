//! #13686: Contact Sheet II's Use list (Files, Folder and, with a document open, Open Documents), the list of Use:
//! Files with Browse…, Remove, Add Open Files and Sort By Name, and "N files selected" for Use: Open Documents.

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::contact_sheet_layout_tests::{H, field, harness, image_folder, set};
use super::sources::{FILES, NO_FILES_ALERT, SELECTED, USE};
use crate::PhotocraftApp;

fn en<T>(run: impl FnOnce() -> T) -> T {
    crate::i18n::with_language(crate::i18n::Lang::EN, run)
}

/// An app whose file pickers answer `answers` and which opens image files.
fn app_answering(answers: impl IntoIterator<Item = Picked>) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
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

/// Opens the dialog from the File menu over `app`.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, super::COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().map(str::to_owned).or_else(|| reply["dialog"].as_u64().map(|v| v.to_string())).expect("the reply names a dialog");
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open")
}

fn open_in(mut app: Box<PhotocraftApp>) -> (H, DialogId) {
    let id = open(&mut app);
    (harness(app), id)
}

/// The dialog with Use: Files over an app with `documents` new, never saved documents named `Draft 1`…
fn files_dialog(documents: usize, answers: impl IntoIterator<Item = Picked>) -> (H, DialogId, Arc<ScriptedFiles>) {
    let (mut app, files) = app_answering(answers);
    for n in 1..=documents {
        new_document(&mut app, &format!("Draft {n}"), "#ff0000");
    }
    let (mut h, id) = open_in(app);
    set(&mut h, id, USE, json!("files"));
    (h, id, files)
}

fn new_document(app: &mut PhotocraftApp, name: &str, colour: &str) {
    app.run("file.new", json!({"width": 40, "height": 40, "background": colour, "name": name})).unwrap();
}

/// Clicks the button `label`.
fn press(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(3);
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

fn enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

/// The list as OK sends it.
fn listed(h: &H, id: DialogId) -> Vec<Value> {
    params(h, id)["input"].as_array().cloned().unwrap_or_default()
}

/// The names the rows show, top to bottom.
fn shown(h: &H, names: &[&str]) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = names.iter().flat_map(|name| h.query_all_by_label(name).map(|node| (node.rect().top(), (*name).to_owned()))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

/// The params OK sends.
fn params(h: &H, id: DialogId) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    crate::filter_dialog::command_params(super::COMMAND, &fields)
}

fn ok(h: &mut H, id: DialogId) -> Result<(), String> {
    let answer = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(4);
    answer
}

fn alerts(h: &H) -> Vec<String> {
    let dialogs = &h.state().framework.dialogs;
    dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?.get("message").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

/// The Use list's options over `app`, as `(id, label)`, and the id it opens on.
fn use_options(app: &PhotocraftApp) -> (Vec<(String, String)>, Option<String>) {
    let rows = super::rows(app);
    let row = rows.iter().find(|p| p.key == USE).expect("a Use row");
    let ParamKind::Choice { options, default, .. } = &row.kind else { panic!("Use is a list") };
    (options.iter().map(|(id, label)| (id.clone(), label.as_str().to_owned())).collect(), default.clone())
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn use_offers_files_and_folder_and_open_documents_with_a_document() {
    en(|| {
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(id, label)| ((*id).to_owned(), (*label).to_owned())).collect::<Vec<_>>();
        let (mut app, _) = app_answering([]);
        let (options, default) = use_options(&app);
        assert_eq!(options, pairs(&[("files", "Files"), ("folder", "Folder")]), "no document open");
        assert_eq!(default.as_deref(), Some("folder"));
        new_document(&mut app, "Draft", "#ffffff");
        let (options, default) = use_options(&app);
        assert_eq!(options, pairs(&[("files", "Files"), ("folder", "Folder"), ("openDocuments", "Open Documents")]), "a document open");
        assert_eq!(default.as_deref(), Some("folder"));

        let (mut h, id) = open_in(app);
        assert_eq!(field(&h, id, USE), json!("folder"), "Folder by default");
        let combo =
            h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Use")).expect("a Use list");
        assert_eq!(combo.value().as_deref(), Some("Folder"));
        assert!(combo.rect().top() < h.get_by_label("Include Subfolders").rect().top(), "Use is above the folder's rows");
        // The folder's rows show for Folder only; the list and its buttons for Files only; the count for Open Documents.
        let visible = |h: &H| ["Include Subfolders", "Add Open Files", "1 file selected"].map(|label| h.query_by_label(label).is_some());
        assert_eq!(visible(&h), [true, false, false], "Folder");
        set(&mut h, id, USE, json!("files"));
        assert_eq!(visible(&h), [false, true, false], "Files");
        set(&mut h, id, USE, json!("openDocuments"));
        assert_eq!(visible(&h), [false, false, true], "Open Documents");
    });
}

#[test]
fn open_documents_is_refused_without_a_document() {
    let (app, _) = app_answering([]);
    let (mut h, id) = open_in(app);
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, USE, json!("openDocuments")).is_err());
    assert_eq!(field(&h, id, USE), json!("folder"));
}

/// The reference case: picked files are appended, a file already listed is not added twice, and a picked text file
/// does not appear.
#[test]
fn browse_appends_new_images_once_and_leaves_out_other_files() {
    en(|| {
        let dir = tempfile::tempdir().unwrap();
        let pick = |names: &[&str]| Picked::Paths(names.iter().map(|n| dir.path().join(n)).collect());
        let (mut h, id, files) = files_dialog(0, [pick(&["a.png", "b.txt", "a.png", "c.jpg"]), pick(&["c.jpg", "d.png"])]);
        assert_eq!(listed(&h, id), Vec::<Value>::new());
        press(&mut h, "Browse…");
        assert_eq!(files.requests().iter().map(|r| r.kind).collect::<Vec<_>>(), [PickKind::OpenMany], "the multi-select Open dialog");
        assert_eq!(listed(&h, id), [json!(path(dir.path(), "a.png")), json!(path(dir.path(), "c.jpg"))]);
        press(&mut h, "Browse…");
        assert_eq!(listed(&h, id), ["a.png", "c.jpg", "d.png"].map(|n| json!(path(dir.path(), n))), "appended in pick order, each once");
        assert_eq!(shown(&h, &["a.png", "c.jpg", "d.png"]), ["a.png", "c.jpg", "d.png"], "by name, one per row");
        assert!(h.query_by_label(&path(dir.path(), "a.png")).is_none(), "not the path");
        assert!(h.query_by_label("b.txt").is_none());
    });
}

#[test]
fn remove_deletes_the_selected_row_only() {
    en(|| {
        let (mut h, id, _) = files_dialog(0, []);
        set(&mut h, id, FILES, json!(["/a/one.png", "/a/two.png", "/a/three.png"]));
        assert!(!enabled(&h, "Remove"), "no row selected");
        assert_eq!(listed(&h, id).len(), 3);
        h.get_by_label("two.png").click();
        h.run_steps(3);
        assert_eq!(field(&h, id, SELECTED), json!(1));
        assert!(enabled(&h, "Remove"), "a row selected");
        press(&mut h, "Remove");
        assert_eq!(listed(&h, id), [json!("/a/one.png"), json!("/a/three.png")]);
        assert_eq!(field(&h, id, SELECTED), json!(-1), "the selection went with the row");
        assert!(!enabled(&h, "Remove"));
    });
}

/// Add Open Files adds every open document by its name, the never-saved ones too, in tab order and once.
#[test]
fn add_open_files_adds_documents_by_name_even_unsaved() {
    en(|| {
        let (h, _, _) = files_dialog(0, []);
        assert!(!enabled(&h, "Add Open Files"), "greyed without a document");

        let dir = image_folder();
        let (mut app, _) = app_answering([]);
        new_document(&mut app, "Draft 1", "#ff0000");
        app.open_file(&path(dir.path(), "a.png"), &std::fs::read(dir.path().join("a.png")).unwrap()).unwrap();
        new_document(&mut app, "ContactSheet-001", "#00ff00");
        let ids: Vec<Value> = app.session.documents().iter().map(|d| json!({"documentId": d.doc.id.0.to_string()})).collect();
        assert!(app.session.documents()[0].path.is_none() && app.session.documents()[2].path.is_none(), "two were never saved");
        let (mut h, id) = open_in(app);
        set(&mut h, id, USE, json!("files"));
        assert!(enabled(&h, "Add Open Files"));
        set(&mut h, id, FILES, json!(["/a/one.png"]));
        for click in 1..=2 {
            press(&mut h, "Add Open Files");
            let want: Vec<Value> = std::iter::once(json!("/a/one.png")).chain(ids.iter().cloned()).collect();
            assert_eq!(listed(&h, id), want, "click {click}: after the rows already there, in tab order, once");
            let names = ["one.png", "Draft 1", "a.png", "ContactSheet-001"];
            assert_eq!(shown(&h, &names), names, "click {click}: by document name");
            assert!(alerts(&h).is_empty(), "click {click}: {:?}", alerts(&h));
        }
    });
}

#[test]
fn sort_by_name_sorts_ascending() {
    en(|| {
        let (mut h, id, _) = files_dialog(1, []);
        let document = h.state().session.documents()[0].doc.id.0.to_string();
        set(&mut h, id, FILES, json!(["/z/c.jpg", "/y/A.png", {"documentId": document}, "/x/b.png"]));
        assert_eq!(shown(&h, &["c.jpg", "A.png", "Draft 1", "b.png"]), ["c.jpg", "A.png", "Draft 1", "b.png"], "a document set without a name shows its own");
        h.get_by_label("A.png").click();
        h.run_steps(3);
        press(&mut h, "Sort By Name");
        assert_eq!(listed(&h, id), [json!("/y/A.png"), json!("/x/b.png"), json!("/z/c.jpg"), json!({"documentId": document})]);
        assert_eq!(shown(&h, &["c.jpg", "A.png", "Draft 1", "b.png"]), ["A.png", "b.png", "c.jpg", "Draft 1"], "by the name shown, whatever its case");
        assert_eq!(field(&h, id, SELECTED), json!(-1), "no row stays selected");
    });
}

#[test]
fn open_documents_shows_how_many() {
    en(|| {
        for (documents, label) in [(1, "1 file selected"), (3, "3 files selected")] {
            let (mut h, id, _) = files_dialog(documents, []);
            set(&mut h, id, USE, json!("openDocuments"));
            assert!(h.query_by_label(label).is_some(), "{label}");
            assert!(h.query_by_role_and_label(Role::Button, "Browse…").is_none(), "{label}: no other controls");
            let sent = params(&h, id);
            assert_eq!(sent["useOpenDocuments"], json!(true), "{sent}");
            assert!(sent.get("input").is_none() && sent.get(USE).is_none() && sent.get(FILES).is_none(), "only the command's keys: {sent}");
        }
    });
}

/// OK with Use: Open Documents makes one sheet of every open document, never saved here, and leaves them open.
#[test]
fn ok_with_open_documents_places_every_open_document() {
    let (mut app, _) = app_answering([]);
    new_document(&mut app, "Red", "#ff0000");
    new_document(&mut app, "Blue", "#0000ff");
    let (mut h, id) = open_in(app);
    set(&mut h, id, USE, json!("openDocuments"));
    for (key, value) in
        [("units", json!("pixels")), ("width", json!(200)), ("height", json!(100)), ("columns", json!(2)), ("rows", json!(1)), ("caption", json!(false))]
    {
        set(&mut h, id, key, value);
    }
    ok(&mut h, id).expect("OK is accepted without a folder");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert!(!is_open(&h, id), "OK closes the dialog");
    let documents = h.state().session.documents();
    assert_eq!(documents.iter().map(|d| d.doc.name.as_str()).collect::<Vec<_>>(), ["Red", "Blue", "ContactSheet-001"]);
    let sheet = &documents[2].doc;
    let pixel = |x: usize| {
        let px = photocraft_compose::flatten(sheet).px[50 * sheet.size.width as usize + x];
        [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8)
    };
    assert_eq!((pixel(50), pixel(150)), ([255, 0, 0], [0, 0, 255]), "each document in its cell, in tab order");
}

/// OK with Use: Files sends the list as the command's `input`, a document by its id, and makes the sheet.
#[test]
fn ok_with_files_places_the_listed_files_and_documents() {
    let dir = image_folder();
    let (mut h, id, _) = files_dialog(1, []);
    let document = h.state().session.documents()[0].doc.id.0.to_string();
    set(&mut h, id, FILES, json!([path(dir.path(), "a.png"), {"documentId": document, "name": "Draft 1"}]));
    set(&mut h, id, "caption", json!(false));
    let sent = params(&h, id);
    assert_eq!(sent["input"], json!([path(dir.path(), "a.png"), {"documentId": document}]));
    assert!([USE, FILES, SELECTED, "useOpenDocuments"].iter().all(|key| sent.get(*key).is_none()), "only the command's keys: {sent}");
    ok(&mut h, id).expect("OK is accepted");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    let documents = h.state().session.documents();
    assert_eq!(documents.len(), 2, "one sheet beside the source");
    assert_eq!(documents[1].doc.layers.len(), 1, "flattened");
}

/// Not measured in the reference: OK with Use: Files and nothing listed asks for files and keeps the dialog open.
#[test]
fn ok_with_files_and_an_empty_list_asks_for_files() {
    en(|| {
        let (mut h, id, _) = files_dialog(0, []);
        // A folder chosen earlier does not stand in for the list.
        set(&mut h, id, USE, json!("folder"));
        set(&mut h, id, "input", json!("/photos"));
        set(&mut h, id, USE, json!("files"));
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert_eq!(alerts(&h), [NO_FILES_ALERT]);
        assert!(is_open(&h, id) && h.state().session.documents().is_empty());
    });
}

/// A document closed after it was listed (or after Open Documents was chosen) is asked about at OK, where the dialog
/// still stands, and not found missing by the command once the dialog is gone.
#[test]
fn ok_after_a_listed_document_was_closed_keeps_the_dialog_open() {
    en(|| {
        let (mut h, id, _) = files_dialog(2, []);
        press(&mut h, "Add Open Files");
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert_eq!(alerts(&h), ["“Draft 2” is closed. Remove it from the list."]);
        assert!(is_open(&h, id), "the dialog stays");
        assert_eq!(h.state().session.documents().len(), 1, "no sheet was made");

        // Open Documents with every document closed.
        set(&mut h, id, USE, json!("openDocuments"));
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert!(alerts(&h).contains(&"Open a document first".to_owned()), "{:?}", alerts(&h));
        assert!(is_open(&h, id) && h.state().session.documents().is_empty());
    });
}

/// The count of Use: Open Documents is the one from the opening: OK with another number of documents open is held,
/// with a message, instead of placing documents the label does not count.
#[test]
fn ok_with_open_documents_after_the_count_changed_keeps_the_dialog_open() {
    en(|| {
        let (mut h, id, _) = files_dialog(2, []);
        set(&mut h, id, USE, json!("openDocuments"));
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert_eq!(alerts(&h), ["The open documents changed since this dialog opened. Close it and open it again."]);
        assert!(is_open(&h, id) && h.state().session.documents().len() == 1, "the dialog stays and no sheet was made");
    });
}

/// A document listed by automation without a name is closed by its row's name, as the row shows it.
#[test]
fn a_closed_document_listed_without_a_name_is_named_as_its_row_names_it() {
    en(|| {
        let (mut h, id, _) = files_dialog(2, []);
        let document = h.state().session.documents()[1].doc.id.0.to_string();
        set(&mut h, id, FILES, json!([{"documentId": document}]));
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert_eq!(alerts(&h), ["“Draft 2” is closed. Remove it from the list."]);
    });
}

/// Reset… shows the defaults, so Use is Folder and the list is empty, but the documents the dialog opened with stay:
/// Open Documents still places them.
#[test]
fn reset_keeps_the_documents_the_dialog_opened_with() {
    en(|| {
        let (mut h, id, _) = files_dialog(2, []);
        set(&mut h, id, FILES, json!(["/a/one.png"]));
        let ctx = h.ctx.clone();
        super::footer(h.state_mut(), &ctx, id, "reset");
        let prompt = h.state().framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().map(StackDialog::id).expect("Reset… asks first");
        crate::dialogs::testing::confirm(h.state_mut(), prompt).expect("Yes");
        h.run_steps(3);
        assert_eq!(field(&h, id, USE), json!("folder"));
        assert_eq!(field(&h, id, FILES), json!([]), "the list is empty again");
        set(&mut h, id, USE, json!("openDocuments"));
        ok(&mut h, id).expect("OK is accepted");
        assert_eq!(h.state().session.documents().len(), 3, "the sheet of both documents");
    });
}

/// Use: Folder sends what the dialog sent before the Use list: the folder and its two flags, and none of the new keys.
#[test]
fn folder_mode_sends_the_folder_as_before() {
    let (mut h, id, _) = files_dialog(1, []);
    set(&mut h, id, FILES, json!(["/a/one.png"]));
    set(&mut h, id, USE, json!("folder"));
    set(&mut h, id, "input", json!("/photos"));
    set(&mut h, id, "includeSubfolders", json!(false));
    let sent = params(&h, id);
    assert_eq!((&sent["input"], &sent["includeSubfolders"], &sent["groupByFolder"]), (&json!("/photos"), &json!(false), &json!(false)), "{sent}");
    let new: Vec<&String> =
        sent.as_object().unwrap().keys().filter(|key| key.starts_with("source") || key.starts_with("files") || *key == "useOpenDocuments").collect();
    assert!(new.is_empty(), "{new:?}");
    // A recorded step has no Use: its params pass through.
    let mut recorded = json!({"input": "/photos", "depth": "8"}).as_object().cloned().unwrap();
    super::command_params(&mut recorded);
    assert_eq!(Value::Object(recorded), json!({"input": "/photos", "depth": 8}));
}

/// The Files list is the dialog's own: the next open has none and shows Folder again, with the folder of the last OK.
#[test]
fn the_list_is_not_kept_between_opens() {
    let dir = image_folder();
    let (mut h, id, _) = files_dialog(0, []);
    set(&mut h, id, FILES, json!([path(dir.path(), "a.png")]));
    set(&mut h, id, "caption", json!(false));
    ok(&mut h, id).expect("OK is accepted");
    assert_eq!(h.state().session.documents().len(), 1, "the sheet");
    let id = open(h.state_mut());
    h.run_steps(3);
    assert_eq!(field(&h, id, USE), json!("folder"));
    assert_eq!(field(&h, id, FILES), json!([]));
}

/// `ui.dialog.set` holds each entry once and refuses what is no path or document entry; the selection takes a listed
/// position only.
#[test]
fn the_list_and_selection_refuse_values_they_cannot_hold() {
    let (mut h, id, _) = files_dialog(0, []);
    set(&mut h, id, FILES, json!(["/a/one.png", {"documentId": 7}, "/a/one.png", {"documentId": "7", "name": "again"}, {"documentId": "007"}]));
    assert_eq!(listed(&h, id), [json!("/a/one.png"), json!({"documentId": "7"})]);
    let ctx = h.ctx.clone();
    let mut refused = |key: &str, value: Value| h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value.clone()).is_err();
    for value in [json!("/a/one.png"), json!([5]), json!([{"document": 0}]), json!([{"documentId": "x"}]), json!([null]), json!({})] {
        assert!(refused(FILES, value.clone()), "{value}");
    }
    for value in [json!(2), json!(-2), json!("0"), json!(1.5), json!(null)] {
        assert!(refused(SELECTED, value.clone()), "{value}");
    }
    assert_eq!(listed(&h, id).len(), 2, "unchanged");
    set(&mut h, id, SELECTED, json!(1));
    assert_eq!(field(&h, id, SELECTED), json!(1));
}

/// Save… writes the folder whatever Use shows: the list and the open documents are not settings.
#[test]
fn the_settings_file_keeps_the_folder_in_every_mode() {
    let (mut h, id, _) = files_dialog(1, []);
    set(&mut h, id, USE, json!("folder"));
    set(&mut h, id, "input", json!("/photos"));
    for mode in ["folder", "files", "openDocuments"] {
        set(&mut h, id, USE, json!(mode));
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
        let values = super::file_values(&fields);
        assert_eq!(values.get("input"), Some(&json!("/photos")), "{mode}");
        assert!(values.get("useOpenDocuments").is_none() && values.get(USE).is_none() && values.get(FILES).is_none(), "{mode}: {values:?}");
    }
}

/// Load… fills the folder and both flags whatever Use shows: the file holds them in every Use, and Save… writes them.
#[test]
fn load_fills_the_folder_whatever_use_shows() {
    en(|| {
        let (mut h, id, _) = files_dialog(1, []);
        set(&mut h, id, USE, json!("folder"));
        set(&mut h, id, "input", json!("/photos"));
        set(&mut h, id, "groupByFolder", json!(true));
        set(&mut h, id, "includeSubfolders", json!(false));
        let xml = super::settings_text(h.state(), id).expect("the dialog is open");
        for mode in ["files", "openDocuments"] {
            let (mut h, id, _) = files_dialog(1, []);
            set(&mut h, id, USE, json!(mode));
            let ctx = h.ctx.clone();
            super::load(h.state_mut(), &ctx, id, "Contact Sheet II.xml", xml.as_bytes());
            h.run_steps(3);
            assert_eq!(field(&h, id, USE), json!(mode), "{mode}: Use stays");
            set(&mut h, id, USE, json!("folder"));
            let shown = ["input", "includeSubfolders", "groupByFolder"].map(|key| field(&h, id, key));
            assert_eq!(shown, [json!("/photos"), json!(false), json!(true)], "{mode}");
        }
    });
}

/// Reset… leaves no row selected: a list filled again does not show an old position selected, with Remove enabled.
#[test]
fn reset_clears_the_selected_row() {
    en(|| {
        let dir = tempfile::tempdir().unwrap();
        let pick = Picked::Paths(["a.png", "b.png", "c.png"].map(|n| dir.path().join(n)).to_vec());
        let (mut h, id, _) = files_dialog(0, [pick]);
        set(&mut h, id, FILES, json!(["/a/one.png", "/a/two.png", "/a/three.png"]));
        h.get_by_label("two.png").click();
        h.run_steps(3);
        assert_eq!(field(&h, id, SELECTED), json!(1));
        let ctx = h.ctx.clone();
        super::footer(h.state_mut(), &ctx, id, "reset");
        let prompt = h.state().framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().map(StackDialog::id).expect("Reset… asks first");
        crate::dialogs::testing::confirm(h.state_mut(), prompt).expect("Yes");
        h.run_steps(3);
        assert_eq!(field(&h, id, SELECTED), json!(-1));
        set(&mut h, id, USE, json!("files"));
        press(&mut h, "Browse…");
        assert_eq!(listed(&h, id).len(), 3);
        assert!(!enabled(&h, "Remove"), "no row is selected");
    });
}

/// Files a browser picked have no path the command could read: Browse… lists nothing and says why.
#[test]
fn browse_of_browser_files_lists_nothing_and_says_why() {
    en(|| {
        let (mut h, id, _) = files_dialog(0, [Picked::Contents(vec![("a.png".to_owned(), vec![1, 2, 3])])]);
        press(&mut h, "Browse…");
        assert_eq!(listed(&h, id), Vec::<Value>::new());
        assert!(h.state().ui.status_error && h.state().ui.status.contains("browser"), "{}", h.state().ui.status);
    });
}

/// The button is enabled by the documents open at the opening; a press with none open now says so.
#[test]
fn add_open_files_with_no_document_left_says_so() {
    en(|| {
        let (mut h, id, _) = files_dialog(1, []);
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        assert!(enabled(&h, "Add Open Files"));
        press(&mut h, "Add Open Files");
        assert_eq!(listed(&h, id), Vec::<Value>::new());
        assert_eq!((h.state().ui.status.as_str(), h.state().ui.status_error), ("Open a document first", true));
    });
}

/// Open Documents places the documents open now: one closed and another opened leaves the count as it was, and OK is
/// held all the same.
#[test]
fn ok_with_open_documents_after_a_swap_of_documents_keeps_the_dialog_open() {
    en(|| {
        let (mut h, id, _) = files_dialog(2, []);
        set(&mut h, id, USE, json!("openDocuments"));
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
        new_document(h.state_mut(), "Other", "#00ff00");
        assert_eq!(h.state().session.documents().len(), 2, "as many as at the opening");
        assert!(ok(&mut h, id).is_err(), "OK is held");
        assert_eq!(alerts(&h), ["The open documents changed since this dialog opened. Close it and open it again."]);
        assert!(is_open(&h, id) && h.state().session.documents().len() == 2, "the dialog stays and no sheet was made");
    });
}
