//! #14182: Contact Sheet II's Save… and Load… open pickers titled "Save Contact Sheet Settings" and "Load Contact
//! Sheet Settings", as the reference does. The requests are read from a scripted file service, so no dialog opens.

use std::sync::Arc;

use craft::host::{FileFilter, PickKind, PickRequest, Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::contact_sheet_layout_tests::{H, harness};
use crate::PhotocraftApp;

/// Contact Sheet II open from the menu, over a file service that keeps its dialogs open.
fn opened() -> (H, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, super::COMMAND, json!({})).unwrap();
    (harness(app), files)
}

/// Clicks the dialog's button `label` and returns the request the file service got.
fn click(h: &mut H, files: &ScriptedFiles, label: &str) -> PickRequest {
    let before = files.requests().len();
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(3);
    let requests = files.requests();
    assert_eq!(requests.len(), before + 1, "{label} asks for one file");
    requests.into_iter().next_back().unwrap()
}

/// Cancels the open picker, so the next one can open (one dialog at a time).
fn cancel(h: &mut H, files: &ScriptedFiles) {
    files.answer(Picked::Cancelled).expect("a dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

#[test]
fn save_asks_for_a_picker_titled_save_contact_sheet_settings_suggesting_the_xml_name() {
    let (mut h, files) = opened();
    let request = click(&mut h, &files, "Save…");
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(request.title.as_deref(), Some("Save Contact Sheet Settings"));
    assert_eq!(request.file_name.as_deref(), Some("Contact Sheet II.xml"));
    assert_eq!(request.suggested_extension.as_deref(), Some("xml"));
    assert_eq!(request.filters.first().map(|f| f.extensions.clone()), Some(vec!["xml".to_owned()]), "XML is the type the picker starts on");
}

#[test]
fn load_asks_for_a_picker_titled_load_contact_sheet_settings_filtered_to_xml() {
    let (mut h, files) = opened();
    let request = click(&mut h, &files, "Load…");
    assert_eq!(request.kind, PickKind::Open);
    assert_eq!(request.title.as_deref(), Some("Load Contact Sheet Settings"));
    assert_eq!(request.filters, [FileFilter::new("Supported Files", &["xml"])]);
}

#[test]
fn only_the_title_is_new_and_the_other_pickers_keep_the_system_title() {
    let (mut h, files) = opened();
    // A recent file, so the open picker has a folder to start in (the folder of the most recent file).
    *h.state_mut().ui.recent_files = vec!["/photos/session/image.psd".to_owned()];
    let save = click(&mut h, &files, "Save…");
    cancel(&mut h, &files);
    let load = click(&mut h, &files, "Load…");
    assert_eq!(load.directory.as_deref(), Some(std::path::Path::new("/photos/session")), "Load… starts in the most recent file's folder");
    cancel(&mut h, &files);

    // The same pickers untitled: everything else is as before.
    h.state_mut().pick_save("Contact Sheet II.xml", |_, _| Ok(json!(null))).unwrap();
    let plain_save = files.requests().pop().unwrap();
    assert_eq!(plain_save.title, None, "the plain save picker keeps the system title");
    assert_eq!(PickRequest { title: None, ..save }, plain_save);
    cancel(&mut h, &files);

    h.state_mut().pick_file_bytes_filtered(&["xml"], |_, _, _| Ok(json!(null))).unwrap();
    let plain_load = files.requests().pop().unwrap();
    assert_eq!(plain_load.title, None, "the plain filtered picker keeps the system title");
    assert_eq!(PickRequest { title: None, ..load }, plain_load);
}
