//! Layer › Export As and Quick Export as PNG of a layer whose layer mask reaches to the canvas edges keep the canvas
//! around the layer; every other layer is trimmed to its pixels.

use super::*;
use photocraft_color::SampleType;
use photocraft_doc::LayerMask;
use photocraft_geom::Size;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const CANVAS: Size = Size { width: 60, height: 40 };
const INK: Rect = Rect::new(20, 10, 45, 30);

fn blank() -> Document {
    Document::new("Masked", CANVAS, ColorMode::Rgb, SampleType::U8)
}

fn ink(doc: &Document) -> Layer {
    let fmt = doc.pixel_format();
    let mut l = Layer::raster("Ink", fmt);
    l.surface_mut().unwrap().fill_rect(INK, &photocraft_raster::from_rgba(&fmt, RED));
    l
}

fn export(mut doc: Document, l: Layer) -> Document {
    let id = doc.insert_above(None, l);
    layer_document(&doc, id).unwrap()
}

/// The exported image has the canvas's size, with the ink where it is in the document and nothing around it.
fn assert_on_canvas(out: &Document, what: &str) {
    assert_eq!(out.size, CANVAS, "{what}: the canvas is kept");
    let px = out.layers[0].surface().unwrap();
    for (x, y) in [(INK.x0, INK.y0), (INK.x1 - 1, INK.y1 - 1)] {
        assert_eq!(px.rgba(x, y), RED, "{what}: the ink stays in place at {x},{y}");
    }
    for (x, y) in [(0, 0), (INK.x0 - 1, INK.y0), (INK.x1, INK.y1 - 1), (59, 39)] {
        assert_eq!(px.rgba(x, y)[3], 0.0, "{what}: clear at {x},{y}");
    }
}

#[test]
fn a_mask_that_reveals_all_keeps_the_canvas_around_the_layer() {
    let doc = blank();
    let mut l = ink(&doc);
    let trimmed = export(doc.clone(), l.clone());
    assert_eq!((trimmed.size.width, trimmed.size.height), (INK.width(), INK.height()), "no mask: trimmed");
    l.mask = Some(LayerMask::reveal_all());
    assert_on_canvas(&export(doc.clone(), l.clone()), "layer");
    let mut group = Layer::group("Group", vec![ink(&doc)]);
    group.mask = l.mask.clone();
    assert_on_canvas(&export(doc, group), "group");
}

/// The clear white around a group is stored once for all the tiles it fills the same way, also on a canvas narrower than
/// a tile.
#[test]
fn a_long_narrow_canvas_around_a_group_shares_its_clear_tiles() {
    let doc = Document::new("Narrow", Size { width: 1, height: 3000 }, ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut l = Layer::raster("Dot", fmt);
    l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, RED));
    let mut group = Layer::group("Group", vec![l]);
    group.mask = Some(LayerMask::reveal_all());
    let out = export(doc, group);
    let px = out.layers[0].surface().unwrap();
    assert_eq!(px.rgba(0, 0), RED);
    for y in [1, 1500, 2999] {
        assert_eq!(px.rgba(0, y), [1.0, 1.0, 1.0, 0.0], "clear white at {y}");
    }
    let stored: std::collections::HashSet<_> = px.tiles().map(|(_, tile)| std::sync::Arc::as_ptr(tile)).collect();
    assert!(px.tile_count() > 10, "{} tiles", px.tile_count());
    assert!(stored.len() <= 3, "the dot's tile, one clear tile and the canvas's end: {}", stored.len());
}

/// What the mask hides is left out, and the canvas is still kept.
#[test]
fn a_mask_that_hides_a_part_keeps_the_canvas_too() {
    let doc = blank();
    let mut l = ink(&doc);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(INK.x0, INK.y0, INK.x0 + 5, INK.y1), &[0.0]);
    l.mask = Some(mask);
    let out = export(doc, l);
    assert_eq!(out.size, CANVAS);
    let px = out.layers[0].surface().unwrap();
    assert_eq!(px.rgba(INK.x0, INK.y0)[3], 0.0, "hidden by the mask");
    assert_eq!(px.rgba(INK.x0 + 5, INK.y0), RED);
}

/// A mask that hides by default ends at what it reveals, and a disabled one does nothing: both are trimmed as before.
#[test]
fn a_mask_that_hides_by_default_or_is_off_leaves_the_export_trimmed() {
    let doc = blank();
    let shown = Rect::new(25, 12, 35, 20);
    let mut l = ink(&doc);
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(shown, &[1.0]);
    l.mask = Some(mask);
    let out = export(doc.clone(), l.clone());
    assert_eq!((out.size.width, out.size.height), (shown.width(), shown.height()));
    let mut off = LayerMask::reveal_all();
    off.enabled = false;
    l.mask = Some(off);
    let out = export(doc, l);
    assert_eq!((out.size.width, out.size.height), (INK.width(), INK.height()));
}

/// A layer the mask hides whole is still an empty layer, not a clear canvas.
#[test]
fn a_layer_its_mask_hides_whole_is_still_empty() {
    let mut doc = blank();
    let mut l = ink(&doc);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(INK, &[0.0]);
    l.mask = Some(mask);
    let id = doc.insert_above(None, l);
    assert!(is_empty_layer(&layer_document(&doc, id).unwrap_err()));
}

/// A masked clipping base keeps the canvas for the whole stack, whichever of its layers is exported.
#[test]
fn a_masked_clipping_base_and_its_clipped_layer_export_the_same_canvas() {
    let mut doc = blank();
    let mut base = ink(&doc);
    base.mask = Some(LayerMask::reveal_all());
    let fmt = doc.pixel_format();
    let mut clip = Layer::raster("Clipped", fmt);
    clip.surface_mut().unwrap().fill_rect(Rect::new(30, 15, 55, 25), &photocraft_raster::from_rgba(&fmt, BLUE));
    clip.clipped = true;
    let base = doc.insert_above(None, base);
    let clip = doc.insert_above(Some(base), clip);
    let (a, b) = (layer_document(&doc, base).unwrap(), layer_document(&doc, clip).unwrap());
    for (out, what) in [(&a, "base"), (&b, "clipped layer")] {
        assert_on_canvas(out, what);
        let px = out.layers[0].surface().unwrap();
        assert_eq!(px.rgba(35, 20), BLUE, "{what}: the clipped layer is drawn over the base");
        assert_eq!(px.rgba(50, 20)[3], 0.0, "{what}: and only inside it");
    }
    assert_eq!(photocraft_compose::flatten(&a).into_px(), photocraft_compose::flatten(&b).into_px());
}

/// The commands write the same image as the layer's document.
#[test]
fn quick_export_and_export_as_write_the_canvas_of_a_masked_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.width, "height": CANVAS.height, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let l = ink(doc);
        doc.layer_mut(active.unwrap()).unwrap().content = l.content;
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for command in ["layer.quickExportAsPng", "layer.exportAs"] {
        let path = dir.path().join(format!("{command}.png"));
        let r = s.execute(command, json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(u64::from(CANVAS.width)), Some(u64::from(CANVAS.height))), "{command}");
    }
}
