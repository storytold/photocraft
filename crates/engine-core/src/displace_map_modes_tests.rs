//! Displace reads a CMYK or Lab map by its own first two channels (#29500).

use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::vector::{Path, ShapeLayer, ShapeStroke, Subpath, VectorMask};
use photocraft_doc::{Artboard, Document, Fill, Layer, LayerContent, LayerMask};
use photocraft_geom::{Rect, Size};
use serde_json::json;

/// The pixel at (128, 128) after displacing an image whose red and green are each pixel's own
/// position by a map of `mode` filled with `fill`, read from the open document, one `layer` of it
/// or a `file`; `smart` displaces a smart object.
fn displaced(mode: &str, fill: &[f32], percent: i32, source: &str, smart: bool) -> [i32; 2] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    s.edit("positions", |doc, _| {
        let bg = doc.layers[0].id;
        let surface = doc.layer_mut(bg).unwrap().surface_mut().unwrap();
        for k in 0..256 {
            let v = k as f32 / 255.0;
            surface.fill_rect(Rect::new(k, 0, k + 1, 256), &[v, 0.0, 0.0, 1.0]);
        }
        let mut data = surface.read_region(Rect::new(0, 0, 256, 256));
        for (i, p) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p[1] = (i / 256) as f32 / 255.0;
        }
        surface.write_region(Rect::new(0, 0, 256, 256), &data);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    let mut layer = 0;
    s.edit("map", |doc, _| {
        let bg = doc.layers[0].id;
        layer = bg.0;
        doc.layer_mut(bg).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), fill);
        Ok(())
    })
    .unwrap();
    let mut params = json!({"horizontal": percent, "vertical": percent, "fit": "stretch", "undefinedAreas": "repeat"});
    let file = std::env::temp_dir().join(format!("photocraft-displace-map-{mode}-{percent}-{smart}-{}.psd", std::process::id()));
    if source == "file" {
        std::fs::write(&file, photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes).unwrap();
        params["mapPath"] = json!(file.to_string_lossy());
    } else {
        params["mapDocument"] = json!(1);
    }
    if source == "layer" {
        params["mapLayer"] = json!(layer);
    }
    s.set_active(0);
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s.execute("filter.distort.displace", params).unwrap();
    std::fs::remove_file(&file).ok();
    let p = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(128, 128, 129, 129)).into_px()[0];
    [(p[0] * 255.0).round() as i32, (p[1] * 255.0).round() as i32]
}

#[test]
fn cmyk_and_lab_maps_shift_by_their_own_channels() {
    let neutral = 128.0 / 255.0;
    for (source, smart) in [("document", false), ("layer", false), ("file", false), ("document", true), ("file", true)] {
        let at = |mode: &str, fill: &[f32], percent: i32| displaced(mode, fill, percent, source, smart);
        // White Lab: full lightness shifts across, a neutral a doesn't shift down.
        assert_eq!(at("lab", &[1.0, neutral, neutral, 1.0], 10), [141, 128], "white Lab, {source}, smart {smart}");
        // No cyan is the positive end across, full magenta the negative end down.
        assert_eq!(at("cmyk", &[0.0, 1.0, 0.5, 0.0, 1.0], 100), [255, 0], "magenta and yellow, {source}, smart {smart}");
    }
    // And the other way round, and an RGB map still shifts by red and green.
    assert_eq!(displaced("cmyk", &[1.0, 0.0, 0.0, 0.0, 1.0], 100, "document", false), [0, 255], "cyan");
    assert_eq!(displaced("rgb", &[1.0, 0.0, 0.5, 1.0], 100, "document", false), [255, 0], "RGB");
}

