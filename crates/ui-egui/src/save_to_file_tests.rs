//! Save Changes to File Automatically (#13563): the timer saves the document in front to its own
//! `.pcraft` file once the interval passes, and leaves documents File › Save would ask about alone.

use crate::{PhotocraftApp, Services, menus, save_to_file};
use photocraft_engine::Session;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use web_time::{Duration, Instant};

/// An app whose writes land in `written` (the paths written, in order).
fn app(written: &Rc<RefCell<Vec<String>>>) -> Box<PhotocraftApp> {
    let log = written.clone();
    let mut app = PhotocraftApp::new(
        Session::new(),
        Services {
            export: Some(Box::new(|doc, path, _| {
                photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
            })),
            write: Some(Box::new(move |path, _| {
                log.borrow_mut().push(path.to_string());
                Ok(())
            })),
            ..Default::default()
        },
    );
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-1"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

/// Turns the preference on with a one-minute interval.
fn turn_on(app: &mut PhotocraftApp) {
    app.session.prefs.edit(|p| {
        p.file_handling.save_to_file_automatically = true;
        p.file_handling.save_to_file_minutes = 1;
    });
}

fn dirty(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|d| d.is_dirty())
}

#[test]
fn a_pcraft_document_is_saved_to_its_file_once_the_interval_passes() {
    let written = Rc::new(RefCell::new(Vec::new()));
    let mut app = app(&written);
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art/a.pcraft"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let before = written.borrow().len();
    let t0 = Instant::now();
    // Off by default: no timer, nothing written.
    assert!(save_to_file::tick(&mut app, &ctx, t0).is_none());
    turn_on(&mut app);
    // The first round starts the clock; nothing is written before the interval has passed.
    save_to_file::tick(&mut app, &ctx, t0);
    save_to_file::tick(&mut app, &ctx, t0 + Duration::from_secs(59));
    assert_eq!(written.borrow().len(), before, "nothing is written before the interval has passed");
    assert!(dirty(&app));
    save_to_file::tick(&mut app, &ctx, t0 + Duration::from_secs(60));
    assert!(written.borrow()[before..].iter().any(|p| p == "art/a.pcraft"), "the document's own file is written: {:?}", written.borrow());
    assert!(!dirty(&app), "the document has no unsaved changes once saved");
    assert!(!app.dialog_open(), "nothing was asked");
}

#[test]
fn documents_file_save_would_ask_about_are_left_alone() {
    // Never saved: File › Save would ask where. Saved as PSD: not the native file.
    for path in [None, Some("art/a.psd")] {
        let written = Rc::new(RefCell::new(Vec::new()));
        let mut app = app(&written);
        let ctx = app.ctx().clone();
        if let Some(path) = path {
            menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": path})).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
        }
        let before = written.borrow().len();
        turn_on(&mut app);
        let t0 = Instant::now();
        save_to_file::tick(&mut app, &ctx, t0);
        save_to_file::tick(&mut app, &ctx, t0 + Duration::from_secs(61));
        assert_eq!(written.borrow().len(), before, "{path:?}: nothing is written");
        assert!(dirty(&app), "{path:?}: the changes stay unsaved");
        assert!(!app.dialog_open(), "{path:?}: nothing was asked");
    }
}
