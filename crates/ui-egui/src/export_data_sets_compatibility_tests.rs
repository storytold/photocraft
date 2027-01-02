//! #13763: the Data Sets as Files dialog's Compatibility checkboxes. Unix writes every space of a file
//! name as a hyphen; without it the names keep their spaces.
use crate::PhotocraftApp;
use serde_json::json;
use std::path::{Path, PathBuf};

const EXPORT: &str = "file.export.dataSetsAsFiles";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-13763-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// Exports the document's data sets through the form into `out`, with the Unix box as given.
fn export(unix: bool, out: &Path) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Data Set 1", "values": []}, {"name": "Data Set 2", "values": []}]})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, EXPORT, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(out)).unwrap();
    if unix {
        app.framework.dialogs.set_json_field(&ctx, dialog, crate::view_cmds::dialogs::DATA_SETS_UNIX, json!(true)).unwrap();
    }
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unix_compatibility_writes_spaces_as_hyphens() {
    let plain = scratch("plain");
    export(false, &plain);
    let unix = scratch("unix");
    export(true, &unix);
    let (plain, unix) = (files(&plain), files(&unix));
    assert_eq!(plain.len(), 2, "{plain:?}");
    assert!(plain.iter().all(|name| name.contains(' ')), "without Unix the names keep their spaces: {plain:?}");
    assert!(unix.iter().all(|name| !name.contains(' ')), "Unix writes no spaces: {unix:?}");
    let hyphened: Vec<String> = plain.iter().map(|name| name.replace(' ', "-")).collect();
    assert_eq!(unix, hyphened, "each space became a hyphen, and nothing else changed");
}
