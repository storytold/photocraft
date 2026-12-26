//! #29967: an asset file keeps the case of the extension in the layer name.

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
fn the_extension_stays_as_typed_without_its_number() {
    let names = ["120% big.JPG", "x.PNG8", "a.JPG8", "b.Jpg80%", "c.JPEG", "d.PNG24", "e.PNG32", "f.GIF", "g.WEBP", "lower.jpg5", "lower.png8"];
    let (dir, files, errors) = written(&names);
    assert_eq!(errors, Vec::<Value>::new());
    assert_eq!(files, ["a.JPG", "b.Jpg", "big.JPG", "c.JPEG", "d.PNG", "e.PNG", "f.GIF", "g.WEBP", "lower.jpg", "lower.png", "x.PNG"]);
    assert_eq!(size(&dir.path().join("big.JPG")), (24, 48));
    let start = |name: &str| std::fs::read(dir.path().join(name)).unwrap()[..26].to_vec();
    assert_eq!(start("big.JPG")[..3], [0xff, 0xd8, 0xff], "a JPEG");
    // Byte 25 of a PNG is its colour type: 3 has a palette.
    assert_eq!([start("x.PNG")[25] == 3, start("e.PNG")[25] == 3], [true, false]);
    assert_eq!(start("g.WEBP")[8..12], *b"WEBP");
}

#[test]
fn a_default_layer_keeps_the_case_and_two_cases_are_one_file() {
    let (_dir, files, errors) = written(&["x.PNG8", "default 100% + 200% @2x"]);
    assert_eq!((files, errors), (vec!["x.PNG".to_string(), "x@2x.PNG".to_string()], vec![]));
    let (_dir, files, errors) = written(&["logo.png", "Logo.PNG"]);
    assert_eq!((files.len(), errors.len()), (1, 1), "{files:?}, {errors:?}");
}
