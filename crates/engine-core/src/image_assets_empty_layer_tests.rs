//! #29972: an empty pixel layer with an asset name is skipped without an error.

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

/// Writes the assets of a document whose lowest layer has no pixels, or has them off the canvas.
fn written(names: &[&str], off_canvas: bool) -> (Vec<String>, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = document(names);
    let lowest = doc.layers[0].id;
    let surface = doc.layer_mut(lowest).unwrap().surface_mut().unwrap();
    *surface = photocraft_raster::Surface::new(surface.format());
    if off_canvas {
        surface.fill_rect(Rect::new(500, 500, 520, 540), &[1.0; 4]);
    }
    let (_, errors) = generate_assets(&doc, &dir.path().to_string_lossy());
    (listed(dir.path()), errors)
}

#[test]
fn an_empty_layer_writes_and_reports_nothing() {
    assert_eq!(written(&["empty.png", "full.png"], false), (vec!["full.png".to_string()], vec![]));
    let (files, errors) = written(&["empty.png", "full.png", "default 50% half/, 200% x2/ + @2x"], false);
    assert_eq!((files, errors), (["full@2x.png", "half/full.png", "x2/full.png"].map(String::from).to_vec(), vec![]));
}

/// Not measured: a layer with pixels that all lie off the canvas is still reported.
#[test]
fn a_layer_off_the_canvas_is_reported() {
    let (files, errors) = written(&["off.png", "full.png"], true);
    assert_eq!(files, ["full.png"]);
    assert_eq!((errors.len(), &errors[0]["asset"]), (1, &json!("off.png")));
}
