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

fn control(app: &mut PhotocraftApp, method: &str, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("an immediate reply") };
    reply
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

    // A click on the greyed row is refused with the reason; a script saves an unchanged document as before.
    let refused = control(h.state_mut(), "ui.menu.invoke", json!({"id": "file.save"}));
    assert!(refused["ok"] == false && refused.to_string().contains("no unsaved changes"), "{refused}");
    assert_eq!(disk.borrow()[FILE], 2);
    let reply = control(h.state_mut(), "engine.execute", json!({"command": "file.save"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(disk.borrow()[FILE], 3);

    // An open transform box is a change Save applies first, though the document itself is still unchanged.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    press_save(&mut h);
    assert!(!enabled(h.state()));
    let ctx = h.ctx.clone();
    crate::transform_tool::begin(h.state_mut(), &ctx).unwrap();
    assert!(!enabled(h.state()), "an untouched box changes nothing");
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(1.0, 0.0)));
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert!(enabled(h.state()));
    let (written, unmoved) = (disk.borrow()[FILE], h.state().session.active().unwrap().doc.clone());
    press_save(&mut h);
    for _ in 0..200 {
        if disk.borrow()[FILE] > written {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    assert_eq!(disk.borrow()[FILE], written + 1);
    assert!(h.state().ui.transform.is_none(), "the box is applied");
    assert!(!Arc::ptr_eq(&unmoved, &h.state().session.active().unwrap().doc), "and its change is in the document");
    assert!(!enabled(h.state()));

    // Another app removes the file while a changed box is open: the row knows once the box is cancelled.
    crate::transform_tool::begin(h.state_mut(), &ctx).unwrap();
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(1.0, 0.0)));
    disk.borrow_mut().clear();
    for focused in [false, true] {
        h.input_mut().focused = focused;
        h.run_steps(1);
        assert!(enabled(h.state()));
    }
    crate::transform_tool::cancel(h.state_mut());
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert!(enabled(h.state()));
}

/// A drawing the Pen has open is written by Save, though it does not mark the document as changed: Save stays available
/// and its key writes the file.
#[test]
fn save_stays_available_while_a_pen_drawing_the_document_lacks_is_open() {
    use crate::canvas::testing;
    for mode in [craft::draw::ui::VectorMode::Path, craft::draw::ui::VectorMode::Shape] {
        let (mut app, _files, disk) = app();
        app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
        app.sync_views();
        disk.borrow_mut().insert(FILE.into(), 1);
        app.opened_from(FILE);
        app.ui.tool = crate::state::Tool::CurvaturePen;
        app.ui.tool_options.vector_mode = mode;
        assert!(!enabled(&app), "{mode:?}: nothing drawn yet");

        // One anchor is no path yet.
        testing::click(&mut app, [10.0, 30.0], Modifiers::NONE);
        assert!(!enabled(&app), "{mode:?}: one anchor");
        for at in [[25.0, 15.0], [40.0, 30.0]] {
            testing::click(&mut app, at, Modifiers::NONE);
        }
        assert!(!app.session.active().unwrap().is_dirty(), "{mode:?}: the drawing is not in the document");
        assert!(enabled(&app), "{mode:?}: Save writes the drawing");

        testing::key(&mut app, Key::S, Modifiers::COMMAND);
        assert_eq!(disk.borrow()[FILE], 2, "{mode:?}: the key wrote the file");
        assert!(!app.session.active().unwrap().is_dirty(), "{mode:?}");
        assert!(!enabled(&app), "{mode:?}: the document is what the file holds");
    }
}

#[test]
fn save_stays_available_for_an_unchanged_document_its_file_no_longer_holds() {
    let (app, _files, disk) = app();
    let mut h = app_harness(app);
    disk.borrow_mut().insert(FILE.into(), 5);
    h.state_mut().opened_from(FILE);
    assert!(!enabled(h.state()));

    // Removed by another app: the key asks the disk at the press and writes it again.
    disk.borrow_mut().clear();
    press_save(&mut h);
    assert_eq!(disk.borrow().get(FILE), Some(&1));

    // The row follows once the window has the focus back.
    disk.borrow_mut().insert(FILE.into(), 7);
    h.state_mut().opened_from(FILE);
    assert!(!enabled(h.state()));
    disk.borrow_mut().clear();
    h.input_mut().focused = false;
    h.run_steps(1);
    h.input_mut().focused = true;
    h.run_steps(1);
    assert!(enabled(h.state()));
    press_save(&mut h);
    assert_eq!(disk.borrow().get(FILE), Some(&1));
    assert!(!enabled(h.state()));

    // Opened from bytes, a document has its source's name and no path.
    let doc = (*h.state().session.active().unwrap().doc).clone();
    h.state_mut().session.add_document(doc, None);
    assert!(enabled(h.state()));
    h.state_mut().session.active_mut().unwrap().source_filename = Some("a.psd".into());
    assert!(!enabled(h.state()));

    // A document a command made with content of its own has no file yet.
    h.state_mut().run("image.duplicate", json!({})).unwrap();
    h.state_mut().run("channel.split", json!({})).unwrap();
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert!(enabled(h.state()));
}
