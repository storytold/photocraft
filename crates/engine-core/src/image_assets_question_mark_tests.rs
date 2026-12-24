//! #29970: a question mark in a layer name becomes an underscore in the asset file name.

use photocraft_doc::{Document, Layer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::web_cmds::generate_assets;

/// A transparent RGB 8-bit document with a layer of 20 x 40 px per name, from bottom to top: red, green,
/// blue, red and so on.
fn document(names: &[&str]) -> Document {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 60, "background": "transparent"})).unwrap();
    let mut doc = Document::clone(&s.active().unwrap().doc);
    let format = doc.pixel_format();
    let layer = |(i, name): (usize, &&str)| {
        let mut layer = Layer::raster(*name, format);
        let color: [f32; 4] = std::array::from_fn(|c| if c == i % 3 || c == 3 { 1.0 } else { 0.0 });
        layer.surface_mut().unwrap().fill_rect(Rect::new(5, 10, 25, 50), &color);
        layer
    };
    doc.layers = names.iter().enumerate().map(layer).collect::<Vec<_>>().into();
    doc
}

/// The files in the folder `dir`, with `/` between folder and name, sorted.
fn listed(dir: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
        let name = entry.file_name().into_string().unwrap();
        if entry.path().is_dir() { found.extend(listed(&entry.path()).into_iter().map(|file| format!("{name}/{file}"))) } else { found.push(name) }
    }
    found.sort();
    found
}

/// The picture in this file.
fn read(path: &std::path::Path) -> Document {
    crate::file_cmds::import(&path.to_string_lossy().to_lowercase(), &std::fs::read(path).unwrap()).unwrap_or_else(|e| panic!("{path:?}: {e}"))
}

fn size(path: &std::path::Path) -> (u32, u32) {
    let size = read(path).size;
    (size.width, size.height)
}

/// Writes the assets of a document with these layers into a new folder: the folder, the files and the errors.
fn written(names: &[&str]) -> (tempfile::TempDir, Vec<String>, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let (_, errors) = generate_assets(&document(names), &dir.path().to_string_lossy());
    let files = listed(dir.path());
    (dir, files, errors)
}

#[test]
fn a_question_mark_in_the_name_becomes_an_underscore() {
    let (dir, files, errors) = written(&["auto ?x20 h.png", "?x20 u4.png", "40x? u5.png", "plain.png"]);
    assert_eq!((files, errors), (["auto _x20 h.png", "plain.png", "u4.png", "u5.png"].map(String::from).to_vec(), vec![]));
    // As part of a size it still keeps the proportions.
    for (name, want) in [("auto _x20 h.png", (20, 40)), ("u4.png", (10, 20)), ("u5.png", (40, 80))] {
        assert_eq!(size(&dir.path().join(name)), want, "{name}");
    }
}

#[test]
fn names_that_become_the_same_file_are_reported() {
    let (_dir, files, errors) = written(&["a?.png", "a_.png"]);
    assert_eq!((files, errors.len()), (vec!["a_.png".to_string()], 1), "{errors:?}");
}
