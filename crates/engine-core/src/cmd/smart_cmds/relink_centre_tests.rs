//! #31752: Relink to File keeps the centre of the contents' frame, with the layer's scale and rotation, whatever the new
//! file's size. The numbers are those measured in the reference application.

use std::path::Path;

use photocraft_doc::{ColorMode, Document, Layer, LayerContent, LayerId, SampleType, SmartObject};
use photocraft_geom::{Affine, Size};
use serde_json::json;

use super::placement;
use crate::Session;

const RELINK: &str = "layer.smartObjects.relinkToFile";

fn write_png(dir: &Path, name: &str, width: u32, height: u32) -> String {
    let size = Size::new(width, height);
    let mut source = Document::new("source", size, ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", source.pixel_format());
    layer.surface_mut().unwrap().fill_rect(source.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    source.layers.push(layer);
    let path = dir.join(name);
    std::fs::write(&path, photocraft_io::export(&source, name, &Default::default()).unwrap().bytes).unwrap();
    path.to_str().unwrap().to_owned()
}

fn smart(s: &Session, id: LayerId) -> &SmartObject {
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("a smart object") };
    sm
}

/// A 400 x 300 document with the file at `path` linked, placed by `transform`.
fn linked(path: &str, transform: [f64; 6]) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = LayerId(s.execute("file.placeLinked", json!({"path": path})).unwrap()["layer"].as_u64().unwrap());
    set_transform(&mut s, id, transform);
    (s, id)
}

fn set_transform(s: &mut Session, id: LayerId, transform: [f64; 6]) {
    s.edit("place", |doc, _| {
        super::filters::smart_mut(doc, id)?.transform = Affine { m: transform };
        Ok(())
    })
    .unwrap();
}

/// Where the corners of `id`'s contents, `size` pixels large, are in the document.
fn corners(s: &Session, id: LayerId, (w, h): (f64, f64)) -> [(f64, f64); 4] {
    let map = placement(smart(s, id));
    [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| map.apply(x, y))
}

fn near(got: [(f64, f64); 4], want: [(f64, f64); 4]) {
    assert!(got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 0.02 && (g.1 - w.1).abs() < 0.02), "{got:?}, measured {want:?}");
}

