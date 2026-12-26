//! #29958: when an asset layer is renamed or deleted, Image Assets removes the file it used to write.

use std::path::Path;

use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const ASSETS: &str = "file.generate.imageAssets";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A document with these asset layers, Image Assets on, and its first run done.
fn session(names: &[&str]) -> (Session, tempfile::TempDir, Vec<LayerId>) {
    let (mut s, ids) = document(names, &[]);
    let dir = tempfile::tempdir().unwrap();
    assets(&mut s, dir.path());
    (s, dir, ids)
}

/// A document with these layers, `empty` ones among them drawing nothing, and Image Assets allowed.
fn document(names: &[&str], empty: &[&str]) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    let ids = new_document(&mut s, names, empty);
    (s, ids)
}

/// Opens a document with these layers, as the active one.
fn new_document(s: &mut Session, names: &[&str], empty: &[&str]) -> Vec<LayerId> {
    run(s, "file.new", json!({"width": 60, "height": 60, "background": "transparent"}));
    s.edit("layers", |doc, active| {
        let format = doc.pixel_format();
        let layers = names.iter().map(|name| {
            let mut layer = Layer::raster(*name, format);
            if !empty.contains(name) {
                layer.surface_mut().unwrap().fill_rect(Rect::new(5, 10, 25, 50), &[1.0, 0.0, 0.0, 1.0]);
            }
            layer
        });
        doc.layers = layers.collect::<Vec<_>>().into();
        *active = doc.top_layer();
        Ok(())
    })
    .unwrap();
    run(s, "prefs.set", json!({"path": "plugIns.generatorEnabled", "value": true}));
    s.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

/// Writes the assets again.
fn assets(s: &mut Session, dir: &Path) {
    let reply = run(s, ASSETS, json!({"on": true, "dir": dir.to_string_lossy()}));
    assert_eq!(reply["errors"], json!([]), "{reply}");
}

fn rename(s: &mut Session, id: LayerId, name: &str) {
    run(s, "layer.setProps", json!({"layer": id.0, "name": name}));
}

fn listed(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
        let name = entry.file_name().into_string().unwrap();
        if entry.path().is_dir() { found.extend(listed(&entry.path()).into_iter().map(|file| format!("{name}/{file}"))) } else { found.push(name) }
    }
    found.sort();
    found
}

#[test]
fn renaming_or_deleting_a_layer_removes_its_old_file() {
    let (mut s, dir, id) = session(&["red.png", "blue.jpg80%", "keep.png"]);
    std::fs::write(dir.path().join("notes.txt"), "not an asset").unwrap();
    std::fs::write(dir.path().join("red_old.png"), "not of this document").unwrap();
    rename(&mut s, id[0], "red2.png");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["blue.jpg", "keep.png", "notes.txt", "red2.png", "red_old.png"]);
    run(&mut s, "layer.delete", json!({"layer": id[1].0}));
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["keep.png", "notes.txt", "red2.png", "red_old.png"]);
}

#[test]
fn a_folder_with_a_backslash_and_a_new_case_leave_no_old_file() {
    let (mut s, dir, id) = session(&["sub\\red.png", "Blue.png"]);
    rename(&mut s, id[0], "sub\\red2.png");
    rename(&mut s, id[1], "blue.png");
    assets(&mut s, dir.path());
    let files: Vec<String> = listed(dir.path()).iter().map(|file| file.to_lowercase()).collect();
    assert_eq!(files, ["blue.png", "sub/red2.png"]);
}

#[test]
fn a_hidden_layer_and_a_file_another_layer_names_keep_theirs() {
    let (mut s, dir, id) = session(&["red.png", "other.png"]);
    run(&mut s, "layer.setProps", json!({"layer": id[0].0, "visible": false}));
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["other.png", "red.png"]);
    // The two layers swap their names.
    rename(&mut s, id[0], "other.png");
    rename(&mut s, id[1], "red.png");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["other.png", "red.png"]);
}

