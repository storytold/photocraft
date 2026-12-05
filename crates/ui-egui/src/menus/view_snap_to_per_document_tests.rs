//! View > Snap To belongs to each open document (#19610): switching documents shows and snaps by
//! that document's targets, and a new document starts with the active document's.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const TARGETS: [&str; 5] = ["guides", "grid", "layers", "slices", "documentBounds"];

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    app.sync_views();
}

fn activate(app: &mut PhotocraftApp, index: usize) {
    app.run("document.activate", json!({"document": index})).unwrap();
    app.sync_views();
}

fn menu(app: &mut PhotocraftApp, id: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap()
}

/// The checked Snap To targets of the active document, as the menu shows them.
fn checked(app: &PhotocraftApp) -> Vec<bool> {
    TARGETS.iter().map(|k| crate::view_cmds::checked(app, &format!("view.snapTo.{k}")).unwrap()).collect()
}

#[test]
fn each_document_keeps_its_own_targets_and_a_new_one_starts_with_the_active_ones() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": false}));
    let first = checked(&app);

    new_document(&mut app);
    assert_eq!(checked(&app), first, "a new document starts with the active document's targets");

    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    let second = checked(&app);
    assert_ne!(second, first, "the second document changed a target");

    activate(&mut app, 0);
    assert_eq!(checked(&app), first, "the first document keeps its targets after the second changes its own");
    assert!(crate::canvas::snap_ui::options(&app).layers, "the first document snaps by its own targets");

    activate(&mut app, 1);
    assert_eq!(checked(&app), second, "the second document keeps its change");
    assert!(!crate::canvas::snap_ui::options(&app).layers, "the second document snaps by its own targets");

    // With no document open, the next one starts with the targets of the last one used: close the
    // first document, then the second.
    activate(&mut app, 0);
    for _ in 0..2 {
        app.run("file.close", json!({"save": false})).unwrap();
    }
    assert!(app.session.active().is_none());
    new_document(&mut app);
    assert_eq!(checked(&app), second, "a new document after all closed takes the last used targets");
}

/// One automation batch runs `document.activate` and `file.new` with no frame in between: the new
/// document starts with the targets of the document activated just before it, not of the one active
/// before that.
#[test]
fn a_document_created_right_after_an_activation_in_the_same_batch_takes_the_activated_targets() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": false}));
    let first = checked(&app);
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": true}));
    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    let second = checked(&app);
    assert_ne!(second, first, "the two documents' targets differ");

    app.run("document.activate", json!({"document": 0})).unwrap();
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    assert_eq!(checked(&app), first, "the new document starts with the activated document's targets");
    app.sync_views();
    activate(&mut app, 1);
    assert_eq!(checked(&app), second, "the document active before the activation keeps its targets");
}
