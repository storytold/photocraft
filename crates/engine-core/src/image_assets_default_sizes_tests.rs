//! #29966: an asset with its own size keeps it in every set of a `default` layer.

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

const SETS: &str = "default 50% half/, 200% x2/ + @2x";

#[test]
fn only_a_name_without_a_size_is_scaled_per_set() {
    let (dir, files, errors) = written(&["?x20 u4.png", "1000% huge.png", "20px x 10px px.png", "Name With Space.png", "a.png, 50% b.png", SETS]);
    assert_eq!((files.len(), errors.len()), (18, 0), "{files:?}, {errors:?}");
    let cases = [
        ("u4", [(10, 20); 3]),
        ("huge", [(200, 400); 3]),
        ("px", [(20, 10); 3]),
        ("Name With Space", [(10, 20), (40, 80), (20, 40)]),
        ("a", [(10, 20), (40, 80), (20, 40)]),
        ("b", [(10, 20); 3]),
    ];
    for (name, sizes) in cases {
        for (file, want) in [format!("half/{name}.png"), format!("x2/{name}.png"), format!("{name}@2x.png")].into_iter().zip(sizes) {
            assert_eq!(size(&dir.path().join(&file)), want, "{file}");
        }
    }
}

/// Not measured: a set with a width still sets it. Without a `default` layer the sizes are the asked ones.
#[test]
fn a_set_with_a_width_and_no_set() {
    let (dir, _, _) = written(&["?x20 u4.png", "default 100x100 thumbs/"]);
    assert_eq!(size(&dir.path().join("thumbs/u4.png")), (100, 100));
    let (dir, _, _) = written(&["?x20 u4.png", "150% big.png"]);
    assert_eq!((size(&dir.path().join("u4.png")), size(&dir.path().join("big.png"))), ((10, 20), (30, 60)));
}