/// The old file goes only when the new one is there, and when its layer is shown.
#[test]
fn a_failed_or_hidden_layer_keeps_its_old_file() {
    let (mut s, dir, id) = session(&["red.png", "blue.png"]);
    // A folder in the way of the new file.
    std::fs::create_dir(dir.path().join("red2.png")).unwrap();
    std::fs::write(dir.path().join("red2.png/notes.txt"), "in the way").unwrap();
    rename(&mut s, id[0], "red2.png");
    let slash = format!("{}/", dir.path().to_string_lossy());
    let reply = run(&mut s, ASSETS, json!({"on": true, "dir": slash}));
    assert_eq!(reply["errors"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(listed(dir.path()), ["blue.png", "red.png", "red2.png/notes.txt"]);
    std::fs::remove_dir_all(dir.path().join("red2.png")).unwrap();
    assets(&mut s, Path::new(&slash));
    assert_eq!(listed(dir.path()), ["blue.png", "red2.png"], "the next run removes it, also with the folder written in another way");

    run(&mut s, "layer.setProps", json!({"layer": id[1].0, "visible": false}));
    rename(&mut s, id[1], "blue2.png");
    assets(&mut s, dir.path());
    assert!(listed(dir.path()).contains(&"blue.png".into()), "hidden");
    run(&mut s, "layer.setProps", json!({"layer": id[1].0, "visible": true}));
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["blue2.png", "red2.png"], "shown again");
}

#[test]
fn switching_off_removes_nothing_and_forgets() {
    let (mut s, dir, id) = session(&["red.png"]);
    run(&mut s, ASSETS, json!({"on": false}));
    rename(&mut s, id[0], "red2.png");
    assert_eq!(listed(dir.path()), ["red.png"]);
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["red.png", "red2.png"]);
}

/// Not measured: a layer that names no file any more, a change of the `default` layer, and a file that
/// another program changed. An error does not remove a file either.
#[test]
fn the_other_cases_keep_the_file() {
    let (mut s, dir, id) = session(&["red.png", "sized.png", "default 100% + 50% half/"]);
    let all = ["half/red.png", "half/sized.png", "red.png", "sized.png"];
    assert_eq!(listed(dir.path()), all);
    rename(&mut s, id[2], "no default any more");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), all, "the default layer changed");
    rename(&mut s, id[0], "just a name");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), all, "no asset any more");

    let (mut other, folder, layer) = session(&["red.png"]);
    rename(&mut other, layer[0], "default foo.png");
    assets(&mut other, folder.path());
    assert_eq!(listed(folder.path()), ["red.png"], "a default layer now");

    std::fs::write(dir.path().join("sized.png"), "edited by hand").unwrap();
    rename(&mut s, id[1], "other.png");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["half/red.png", "other.png", "red.png", "sized.png"], "only the untouched one goes");
}

#[test]
fn closing_the_document_ends_the_right_to_remove_its_files() {
    let (mut s, _dir, _) = session(&["red.png"]);
    assert!(!s.file_menu.written_assets.is_empty(), "the first run recorded its file");
    assert!(s.close(0).is_some());
    assert!(s.file_menu.written_assets.is_empty(), "nothing of it is left to act on");
}

#[test]
fn the_same_folder_spelled_another_way_is_the_same_folder() {
    let (mut s, dir, id) = session(&["red.png"]);
    std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
    rename(&mut s, id[0], "red2.png");
    assets(&mut s, &dir.path().join("elsewhere").join(".."));
    assert_eq!(listed(dir.path()), ["red2.png"]);
}

/// A folder that is not there (a drive that is not connected) does not show that a file is gone.
#[test]
fn a_missing_folder_keeps_the_record_for_a_later_run() {
    let (mut s, dir, id) = session(&["red.png", "plain"]);
    let away = tempfile::tempdir().unwrap();
    std::fs::rename(dir.path(), away.path().join("assets")).unwrap();
    run(&mut s, "layer.delete", json!({"layer": id[0].0}));
    let reply = run(&mut s, ASSETS, json!({"on": true, "dir": dir.path().to_string_lossy()}));
    assert_eq!(reply["errors"].as_array().map(Vec::len), Some(1), "{reply}");
    std::fs::rename(away.path().join("assets"), dir.path()).unwrap();
    assets(&mut s, dir.path());
    assert!(listed(dir.path()).is_empty(), "the record was kept, so the file goes now");
}

