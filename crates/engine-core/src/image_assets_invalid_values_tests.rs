//! #29962: a layer name with an impossible quality or scale gives an error and no file.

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
fn impossible_values_are_reported_once_and_write_nothing() {
    let cases = [("q0.jpg0", "invalid quality: 0"), ("q11.jpg11", "invalid quality: 110"), ("0% z0.png", "invalid scale: 0%")];
    for sets in [None, Some("default 50% half/, 200% x2/ + @2x")] {
        for (name, why) in cases {
            let names: Vec<&str> = [name, "good.png"].into_iter().chain(sets).collect();
            let (_dir, files, errors) = written(&names);
            assert_eq!(errors, [json!({"asset": name, "error": why})], "{name}, sets {sets:?}");
            assert!(files.iter().all(|file| file.contains("good")) && files.len() == if sets.is_some() { 3 } else { 1 }, "{files:?}");
        }
    }
}

#[test]
fn a_bad_file_does_not_stop_another_one_of_the_same_layer() {
    let (_dir, files, errors) = written(&["a.jpg0, b.png"]);
    assert_eq!((files, errors.len()), (vec!["b.png".to_string()], 1));
}

#[test]
fn a_name_full_of_impossible_values_is_reported_once_with_each_reason() {
    let name = "a.jpg0, b.jpg11, ".repeat(20_000);
    let (_dir, files, errors) = written(&[&name]);
    assert!(files.is_empty(), "{files:?}");
    assert_eq!(errors, [json!({"asset": name, "error": "invalid quality: 0, invalid quality: 110"})]);
}

#[test]
fn too_many_files_do_not_hide_the_impossible_values() {
    let flood = (0..5000).map(|i| format!("a{i}.png")).collect::<Vec<_>>().join(",");
    let (_dir, files, errors) = written(&[&flood, "b.jpg0"]);
    assert!(files.is_empty(), "{files:?}");
    assert!(errors.len() == 2 && errors[1] == json!({"asset": "b.jpg0", "error": "invalid quality: 0"}), "{:?}", errors.last());
}

/// A layer name has no limit, so neither may the number of its scales.
#[test]
fn a_long_row_of_zero_scales_is_one_error() {
    let name = "0% ".repeat(200_000) + "a.png";
    let (_dir, files, errors) = written(&[&name]);
    assert!(files.is_empty(), "{files:?}");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["error"], "invalid scale: 0%");
}

/// Text that is no scale stays part of the name, also at 0 % when no asset follows.
#[test]
fn the_other_names_give_the_same_files() {
    let (dir, files, errors) = written(&["-50% neg.png", "50 % spaced.png", "0% .png", "j1.jpg1", "j10.jpg10", "j100.jpg100%", "0% of nothing"]);
    assert_eq!((files, errors), (["-50% neg.png", "0% .png", "50 % spaced.png", "j1.jpg", "j10.jpg", "j100.jpg"].map(String::from).to_vec(), vec![]));
    for name in ["-50% neg.png", "50 % spaced.png"] {
        assert_eq!(size(&dir.path().join(name)), (20, 40), "{name}");
    }
}