#[test]
fn the_centre_scale_and_rotation_stay() {
    let dir = tempfile::tempdir().unwrap();
    let small = write_png(dir.path(), "small.png", 100, 60);
    let large = write_png(dir.path(), "large.png", 1000, 800);
    let square = write_png(dir.path(), "square.png", 80, 80);
    let wide = write_png(dir.path(), "wide.png", 120, 90);
    let rect = |x0, y0, x1, y1| [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let turned = [cos, sin, -sin, cos, 200.0 - 60.0 * cos + 45.0 * sin, 150.0 - 60.0 * sin - 45.0 * cos];
    for (old, transform, new, size, want) in [
        (&small, [1.5, 0.0, 0.0, 1.0, 125.0, 120.0], &large, (1000.0, 800.0), rect(-550.0, -250.0, 950.0, 550.0)),
        (&square, [1.0, 0.0, 0.0, 1.0, 160.0, 110.0], &small, (100.0, 60.0), rect(150.0, 120.0, 250.0, 180.0)),
        (&wide, turned, &small, (100.0, 60.0), [(171.7, 99.02), (258.3, 149.02), (228.3, 200.98), (141.7, 150.98)]),
        (&large, [0.2, 0.0, 0.0, 0.2, 0.0, 20.0], &small, (100.0, 60.0), rect(90.0, 94.0, 110.0, 106.0)),
    ] {
        let (mut s, id) = linked(old, transform);
        let (before, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        s.execute(RELINK, json!({"layer": id.0, "path": new})).unwrap();
        near(corners(&s, id, size), want);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(s.active().unwrap().doc.layers == before.layers, "one step takes contents and placement back");
        // A file of the same size changes nothing in the placement, to the bit.
        std::fs::copy(old, dir.path().join("same.png")).unwrap();
        s.execute(RELINK, json!({"layer": id.0, "path": dir.path().join("same.png").to_str().unwrap()})).unwrap();
        assert_eq!(smart(&s, id).transform.m, transform);
    }
}

#[test]
fn each_copy_keeps_its_own_centre_also_when_the_old_file_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let old = write_png(dir.path(), "old.png", 80, 80);
    let new = write_png(dir.path(), "new.png", 100, 60);
    let (mut s, first) = linked(&old, [1.0, 0.0, 0.0, 1.0, 160.0, 110.0]);
    let second = LayerId(s.execute("layer.duplicate", json!({"layer": first.0})).unwrap()["layer"].as_u64().unwrap());
    set_transform(&mut s, second, [0.5, 0.0, 0.0, 0.5, 20.0, 20.0]);
    std::fs::remove_file(&old).unwrap();
    s.execute(RELINK, json!({"layer": first.0, "path": new})).unwrap();
    near(corners(&s, first, (100.0, 60.0)), [(150.0, 120.0), (250.0, 120.0), (250.0, 180.0), (150.0, 180.0)]);
    near(corners(&s, second, (100.0, 60.0)), [(15.0, 25.0), (65.0, 25.0), (65.0, 55.0), (15.0, 55.0)]);
}

#[test]
fn a_warped_layer_keeps_its_placement() {
    let dir = tempfile::tempdir().unwrap();
    let old = write_png(dir.path(), "old.png", 80, 80);
    let new = write_png(dir.path(), "new.png", 100, 60);
    let (mut s, id) = linked(&old, [1.0, 0.0, 0.0, 1.0, 160.0, 110.0]);
    s.execute("edit.transform.warp", json!({"layer": id.0, "style": "arc", "bend": 50})).unwrap();
    let before = smart(&s, id).transform;
    s.execute(RELINK, json!({"layer": id.0, "path": new})).unwrap();
    assert_eq!(smart(&s, id).transform, before);
}

#[test]
fn a_redraw_after_the_file_changed_size_counts_as_the_size_shown() {
    let dir = tempfile::tempdir().unwrap();
    let old = write_png(dir.path(), "old.png", 80, 80);
    let new = write_png(dir.path(), "new.png", 100, 60);
    let transform = [1.0, 0.0, 0.0, 1.0, 160.0, 110.0];
    let (mut s, id) = linked(&old, transform);
    // The file is saved at another size and the layer drawn again from it, without an update.
    std::fs::copy(&new, &old).unwrap();
    s.execute("layer.smartObjects.setInterpolation", json!({"layer": id.0, "interpolation": "nearest"})).unwrap();
    s.execute(RELINK, json!({"layer": id.0, "path": new})).unwrap();
    assert_eq!(smart(&s, id).transform.m, transform, "a file of the size shown changes nothing in the placement");
}

#[test]
fn a_copy_that_was_not_redrawn_keeps_the_size_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let old = write_png(dir.path(), "old.png", 80, 80);
    let new = write_png(dir.path(), "new.png", 100, 60);
    let (mut s, first) = linked(&old, [1.0, 0.0, 0.0, 1.0, 160.0, 110.0]);
    let second = LayerId(s.execute("layer.duplicate", json!({"layer": first.0})).unwrap()["layer"].as_u64().unwrap());
    // The file is saved at another size and only the first copy is drawn again from it.
    std::fs::copy(&new, &old).unwrap();
    s.execute("layer.smartObjects.setInterpolation", json!({"layer": first.0, "interpolation": "nearest"})).unwrap();
    s.execute(RELINK, json!({"layer": first.0, "path": new})).unwrap();
    // The first copy showed 100 x 60 and stays; the second still showed 80 x 80 and keeps that centre.
    near(corners(&s, first, (100.0, 60.0)), [(160.0, 110.0), (260.0, 110.0), (260.0, 170.0), (160.0, 170.0)]);
    near(corners(&s, second, (100.0, 60.0)), [(150.0, 120.0), (250.0, 120.0), (250.0, 180.0), (150.0, 180.0)]);
}

#[test]
fn any_redraw_from_the_changed_file_counts_as_the_size_shown() {
    let dir = tempfile::tempdir().unwrap();
    let old = write_png(dir.path(), "old.png", 80, 80);
    let new = write_png(dir.path(), "new.png", 100, 60);
    let transform = [1.0, 0.0, 0.0, 1.0, 160.0, 110.0];
    let (mut s, id) = linked(&old, transform);
    std::fs::copy(&new, &old).unwrap();
    // The redraw a transform or a canvas change makes, which does not go through a command of the object.
    s.edit("redraw", |doc, _| {
        let mut layer = doc.layer(id).unwrap().clone();
        assert!(crate::smart_cmds::refresh_layer(doc, &mut layer)?);
        *doc.layer_mut(id).unwrap() = layer;
        Ok(())
    })
    .unwrap();
    s.execute(RELINK, json!({"layer": id.0, "path": new})).unwrap();
    assert_eq!(smart(&s, id).transform.m, transform, "a file of the size shown changes nothing in the placement");
}
