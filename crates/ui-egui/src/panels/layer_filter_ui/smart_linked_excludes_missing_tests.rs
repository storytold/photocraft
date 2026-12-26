//! #18179: locally linked smart objects exclude missing files, including after a live link scan.

use std::path::PathBuf;

use craft::layers::ui::filter::{FilterBy, SmartKind};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use photocraft_engine::link_watch::LinkWatchExt;
use serde_json::json;

use super::tests::{filter, listed_app};
use crate::PhotocraftApp;

struct Fixture {
    _directory: tempfile::TempDir,
    found: PathBuf,
    missing: PathBuf,
    /// When the missing file was last written, as the link read it.
    missing_modified: std::time::SystemTime,
    missing_layer: LayerId,
    app: Box<PhotocraftApp>,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let found = directory.path().join("local.png");
    let missing = directory.path().join("missing.png");
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#ff0000"})).unwrap();
    s.execute("file.saveACopy", json!({"path": found.to_string_lossy(), "layers": false})).unwrap();
    std::fs::copy(&found, &missing).unwrap();

    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    for (command, path, name) in [("file.placeEmbedded", &found, "Embedded"), ("file.placeLinked", &found, "Local"), ("file.placeLinked", &missing, "Missing")]
    {
        s.execute(command, json!({"path": path.to_string_lossy()})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": layer.0, "name": name})).unwrap();
    }
    let missing_layer = s.active().unwrap().active_layer.unwrap();
    let missing_modified = std::fs::metadata(&missing).unwrap().modified().unwrap();
    std::fs::remove_file(&missing).unwrap();
    s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    let app = PhotocraftApp::new(s, crate::Services::default());
    Fixture { _directory: directory, found, missing, missing_modified, missing_layer, app }
}

fn smart(app: &mut PhotocraftApp, kinds: &[SmartKind]) -> Vec<String> {
    app.ui.layer_filter = filter(FilterBy::SmartObject, |f| f.smart = kinds.to_vec());
    listed_app(app)
}

#[test]
fn linked_and_missing_are_disjoint_and_combined_as_a_union() {
    let mut f = fixture();
    assert_eq!(smart(&mut f.app, &[SmartKind::Linked]), ["Local"]);
    assert_eq!(smart(&mut f.app, &[SmartKind::Missing]), ["Missing"]);
    assert_eq!(smart(&mut f.app, &[SmartKind::Linked, SmartKind::Missing]), ["Missing", "Local"]);
    assert_eq!(smart(&mut f.app, &[SmartKind::Embedded]), ["Embedded"]);
    assert_eq!(smart(&mut f.app, &[]), ["Missing", "Local", "Embedded", "Pixel", "Background"]);
}

/// Puts the missing file back and lets the automatic scan find it.
fn restore(f: &mut Fixture) {
    // The same file comes back, its time of writing included: `std::fs::copy` keeps that time on Windows only, and a
    // file written since the link read it is out of date, which lists only as out of date (#18180).
    std::fs::copy(&f.found, &f.missing).unwrap();
    std::fs::File::options().write(true).open(&f.missing).unwrap().set_modified(f.missing_modified).unwrap();
    f.app.session.start_link_scan();
    let started = std::time::Instant::now();
    loop {
        if let Some(result) = f.app.session.poll_link_scan() {
            result.unwrap();
            break;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "the link scan never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_restored_file_rejoins_linked_locally_after_the_automatic_scan() {
    let mut f = fixture();
    assert_eq!(smart(&mut f.app, &[SmartKind::Linked]), ["Local"]);
    let before = f.app.session.missing_links_revision();
    restore(&mut f);
    assert_ne!(f.app.session.missing_links_revision(), before, "the panel's model invalidates when missing links change");
    assert_eq!(listed_app(&f.app), ["Missing", "Local"]);
    assert!(smart(&mut f.app, &[SmartKind::Missing]).is_empty());
}

#[test]
fn relinking_a_missing_layer_lists_it_locally_at_once() {
    let mut f = fixture();
    assert_eq!(smart(&mut f.app, &[SmartKind::Linked]), ["Local"]);
    f.app.run("layer.smartObjects.relinkToFile", json!({"layer": f.missing_layer.0, "path": f.found.to_string_lossy()})).unwrap();
    assert_eq!(listed_app(&f.app), ["Missing", "Local"]);
    assert!(smart(&mut f.app, &[SmartKind::Missing]).is_empty());
}

/// The panel keeps its model across a filter change: a model built under the Kind filter still knows which linked
/// files are missing, so switching to Smart Object > Missing lists the missing row right away, and Linked leaves it
/// out.
#[test]
fn switching_from_kind_to_smart_object_missing_keeps_the_missing_rows() {
    use craft::layers::ui::tree::LayerTree;
    let fx = fixture();
    let st = fx.app.session.active().unwrap();
    let kind = filter(FilterBy::Kind, |_| {});
    let tree = crate::panels::layers_tree::PhotoLayers::new(&fx.app, st, &kind, false, None);
    let missing = filter(FilterBy::SmartObject, |f| f.smart = vec![SmartKind::Missing]);
    let linked = filter(FilterBy::SmartObject, |f| f.smart = vec![SmartKind::Linked]);
    assert!(tree.listed(&fx.missing_layer, &missing), "the missing row lists as missing after the switch");
    assert!(!tree.listed(&fx.missing_layer, &linked), "the missing row is not listed as linked after the switch");
}

/// #27780: the scan takes the selected layer out of the list, so it does not stay selected.
#[test]
fn a_selected_missing_layer_is_deselected_once_its_file_is_back() {
    let mut f = fixture();
    let ctx = f.app.ctx().clone();
    assert_eq!(smart(&mut f.app, &[SmartKind::Missing]), ["Missing"]);
    crate::layer_filter_ui::settle::settle(&mut f.app, &ctx);
    assert_eq!(f.app.session.active().unwrap().selected_layers(), [f.missing_layer]);
    restore(&mut f);
    crate::layer_filter_ui::settle::settle(&mut f.app, &ctx);
    assert!(f.app.session.active().unwrap().selected_layers().is_empty());
}
