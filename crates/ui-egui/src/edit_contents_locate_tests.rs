//! #31387: Edit Contents on a linked smart object whose file is missing asks where the file is, in a picker titled
//! "Locate Missing File" and the file's name, starting in the file's old folder while that folder exists. The file
//! chosen is linked as Relink to File links it and its contents open; Cancel changes nothing. Automation and the
//! command line keep the engine's error. The requests are read from a scripted file service, so no dialog opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use photocraft_doc::{LayerContent, LayerId, SmartSource};
use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

const COMMAND: &str = "layer.smartObjects.editContents";

/// Writes an 8x6 PNG to `path`.
fn write_png(path: &Path) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy(), "layers": false})).unwrap();
}

struct Fixture {
    dir: tempfile::TempDir,
    /// The file the smart object links to, removed unless `keep` was asked.
    linked: PathBuf,
    layer: LayerId,
    app: Box<PhotocraftApp>,
    files: Arc<ScriptedFiles>,
}

/// A document with a smart object linked to `assets/logo.png` in a fresh folder. The file is removed unless `keep`;
/// with `drop_folder` its folder goes too. Recent files name `recent/last.pcraft`.
fn fixture(keep: bool, drop_folder: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    let linked = assets.join("logo.png");
    write_png(&linked);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("file.placeLinked", json!({"path": linked.to_string_lossy()})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    if !keep {
        std::fs::remove_file(&linked).unwrap();
    }
    if drop_folder {
        std::fs::remove_dir(&assets).unwrap();
    }
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(s, Services { files: Some(files.clone()), ..Default::default() });
    let recent = dir.path().join("recent");
    std::fs::create_dir(&recent).unwrap();
    *app.ui.recent_files = vec![recent.join("last.pcraft").to_string_lossy().into_owned()];
    Fixture { dir, linked, layer, app, files }
}

fn invoke(app: &mut PhotocraftApp, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, COMMAND, params)
}

/// The path the first document's smart object links to.
fn link(app: &PhotocraftApp, layer: LayerId) -> String {
    let doc = &app.session.documents()[0].doc;
    match &doc.layer(layer).unwrap().content {
        LayerContent::Smart(sm) => match &sm.source {
            SmartSource::Linked { path } => path.clone(),
            SmartSource::Embedded { .. } => panic!("embedded"),
        },
        _ => panic!("not a smart object"),
    }
}

#[test]
fn a_missing_file_asks_where_it_is_starting_in_its_folder() {
    let mut f = fixture(false, false);
    // From the menu and from the Layers panel, which names the layer.
    for params in [json!({}), json!({"layer": f.layer.0})] {
        invoke(&mut f.app, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        let request = f.files.requests().pop().expect("a picker");
        assert_eq!(request.kind, PickKind::Open, "one file");
        assert_eq!(request.title.as_deref(), Some("Locate Missing File logo.png"));
        assert_eq!(request.directory.as_deref(), Some(f.linked.parent().unwrap()), "the file's old folder");
        f.files.answer(Picked::Cancelled).expect("a dialog is open");
        f.app.poll_file_dialog();
    }
}

#[test]
fn a_gone_folder_starts_in_the_recent_folder() {
    let mut f = fixture(false, true);
    invoke(&mut f.app, json!({})).unwrap();
    let request = f.files.requests().pop().expect("a picker");
    assert_eq!(request.title.as_deref(), Some("Locate Missing File logo.png"));
    assert_eq!(request.directory.as_deref(), Some(f.dir.path().join("recent").as_path()));
}

#[test]
fn the_chosen_file_is_linked_and_its_contents_open() {
    let mut f = fixture(false, false);
    let moved = f.dir.path().join("moved.png");
    write_png(&moved);
    invoke(&mut f.app, json!({})).unwrap();
    f.files.answer(Picked::Paths(vec![moved.clone()])).expect("a dialog is open");
    f.app.poll_file_dialog();
    assert!(!f.app.ui.status_error, "{}", f.app.ui.status);
    assert_eq!(link(&f.app, f.layer), moved.to_string_lossy());
    assert_eq!(f.app.session.documents()[0].history.undo_label(), Some("Relink to File"));
    assert_eq!(f.app.session.documents().len(), 2, "the contents opened");
    let child = f.app.session.active().unwrap();
    assert_eq!(child.doc.name, "moved.png");
    assert!(f.app.session.smart_links.iter().any(|l| l.child == child.doc.id && l.layer == f.layer));
}

#[test]
fn cancel_changes_nothing_and_shows_no_error() {
    let mut f = fixture(false, false);
    let steps = f.app.session.active().unwrap().history.undo_label().map(str::to_owned);
    invoke(&mut f.app, json!({})).unwrap();
    f.files.answer(Picked::Cancelled).expect("a dialog is open");
    f.app.poll_file_dialog();
    assert!(!f.app.ui.status_error, "{}", f.app.ui.status);
    assert_eq!(link(&f.app, f.layer), f.linked.to_string_lossy());
    assert_eq!(f.app.session.documents().len(), 1);
    assert_eq!(f.app.session.active().unwrap().history.undo_label().map(str::to_owned), steps);
}

#[test]
fn automation_and_the_command_line_get_the_error_without_a_dialog() {
    let mut f = fixture(false, false);
    // The control channel's engine.execute, a script.
    let error = f.app.run(COMMAND, json!({})).unwrap_err();
    assert!(error.contains("unavailable"), "{error}");
    // Injected input through the menu.
    f.app.automation_input = true;
    assert!(invoke(&mut f.app, json!({})).is_err());
    f.app.automation_input = false;
    assert!(f.files.requests().is_empty(), "no picker");
    // The command line runs the engine alone.
    let file = f.dir.path().join("cli.png");
    write_png(&file);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("file.placeLinked", json!({"path": file.to_string_lossy()})).unwrap();
    std::fs::remove_file(&file).unwrap();
    let error = s.execute(COMMAND, json!({})).unwrap_err().to_string();
    assert!(error.contains("unavailable"), "{error}");
    assert_eq!(f.app.session.documents().len(), 1);
}

#[test]
fn a_file_that_is_there_opens_as_before() {
    let mut f = fixture(true, false);
    invoke(&mut f.app, json!({})).unwrap();
    assert!(f.files.requests().is_empty(), "no picker");
    assert_eq!(f.app.session.documents().len(), 2);
    assert_eq!(f.app.session.active().unwrap().doc.name, "logo.png");
}

#[test]
fn embedded_contents_open_as_before() {
    let mut f = fixture(true, false);
    f.app.run("file.placeEmbedded", json!({"path": f.linked.to_string_lossy()})).unwrap();
    std::fs::remove_file(&f.linked).unwrap();
    invoke(&mut f.app, json!({})).unwrap();
    assert!(f.files.requests().is_empty(), "no picker");
    assert_eq!(f.app.session.documents().len(), 2);
}

#[test]
fn contents_opened_and_closed_before_the_file_went_ask_again() {
    let mut f = fixture(true, false);
    invoke(&mut f.app, json!({})).unwrap();
    assert_eq!(f.app.session.documents().len(), 2, "the contents opened");
    f.app.run("file.close", json!({"save": false})).unwrap();
    assert_eq!(f.app.session.documents().len(), 1);
    std::fs::remove_file(&f.linked).unwrap();
    invoke(&mut f.app, json!({})).unwrap();
    let request = f.files.requests().pop().expect("a picker");
    assert_eq!(request.title.as_deref(), Some("Locate Missing File logo.png"));
}