/// Two open documents can write one folder: a file the other one wrote stays.
#[test]
fn a_file_another_open_document_wrote_to_the_folder_stays() {
    let (mut s, dir, id) = session(&["red.png"]);
    new_document(&mut s, &["red.png"], &[]);
    assets(&mut s, dir.path());
    assert!(s.set_active(0));
    assets(&mut s, dir.path());
    rename(&mut s, id[0], "red2.png");
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["red.png", "red2.png"]);
}

/// Neither document names the file any more, so it goes with the run of the one that wrote it last.
#[test]
fn a_file_no_open_document_names_any_more_is_removed() {
    let (mut s, dir, id) = session(&["red.png"]);
    let other = new_document(&mut s, &["red.png"], &[]);
    assets(&mut s, dir.path());
    rename(&mut s, other[0], "blue.png");
    assert!(s.set_active(0));
    rename(&mut s, id[0], "red2.png");
    assets(&mut s, dir.path());
    assert!(s.set_active(1));
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["blue.png", "red2.png"]);
}

/// The run makes the missing folder again for the other layer. That does not show that the old file is gone.
#[test]
fn a_folder_made_again_by_the_run_keeps_the_record() {
    let (mut s, dir, id) = session(&["red.png", "blue.png"]);
    let away = tempfile::tempdir().unwrap();
    let assets_away = away.path().join("assets");
    std::fs::rename(dir.path(), &assets_away).unwrap();
    run(&mut s, "layer.delete", json!({"layer": id[0].0}));
    let reply = run(&mut s, ASSETS, json!({"on": true, "dir": dir.path().to_string_lossy()}));
    assert_eq!(reply["files"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(reply["errors"].as_array().map(Vec::len), Some(1), "{reply}");
    std::fs::remove_dir_all(dir.path()).unwrap();
    std::fs::rename(&assets_away, dir.path()).unwrap();
    assets(&mut s, dir.path());
    assert_eq!(listed(dir.path()), ["blue.png"], "the record was kept, so the file goes now");
}

/// Two spellings of an accent are two files where they are written, so both count towards the most files of one run,
/// which is refused before the first one.
#[test]
fn the_limit_counts_both_spellings_of_a_name() {
    let names: Vec<String> = (0..2100).flat_map(|i| [format!("e\u{301}{i}.png"), format!("\u{e9}{i}.png")]).collect();
    let (mut s, _) = document(&[&names.join(",")], &[]);
    let dir = tempfile::tempdir().unwrap();
    let reply = run(&mut s, ASSETS, json!({"on": true, "dir": dir.path().to_string_lossy()}));
    assert_eq!(reply["files"], json!([]));
    assert_eq!(reply["errors"].as_array().map(Vec::len), Some(1), "{:?}", reply["errors"].as_array().map(Vec::len));
    assert!(listed(dir.path()).is_empty());
}

/// A composed and a decomposed accent are one name to a file system that normalizes: the other layer, which has nothing
/// to write, still names the old file.
#[test]
fn another_spelling_of_the_name_keeps_the_file() {
    let (mut s, ids) = document(&["e\u{301}.png", "plain"], &["plain"]);
    let dir = tempfile::tempdir().unwrap();
    assets(&mut s, dir.path());
    rename(&mut s, ids[0], "other.png");
    rename(&mut s, ids[1], "\u{e9}.png");
    let reply = run(&mut s, ASSETS, json!({"on": true, "dir": dir.path().to_string_lossy()}));
    assert_eq!(reply["files"].as_array().map(Vec::len), Some(1), "only other.png is written: {reply}");
    assert_eq!(listed(dir.path()).len(), 2, "{:?}", listed(dir.path()));
}
