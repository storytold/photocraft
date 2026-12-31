//! #30931: an `.shc` file dropped on the tab strip appends its contours to the contour list. The document and its
//! history stay as they are, a short message says how many were added, and a damaged file is refused by name. On the
//! canvas and on the window the file is handled as before.

use super::*;
use crate::file_open::{DropRoute, DropTo};
use serde_json::json;

fn names(app: &mut PhotocraftApp) -> Vec<String> {
    let list = app.run("layer.layerStyle.contours.list", json!({})).unwrap();
    list["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

fn file(name: &str, bytes: &[u8]) -> craft::ui::runtime::drag::OsFile {
    let mut f = craft::ui::runtime::drag::OsFile::default();
    f.name = name.into();
    f.bytes = Some(bytes.to_vec().into());
    f
}

/// An app with a document and one contour of its own ("Mine"), and the bytes of an `.shc` holding "Wave" and "Ramp".
fn app_and_shc() -> (Box<PhotocraftApp>, Vec<u8>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    for name in ["Wave", "Ramp"] {
        app.run("layer.layerStyle.contours.new", json!({"name": name, "contour": {"points": [[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]]}})).unwrap();
    }
    let saved = app.run("layer.layerStyle.contours.save", json!({})).unwrap();
    let bytes = photocraft_engine::paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    for name in ["Wave", "Ramp"] {
        app.run("layer.layerStyle.contours.delete", json!({"name": name})).unwrap();
    }
    app.run("layer.layerStyle.contours.new", json!({"name": "Mine", "contour": {"points": [[0.0, 1.0], [1.0, 0.0]]}})).unwrap();
    (app, bytes)
}

fn state(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.len(), st.history.past_len())
}

#[test]
fn a_contour_file_on_the_tab_strip_appends_its_contours() {
    let (mut app, shc) = app_and_shc();
    let before = state(&app);
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![file("Shapes.shc", &shc)], DropTo::Slot(0));
    assert_eq!(names(&mut app), ["Mine", "Wave", "Ramp"], "the existing contour stays, the new ones follow");
    assert_eq!(state(&app), before, "layers and history do not change");
    assert_eq!(app.session.documents().len(), 1, "no document opened");
    assert_eq!(app.ui.status, "Added 2 contours from Shapes.shc");
    assert!(!app.ui.status_error);
}

#[test]
fn a_damaged_contour_file_is_refused_by_name_and_changes_nothing() {
    let (mut app, _) = app_and_shc();
    let before = state(&app);
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![file("Broken.shc", b"not a contour file")], DropTo::Slot(0));
    let (status, is_error) = (app.ui.status.clone(), app.ui.status_error);
    assert!(is_error, "{status}");
    assert!(status.contains("Broken.shc"), "{status}");
    assert_eq!(names(&mut app), ["Mine"]);
    assert_eq!(state(&app), before);
}

#[test]
fn on_the_canvas_and_the_window_the_file_adds_no_contours() {
    let (mut app, shc) = app_and_shc();
    assert_eq!(DropTo::Canvas { at: None }.route("Shapes.shc"), DropRoute::Place, "refused as a placed file, as today");
    assert_eq!(DropTo::Window.route("Shapes.shc"), DropRoute::Open);
    let ctx = app.ctx().clone();
    for to in [DropTo::Canvas { at: None }, DropTo::Window] {
        app.open_dropped(&ctx, vec![file("Shapes.shc", &shc)], to);
        assert_eq!(names(&mut app), ["Mine"], "{to:?}");
    }
}

/// A dropped `.shc` whose path is not valid Unicode is refused with the rename hint, as other dropped files are; a
/// lossy copy of the path would name another file.
#[cfg(unix)]
#[test]
fn a_contour_file_whose_path_is_not_unicode_is_refused_with_the_rename_hint() {
    use std::os::unix::ffi::OsStrExt;
    let (mut app, _) = app_and_shc();
    let mut f = file("Shapes.shc", b"");
    f.bytes = None;
    f.path = Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/Shapes-\xff.shc")));
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![f], DropTo::Slot(0));
    let (status, is_error) = (app.ui.status.clone(), app.ui.status_error);
    assert!(is_error, "{status}");
    assert!(status.contains("not valid Unicode"), "{status}");
    assert_eq!(names(&mut app), ["Mine"]);
}
