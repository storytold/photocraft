//! #29977, #26071: File > Save is enabled exactly while the document has unsaved changes, as in the reference. Greyed,
//! its key writes nothing, asks nothing and reports no error; scripted saves still write.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::ScriptedFiles;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use crate::control::{ControlRequest, Reply};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services, menus};

const FILE: &str = "/pics/a.psd";

/// How many times each path was written, standing in for its size and time.
type Disk = Rc<RefCell<HashMap<String, u64>>>;

/// An app with an untouched new document, over a fake disk.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Disk) {
    let disk = Disk::default();
    let (wrote, read) = (disk.clone(), disk.clone());
    let files = Arc::new(ScriptedFiles::held());
    let services = Services {
        export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new())))),
        write: Some(Box::new(move |path: &str, _: &[u8]| {
            *wrote.borrow_mut().entry(path.to_string()).or_default() += 1;
            Ok(())
        })),
        file_stamp: Some(Box::new(move |path| read.borrow().get(path).map(|&len| crate::FileStamp { len, modified: None }))),
        files: Some(files.clone()),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files, disk)
}

fn enabled(app: &PhotocraftApp) -> bool {
    let rows = menus::menu_rows(app);
    menus::row(&rows, "file.save").expect("File > Save").enabled
}

fn press_save(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    tap(h, Key::S, Modifiers::COMMAND);
}

#[test]
fn save_is_greyed_and_its_key_quiet_until_something_changes() {
    let (app, files, disk) = app();
    let mut h = app_harness(app);
    let status = h.state().ui.status.clone();
    // A new document nobody changed.
    assert!(!enabled(h.state()));
    press_save(&mut h);
    assert!(files.requests().is_empty(), "no Save dialog");

    // A document opened from a file.
    disk.borrow_mut().insert(FILE.into(), 1);
    h.state_mut().opened_from(FILE);
    assert!(!enabled(h.state()));
    assert!(menus::is_enabled(h.state(), "file.saveAs") && menus::is_enabled(h.state(), "file.saveACopy"));
    press_save(&mut h);
    assert_eq!(disk.borrow()[FILE], 1, "the file is left alone");
    assert!(!h.state().dialog_open() && !h.state().ui.status_error);
    assert_eq!(h.state().ui.status, status);

    // A change enables it, and undoing the change leaves it enabled.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    assert!(enabled(h.state()));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(enabled(h.state()));
    press_save(&mut h);
    assert_eq!(disk.borrow()[FILE], 2);
    assert!(!enabled(h.state()), "saved: greyed until the next change");

    // A script saves an unchanged document as before.
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("engine.execute", json!({"command": "file.save"}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(disk.borrow()[FILE], 3);
}

#[test]
fn save_stays_available_for_an_unchanged_document_its_file_no_longer_holds() {
    let (app, _files, disk) = app();
    let mut h = app_harness(app);
    disk.borrow_mut().insert(FILE.into(), 1);
    h.state_mut().opened_from(FILE);
    assert!(!enabled(h.state()));

    // Removed by another app: the key writes it again, and the row follows once the window has the focus back.
    disk.borrow_mut().clear();
    h.event(egui::Event::WindowFocused(false));
    h.run_steps(1);
    h.event(egui::Event::WindowFocused(true));
    h.run_steps(1);
    assert!(enabled(h.state()));
    press_save(&mut h);
    assert_eq!(disk.borrow().get(FILE), Some(&1));
    assert!(!enabled(h.state()));

    // A document a command made with content of its own has no file yet.
    h.state_mut().run("image.duplicate", json!({})).unwrap();
    h.state_mut().run("channel.split", json!({})).unwrap();
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert!(enabled(h.state()));
}
