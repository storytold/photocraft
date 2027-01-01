//! #18043: a Pixel Replacement variable bound to a smart object layer was silently ignored by
//! Apply Data Set and Data Sets as Files (the layer kept its old contents, no error). The bound
//! layer now gets the replacement image as its contents, placed in the layer's bounds by the
//! variable's method and alignment exactly as on a pixel layer, and stays a smart object.

use super::*;
use photocraft_geom::Rect;

/// A fresh scratch folder for one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-vars-{}-smart-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a `w`×`h` PNG filled with `hex` into `dir` and returns its path.
fn png(dir: &std::path::Path, name: &str, w: u32, h: u32, hex: &str) -> String {
    let mut src = crate::session();
    src.execute("file.new", json!({"width": w, "height": h, "background": hex})).unwrap();
    let bytes = photocraft_io::export(&src.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// The issue's document: 300×300 with `red.png` (100×100) placed as a smart object (or as a
/// pixel layer) at the centre. Returns the placed layer.
fn placed(s: &mut Session, red: &str, smart: bool) -> LayerId {
    s.execute("file.new", json!({"width": 300, "height": 300})).unwrap();
    let r = s.execute("file.placeEmbedded", json!({"path": red, "smartObject": smart, "center": [150, 150]})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

fn define(s: &mut Session, layer: LayerId, extra: Value) {
    let mut def = json!({"name": "photo", "layer": layer.0, "type": "pixelReplacement", "method": "fit"});
    if let (Some(d), Some(e)) = (def.as_object_mut(), extra.as_object()) {
        d.extend(e.clone());
    }
    s.execute("image.variables.define", json!({"defs": [def]})).unwrap();
}

fn sets(s: &mut Session, rows: &[(&str, &str)]) {
    let rows: Vec<Value> = rows.iter().map(|(n, p)| json!({"name": n, "values": [{"variable": "photo", "kind": "pixels", "value": p}]})).collect();
    s.execute("image.variables.dataSets", json!({"dataSets": rows})).unwrap();
}

/// The RGBA of the document's composite at (x, y).
fn composite_at(doc: &Document, x: i32, y: i32) -> [u8; 4] {
    let flat = crate::file_cmds::flattened(doc, photocraft_color::PixelFormat::RGBA8);
    let mut px = [[0u8; 4]; 1];
    flat.read_rgba8_into(Rect::new(x, y, x + 1, y + 1), &mut px);
    px[0]
}

/// The RGBA at (x, y) of an exported PNG.
fn file_at(path: &str, x: i32, y: i32) -> [u8; 4] {
    let bytes = std::fs::read(path).unwrap();
    let doc = crate::file_cmds::import(path, &bytes).unwrap();
    composite_at(&doc, x, y)
}

fn layer_bounds(doc: &Document, id: LayerId) -> Rect {
    doc.layer(id).and_then(|l| l.surface()).map(|s| s.content_bounds()).unwrap()
}

fn is_smart(doc: &Document, id: LayerId) -> bool {
    matches!(doc.layer(id).unwrap().content, LayerContent::Smart(_))
}

#[test]
fn a_fill_or_shape_cannot_silently_keep_its_pixels_when_a_data_set_is_applied() {
    let dir = tempfile::tempdir().unwrap();
    let replacement = png(dir.path(), "replacement.png", 2, 2, "#00ff00");
    for (command, params) in
        [("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})), ("shape.create", json!({"kind": "rect", "rect": [1, 1, 3, 3], "fill": "#ff0000"}))]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(command, params).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        define(&mut s, layer, json!({}));
        sets(&mut s, &[("variation", &replacement)]);
        let before = s.active().unwrap().doc.clone();
        let name = &before.layer(layer).unwrap().name;
        let error = s.execute("image.applyDataSet", json!({"index": 0})).unwrap_err();
        assert!(error.to_string().contains(name), "{error}");
        assert_eq!(s.active().unwrap().doc, before);
        assert!(data_set_preview(&s, 0).is_err());
        let out = dir.path().join("export");
        assert!(s.execute("file.export.dataSetsAsFiles", json!({"dir": out, "missingImage": "skip"})).is_err());
        assert!(!out.exists());
    }
}

#[test]
fn data_sets_as_files_replace_the_pixels_of_a_smart_object() {
    // The issue's steps: one.png shows blue and two.png green, not the original red.
    let dir = scratch("export");
    let (red, blue, green) =
        (png(&dir, "red.png", 100, 100, "#ff0000"), png(&dir, "blue.png", 100, 100, "#0000ff"), png(&dir, "green.png", 100, 100, "#00ff00"));
    let mut s = crate::session();
    let layer = placed(&mut s, &red, true);
    assert!(is_smart(&s.active().unwrap().doc, layer));
    define(&mut s, layer, json!({}));
    sets(&mut s, &[("one", &blue), ("two", &green)]);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let r = s.execute("file.export.dataSetsAsFiles", json!({"dir": out.to_string_lossy(), "format": "png", "naming": "{name}"})).unwrap();
    assert_eq!(r["count"], 2);
    let one = out.join("one.png").to_string_lossy().into_owned();
    let two = out.join("two.png").to_string_lossy().into_owned();
    assert_eq!(file_at(&one, 150, 150), [0, 0, 255, 255]);
    assert_eq!(file_at(&two, 150, 150), [0, 255, 0, 255]);
    // Outside the layer's bounds the background shows.
    assert_eq!(file_at(&one, 50, 50), composite_at(&s.active().unwrap().doc, 50, 50));
    // The export leaves the document as it was.
    assert_eq!(composite_at(&s.active().unwrap().doc, 150, 150), [255, 0, 0, 255]);
}

#[test]
fn apply_data_set_keeps_the_layer_a_smart_object_with_the_image_as_its_contents() {
    let dir = scratch("apply");
    let (red, blue) = (png(&dir, "red.png", 100, 100, "#ff0000"), png(&dir, "blue.png", 100, 100, "#0000ff"));
    let mut s = crate::session();
    let layer = placed(&mut s, &red, true);
    define(&mut s, layer, json!({}));
    sets(&mut s, &[("one", &blue)]);
    s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(is_smart(doc, layer));
    assert_eq!(composite_at(doc, 150, 150), [0, 0, 255, 255]);
    let (name, bytes) = crate::smart_cmds::contents_of(doc, layer).unwrap();
    assert_eq!(name, "blue.png");
    assert_eq!(bytes.as_slice(), std::fs::read(&blue).unwrap().as_slice());
    // One undo brings the red contents back.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(composite_at(&s.active().unwrap().doc, 150, 150), [255, 0, 0, 255]);
}

#[test]
fn a_smart_object_lands_where_a_pixel_layer_would_for_each_method() {
    // A 50×20 image into the 100×100 layer: the methods and alignments place it as on a pixel layer.
    let dir = scratch("methods");
    let (red, wide) = (png(&dir, "red.png", 100, 100, "#ff0000"), png(&dir, "wide.png", 50, 20, "#0000ff"));
    let cases = [
        json!({"method": "fit"}),
        json!({"method": "asIs", "align": "topLeft"}),
        json!({"method": "asIs", "align": "bottomRight"}),
        json!({"method": "conform"}),
        json!({"method": "fill"}),
        json!({"method": "fill", "clip": true}),
        json!({"method": "asIs", "align": "centerLeft", "clip": true}),
    ];
    for extra in cases {
        let mut bounds = Vec::new();
        for smart in [false, true] {
            let mut s = crate::session();
            let layer = placed(&mut s, &red, smart);
            define(&mut s, layer, extra.clone());
            sets(&mut s, &[("one", &wide)]);
            s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
            let doc = &s.active().unwrap().doc;
            assert_eq!(is_smart(doc, layer), smart, "{extra}");
            let b = layer_bounds(doc, layer);
            assert_eq!(composite_at(doc, (b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2), [0, 0, 255, 255], "{extra} smart={smart}");
            bounds.push(b);
        }
        // The smart object is rendered from the file by its transform, so its edges may pick up one
        // pixel of anti-aliasing the resampled pixel layer doesn't have.
        let (a, b) = (bounds[0], bounds[1]);
        let near = [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() <= 1);
        assert!(near, "{extra}: pixel layer {a:?} vs smart object {b:?}");
    }
}

#[test]
fn only_the_bound_instance_of_shared_contents_changes() {
    let dir = scratch("instances");
    let (red, blue) = (png(&dir, "red.png", 100, 100, "#ff0000"), png(&dir, "blue.png", 100, 100, "#0000ff"));
    let mut s = crate::session();
    let layer = placed(&mut s, &red, true);
    let copy = s
        .edit("duplicate", |doc, _| {
            let mut l = doc.layer(layer).unwrap().clone();
            l.id = LayerId::fresh();
            if let LayerContent::Smart(sm) = &mut l.content {
                sm.transform = photocraft_geom::Affine::translate(0.0, 0.0);
            }
            let id = l.id;
            doc.layers.push(l);
            Ok(id)
        })
        .unwrap();
    s.edit("render copy", |doc, _| crate::smart_cmds::refresh(doc, copy).map(|_| ())).unwrap();
    define(&mut s, layer, json!({}));
    sets(&mut s, &[("one", &blue)]);
    s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(composite_at(doc, 150, 150), [0, 0, 255, 255]);
    assert_eq!(composite_at(doc, 50, 50), [255, 0, 0, 255], "the other instance keeps its contents");
    assert_eq!(crate::smart_cmds::contents_of(doc, copy).unwrap().0, "red.png");
}

#[test]
fn clipping_that_leaves_nothing_visible_empties_the_smart_object_as_it_empties_a_pixel_layer() {
    // A 100×20 image opaque only in its 10 left columns, filled into the 100×100 layer (×5, centred)
    // and clipped: the visible part is columns 40..60, all transparent.
    let dir = scratch("clipped-away");
    let red = png(&dir, "red.png", 100, 100, "#ff0000");
    let mut edge = Document::new("edge", photocraft_geom::Size::new(100, 20), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let fmt = edge.pixel_format();
    let mut l = photocraft_doc::Layer::raster("edge", fmt);
    l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 20), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
    edge.layers.push(l);
    let path = dir.join("edge.png");
    std::fs::write(&path, photocraft_io::export(&edge, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes).unwrap();
    let edge = path.to_string_lossy().into_owned();
    for smart in [false, true] {
        let mut s = crate::session();
        let layer = placed(&mut s, &red, smart);
        define(&mut s, layer, json!({"method": "fill", "clip": true}));
        sets(&mut s, &[("one", &edge)]);
        s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(is_smart(doc, layer), smart);
        assert!(doc.layer(layer).and_then(|l| l.surface()).is_none_or(|s| s.content_bounds().is_empty()), "smart={smart}");
        assert_eq!(composite_at(doc, 150, 150), composite_at(doc, 20, 20), "smart={smart}: the background shows");
    }
}

/// Writes a 100×50 PNG opaque blue only in columns 25..75 into `dir` and returns its path.
fn middle_band(dir: &std::path::Path) -> String {
    let mut band = Document::new("band", photocraft_geom::Size::new(100, 50), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let fmt = band.pixel_format();
    let mut l = photocraft_doc::Layer::raster("band", fmt);
    l.surface_mut().unwrap().fill_rect(Rect::new(25, 0, 75, 50), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
    band.layers.push(l);
    let path = dir.join("band.png");
    std::fs::write(&path, photocraft_io::export(&band, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn a_clipped_smart_object_shows_nothing_outside_the_layer_bounds() {
    // #19209 review: the band filled into the 100×100 layer at (100, 100) is 200×100 at (50, 100).
    // Its opaque part (100..200) fits the bounds, but the image does not, so it is clipped: the
    // smart object shows nothing left of x = 100, where the file's own edge would blur in.
    let dir = scratch("clip-edge");
    let (red, band) = (png(&dir, "red.png", 100, 100, "#ff0000"), middle_band(&dir));
    let mut s = crate::session();
    let layer = placed(&mut s, &red, true);
    define(&mut s, layer, json!({"method": "fill", "clip": true}));
    sets(&mut s, &[("one", &band)]);
    s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(is_smart(doc, layer));
    assert!(Rect::new(100, 100, 200, 200).contains_rect(&layer_bounds(doc, layer)), "{:?}", layer_bounds(doc, layer));
    assert_eq!(composite_at(doc, 99, 150), composite_at(doc, 20, 20));
    assert_eq!(composite_at(doc, 125, 150), [0, 0, 255, 255]);
}

#[test]
fn clipped_contents_do_not_render_the_whole_canvas() {
    // #19209 review: on a 40000×30000 document (more pixels than one render allows) the clipped
    // replacement is still made, from its own bounds.
    let dir = scratch("huge-canvas");
    let (red, band) = (png(&dir, "red.png", 100, 100, "#ff0000"), middle_band(&dir));
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    let r = s.execute("file.placeEmbedded", json!({"path": red, "smartObject": true, "center": [150, 150]})).unwrap();
    let layer = LayerId(r["layer"].as_u64().unwrap());
    define(&mut s, layer, json!({"method": "fill", "clip": true}));
    sets(&mut s, &[("one", &band)]);
    s.execute("image.applyDataSet", json!({"name": "one"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(is_smart(doc, layer));
    assert_eq!(layer_bounds(doc, layer), Rect::new(100, 100, 200, 200));
    let (name, bytes) = crate::smart_cmds::contents_of(doc, layer).unwrap();
    let contents = crate::smart_cmds::decode_source(&name, &bytes).unwrap();
    assert_eq!((contents.size.width, contents.size.height), (100, 100));
}

/// The new image takes the place of a tiled object, and its copies follow: it is not fitted to all they cover.
#[test]
fn a_tiled_object_is_replaced_at_its_own_size() {
    let dir = scratch("tiled");
    let (red, blue) = (png(&dir, "red.png", 100, 100, "#ff0000"), png(&dir, "blue.png", 50, 50, "#0000ff"));
    let mut s = crate::session();
    let layer = placed(&mut s, &red, true);
    s.execute("layer.smartObjects.setTiling", json!({"layer": layer.0})).unwrap();
    let own = |s: &Session| crate::smart_cmds::tiling::object_box(s.active().unwrap().doc.layer(layer).unwrap());
    let before = own(&s);
    define(&mut s, layer, json!({}));
    sets(&mut s, &[("one", &blue)]);
    s.execute("image.applyDataSet", json!({"index": 0})).unwrap();
    assert_eq!((before, own(&s)), (Some(Rect::new(100, 100, 200, 200)), before));
    assert_eq!(composite_at(&s.active().unwrap().doc, 5, 5), [0, 0, 255, 255]);
}
