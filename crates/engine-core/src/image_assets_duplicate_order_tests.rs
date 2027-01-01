//! #29971: of two layers that ask for the same asset file, the lower one is written.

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

/// Which of red, green and blue the picture in the middle of this file is.
fn hue(path: &std::path::Path) -> usize {
    let doc = read(path);
    let p = photocraft_compose::render(&doc, Rect::new(10, 20, 11, 21)).px[0];
    (0..3).max_by(|a, b| p[*a].total_cmp(&p[*b])).unwrap()
}

#[test]
fn the_lower_layer_keeps_the_file_and_the_other_is_reported() {
    for names in [["dup.png", "dup.png"], ["dup.png", "DUP.png"]] {
        let (dir, files, errors) = written(&names);
        assert_eq!((files, errors.len()), (vec!["dup.png".to_string()], 1), "{errors:?}");
        assert_eq!(hue(&dir.path().join("dup.png")), 0, "{names:?}");
    }
    let (dir, files, _) = written(&["a.png", "b.png"]);
    assert_eq!(files.len(), 2);
    assert_eq!((hue(&dir.path().join("a.png")), hue(&dir.path().join("b.png"))), (0, 1));
}

/// A lower layer that cannot be exported leaves the file to the next one, and within a layer the first name counts.
#[test]
fn the_next_layer_is_tried_and_the_first_name_of_a_layer_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = document(&["dup.png", "dup.png"]);
    let lower = doc.layers[0].id;
    // Entirely off the canvas.
    let surface = doc.layer_mut(lower).unwrap().surface_mut().unwrap();
    *surface = photocraft_raster::Surface::new(surface.format());
    surface.fill_rect(Rect::new(500, 500, 520, 540), &[1.0, 0.0, 0.0, 1.0]);
    let (files, errors) = generate_assets(&doc, &dir.path().to_string_lossy());
    assert_eq!((files.len(), errors.len()), (1, 1), "{errors:?}");
    assert_eq!(hue(&dir.path().join("dup.png")), 1);

    let (dir, _, errors) = written(&["dup.png, 200% dup.png"]);
    assert_eq!((size(&dir.path().join("dup.png")), errors.len()), ((20, 40), 1));
}
