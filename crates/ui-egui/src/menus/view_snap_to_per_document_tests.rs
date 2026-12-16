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
    assert!(crate::canvas::snap_ui::options(&app, app.session.active().map(|st| st.doc.id)).layers, "the first document snaps by its own targets");

    activate(&mut app, 1);
    assert_eq!(checked(&app), second, "the second document keeps its change");
    assert!(!crate::canvas::snap_ui::options(&app, app.session.active().map(|st| st.doc.id)).layers, "the second document snaps by its own targets");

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

/// An action plays `document.activate` and `file.new` as its own steps, which run on the engine
/// without passing through the app's commands: the new document still starts with the targets of
/// the document the action activated.
#[test]
fn a_document_an_action_creates_right_after_an_activation_takes_the_activated_targets() {
    use photocraft_engine::actions_cmds::{Action, ActionsExt};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": false}));
    let first = checked(&app);
    new_document(&mut app);
    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    assert_ne!(checked(&app), first, "the two documents' targets differ");

    let steps = vec![("document.activate".to_string(), json!({"document": 0})), ("file.new".to_string(), json!({"width": 48, "height": 32}))];
    let action = Action::new("Activate, then new", steps.into_iter().map(Into::into).collect());
    app.session.actions_mut().list.push(action).unwrap();
    app.run("actions.play", json!({"action": "Activate, then new"})).unwrap();
    assert_eq!(app.session.documents().len(), 3, "the action created a document");
    assert_eq!(checked(&app), first, "the new document starts with the activated document's targets");
}

/// Several documents opened together, with no sync between them, are background tabs until shown:
/// each keeps the targets that were active when it opened, not later changes to the active document.
#[test]
fn documents_opened_together_keep_the_targets_active_when_they_opened() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": false}));
    let opened_with = checked(&app);

    for _ in 0..2 {
        app.session.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    }
    app.sync_views();
    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    let changed = checked(&app);
    assert_ne!(changed, opened_with, "the active document changed a target");

    activate(&mut app, 1);
    assert_eq!(checked(&app), opened_with, "a document opened together with the active one keeps the targets it opened with");
    activate(&mut app, 2);
    assert_eq!(checked(&app), changed, "the active document keeps its change");
}

/// One File › Open of two files, the first already open: it is activated, then the second opens
/// inline with no sync in between. The new document starts with the targets of the document the
/// open activated, not of the one active before it.
#[test]
fn a_file_opened_with_an_already_open_one_takes_the_targets_of_the_one_it_activated() {
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::Document;
    use photocraft_geom::Size;
    let services = crate::Services {
        import: Some(Box::new(|name: &str, _bytes: &[u8], _opts: &photocraft_io::ImportOptions| {
            Ok((Document::new(name, Size::new(4, 4), ColorMode::Rgb, SampleType::U8), Vec::new()))
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let dir = std::env::temp_dir().join(format!("photocraft-snap-to-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths: Vec<String> = ["first.png", "third.png"]
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, b"x").unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();

    assert_eq!(app.open_paths_in_order(&paths[..1]), 1);
    app.sync_views();
    menu(&mut app, "view.snapTo.grid", json!({"on": false}));
    let first = checked(&app);
    new_document(&mut app);
    menu(&mut app, "view.snapTo.grid", json!({"on": true}));
    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    let second = checked(&app);
    assert_ne!(second, first, "the two documents' targets differ");

    assert_eq!(app.open_paths_in_order(&paths), 1, "the already open file is shown, the other opened");
    assert_eq!(app.session.documents().len(), 3);
    assert_eq!(checked(&app), first, "the new document starts with the activated document's targets");
    app.sync_views();
    activate(&mut app, 1);
    assert_eq!(checked(&app), second, "the document active before the open keeps its targets");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ui.inspect` reports the active document's Snap To targets right after `document.activate`, also within one batch
/// with no frame or later command in between to sync them (#19610 review).
#[test]
fn inspect_reports_the_targets_of_the_document_just_activated() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    let first = checked(&app);
    new_document(&mut app);
    menu(&mut app, "view.snapTo.layers", json!({"on": false}));
    assert_ne!(checked(&app), first, "the second document changed a target");

    app.run("document.activate", json!({"document": 0})).unwrap();
    let ctx = app.ctx().clone();
    let reported = crate::control::inspect(&app, &ctx)["view"]["snap_to"]["layers"].clone();
    assert_eq!(reported, json!(true), "inspect reports the first document's Layers target, not the second's");
}
