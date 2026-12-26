//! #18180: the Smart Object filter's out-of-date button lists the linked smart objects whose file changed while their
//! document was closed, and only those: not linked locally, not missing. Update All Modified Content moves them back
//! to linked locally at once.

use std::path::Path;

use craft::layers::ui::filter::{FilterBy, SmartKind};
use photocraft_engine::Session;
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

fn png(path: &Path, color: &str) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": color})).unwrap();
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy(), "layers": false})).unwrap();
}

/// Embedded, Local, Stale and Missing smart objects over a pixel layer, saved and opened again after Stale's file
/// changed and Missing's file went away.
fn app() -> (tempfile::TempDir, Box<PhotocraftApp>) {
    let directory = tempfile::tempdir().unwrap();
    let file = |name: &str| directory.path().join(name);
    for name in ["local.png", "stale.png", "missing.png"] {
        png(&file(name), "#ff0000");
    }
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    for (command, path, name) in [
        ("file.placeEmbedded", "local.png", "Embedded"),
        ("file.placeLinked", "local.png", "Local"),
        ("file.placeLinked", "stale.png", "Stale"),
        ("file.placeLinked", "missing.png", "Missing"),
    ] {
        s.execute(command, json!({"path": file(path).to_string_lossy()})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": layer.0, "name": name})).unwrap();
    }
    let saved = file("doc.pcraft");
    s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
    s.close(0);
    std::thread::sleep(std::time::Duration::from_millis(30));
    png(&file("stale.png"), "#0000ff");
    std::fs::remove_file(file("missing.png")).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "doc.pcraft", &bytes, None, Some(saved.to_string_lossy().into_owned())).unwrap();
    s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    (directory, PhotocraftApp::new(s, crate::Services::default()))
}

fn smart(app: &mut PhotocraftApp, kinds: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = kinds.to_vec());
    listed_app(app)
}

#[test]
fn out_of_date_linked_locally_and_missing_list_apart_and_combine_as_a_union() {
    let (_directory, mut app) = app();
    assert_eq!(smart(&mut app, &[SmartKind::OutOfDate]), ["Stale"]);
    assert_eq!(smart(&mut app, &[SmartKind::Linked]), ["Local"], "an out-of-date layer is not linked locally");
    assert_eq!(smart(&mut app, &[SmartKind::Missing]), ["Missing"], "an out-of-date layer is not missing");
    assert_eq!(smart(&mut app, &[SmartKind::Linked, SmartKind::OutOfDate]), ["Stale", "Local"]);
}

#[test]
fn update_all_modified_content_moves_the_layer_to_linked_locally_at_once() {
    let (_directory, mut app) = app();
    assert_eq!(smart(&mut app, &[SmartKind::OutOfDate]), ["Stale"]);
    app.run("layer.smartObjects.updateAllModifiedContent", json!({})).unwrap();
    assert!(listed_app(&app).is_empty(), "the out-of-date list drops it");
    assert_eq!(smart(&mut app, &[SmartKind::Linked]), ["Stale", "Local"]);
}