/// A layer that paints nothing doesn't send a saturated Lab map through display RGB, which would
/// clip it, and neither does the blend mode of a layer read alone.
#[test]
fn layers_that_paint_nothing_leave_a_lab_map_unclipped() {
    let mut doc = Document::new("map", Size::new(4, 4), ColorMode::Lab, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut base = Layer::raster("base", fmt);
    base.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.6, 218.0 / 255.0, 38.0 / 255.0, 1.0]);
    let base_id = base.id.0;
    doc.layers = vec![base].into();
    let read = |doc: &Document, layer: Option<u64>| crate::filters_ext::map_from_document(doc, layer).unwrap().unwrap().0.data.clone();
    let want = read(&doc, None);

    let mut empty = Layer::raster("empty", fmt);
    empty.blend = BlendMode::Multiply;
    let mut clipped = Layer::raster("clipped to empty", fmt);
    clipped.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.2, 0.5, 0.5, 1.0]);
    clipped.clipped = true;
    let mut transparent = clipped.clone();
    transparent.clipped = false;
    transparent.blend = BlendMode::Multiply;
    let mut unfilled = transparent.clone();
    unfilled.fill_opacity = 0.0;
    let mut masked = transparent.clone();
    masked.mask = Some(LayerMask::hide_all());
    transparent.opacity = 0.0;
    let mut group = Layer::group("empty group", vec![empty.clone()]);
    group.blend = BlendMode::Multiply;
    for extra in [vec![empty.clone()], vec![empty, clipped], vec![transparent], vec![unfilled], vec![masked], vec![group]] {
        let name = extra[0].name.clone();
        let mut more = doc.clone();
        more.layers.extend(extra);
        assert_eq!(read(&more, None), want, "{name}");
    }

    let mut multiplied = doc.clone();
    multiplied.layers = multiplied
        .layers
        .iter()
        .cloned()
        .map(|mut l| {
            l.blend = BlendMode::Multiply;
            l
        })
        .collect::<Vec<_>>()
        .into();
    assert_eq!(read(&multiplied, Some(base_id)), want, "one Multiply layer");
}

/// A layer that still paints despite its mask, Fill or opacity is read into the map.
#[test]
fn layers_that_still_paint_are_read_into_a_lab_map() {
    let mut doc = Document::new("map", Size::new(8, 8), ColorMode::Lab, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut base = Layer::raster("base", fmt);
    base.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.6, 218.0 / 255.0, 38.0 / 255.0, 1.0]);
    doc.layers = vec![base].into();
    let read = |doc: &Document| crate::filters_ext::map_from_document(doc, None).unwrap().unwrap().0.data.clone();
    let want = read(&doc);

    let square = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)])]);
    let stroke = ShapeStroke { width: 8.0, paint: Fill::Solid(Color::BLACK), ..Default::default() };
    let mut shape = ShapeLayer { path: square.clone(), stroke: Some(stroke.clone()), ..Default::default() };
    shape.cache = Some(photocraft_vector::render_shape(&shape, fmt, doc.bounds()));
    let mut outline = Layer::new("stroked shape at zero Fill", LayerContent::Shape(shape));
    outline.fill_opacity = 0.0;
    let mut frame = Layer::group("masked frame", vec![]);
    frame.vector_mask = Some(VectorMask::new(square));
    frame.mask = Some(LayerMask::hide_all());
    let mut board = Layer::group("artboard at zero opacity", vec![]);
    board.opacity = 0.0;
    if let LayerContent::Group(g) = &mut frame.content {
        g.frame_stroke = Some(stroke);
    }
    if let LayerContent::Group(g) = &mut board.content {
        g.artboard = Some(Artboard::new(doc.bounds()));
    }
    for extra in [outline, frame, board] {
        let name = extra.name.clone();
        let mut more = doc.clone();
        more.layers.extend([extra]);
        assert_ne!(read(&more), want, "{name}");
    }
}

/// A map taller than one band of rows is read whole and in order.
#[test]
fn a_tall_lab_map_is_read_across_bands() {
    let mut doc = Document::new("map", Size::new(2, 600), ColorMode::Lab, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut base = Layer::raster("base", fmt);
    for y in 0..600 {
        let lightness = (y % 251) as f32 / 255.0;
        base.surface_mut().unwrap().fill_rect(Rect::new(0, y, 2, y + 1), &[lightness, 0.5, 0.5, 1.0]);
    }
    doc.layers = vec![base].into();
    let map = crate::filters_ext::map_from_document(&doc, None).unwrap().unwrap().0;
    assert_eq!(map.data.len(), 2 * 600 * 4);
    for (y, row) in map.data.chunks(2 * 4).enumerate() {
        assert!((row[0] - (y % 251) as f32 / 255.0).abs() < 1e-3, "row {y}: {}", row[0]);
    }
}
