//! #30435: `image.mode.grayscale` on a Bitmap document accepts a `ratio` (1..=16) and averages each
//! `ratio x ratio` block into a Grayscale pixel while keeping the resolution unchanged.

use photocraft_color::ColorMode;
use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

/// The first channel of the pixel at `(x, y)`.
fn sample(surf: &photocraft_raster::Surface, x: i32, y: i32) -> f32 {
    surf.read_region(Rect::from_xywh(x, y, 1, 1))[0]
}

fn background(doc: &Document) -> &photocraft_raster::Surface {
    doc.layers[0].surface().unwrap()
}

fn size(s: &Session) -> (u32, u32) {
    let size = s.active().unwrap().doc.size;
    (size.width, size.height)
}

fn bitmap_session(width: u32, height: u32, paint: impl Fn(u32, u32) -> f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "resolution": 72.0, "background": "white"})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.bitmap", json!({"method": "threshold", "resolution": 72.0})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let rect = Rect::from_xywh(0, 0, width, height);
    let surf = doc.layers[0].surface_mut().unwrap();
    let ch = surf.format().channels();
    let mut px = vec![1.0f32; (width * height) as usize * ch];
    for y in 0..height {
        for x in 0..width {
            px[(y * width + x) as usize * ch] = paint(x, y);
        }
    }
    surf.write_region(rect, &px);
    s
}

#[test]
fn bitmap_to_grayscale_ratio_one_and_default_keep_size_and_add_one_history_step() {
    for params in [json!({}), json!({"ratio": 1})] {
        let mut s = bitmap_session(200, 100, |x, _| if x < 100 { 0.0 } else { 1.0 });
        let before_history = s.active().unwrap().history.entries();
        s.execute("image.mode.grayscale", params).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.mode, ColorMode::Grayscale);
        assert_eq!((st.doc.size.width, st.doc.size.height), (200, 100));
        assert!((st.doc.resolution_dpi - 72.0).abs() < 1e-6);
        assert_eq!(st.history.entries().len(), before_history.len() + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("Grayscale"));
    }
}

#[test]
fn bitmap_to_grayscale_ratio_four_scales_dimensions_keeps_dpi_and_averages_edge_blocks() {
    // Columns 0..6 are black (0.0), 6..200 are white (1.0): block (1, 0) spans x=4..8 (2 black, 2 white cols).
    let mut s = bitmap_session(200, 100, |x, _| if x < 6 { 0.0 } else { 1.0 });
    let before_history = s.active().unwrap().history.entries().len();

    s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert_eq!((st.doc.size.width, st.doc.size.height), (50, 25));
    assert!((st.doc.resolution_dpi - 72.0).abs() < 1e-6);
    assert_eq!(st.history.entries().len(), before_history + 1);
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Grayscale"));

    let surf = st.doc.layers[0].surface().unwrap();
    let ch = surf.format().channels();
    let row = surf.read_region(Rect::from_xywh(0, 0, 50, 1));
    assert!(row[0] < 0.05, "pure black block: {}", row[0]);
    assert!(row[ch] > 0.25 && row[ch] < 0.75, "half black / half white block averages to gray: {}", row[ch]);
    assert!(row[2 * ch] > 0.95, "pure white block: {}", row[2 * ch]);

    s.execute("edit.undo", json!({})).unwrap();
    let undone = s.active().unwrap();
    assert_eq!(undone.doc.mode, ColorMode::Bitmap);
    assert_eq!((undone.doc.size.width, undone.doc.size.height), (200, 100));
}

#[test]
fn bitmap_to_grayscale_rejects_invalid_ratio_and_handles_unmeasured_sizes() {
    for bad in [json!({"ratio": 0}), json!({"ratio": 17}), json!({"ratio": -1}), json!({"ratio": 2.5}), json!({"ratio": "4"})] {
        let mut s = bitmap_session(16, 16, |_, _| 0.0);
        let err = s.execute("image.mode.grayscale", bad.clone()).unwrap_err();
        assert!(err.to_string().contains("ratio"), "{bad}: {err}");
        assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap, "{bad}");
    }

    // A ratio that does not divide both sides keeps the size, and with it the last columns and rows.
    for (width, height) in [(10, 7), (8, 7), (10, 8)] {
        let mut s = bitmap_session(width, height, |x, y| if x + 1 == width || y + 1 == height { 0.0 } else { 1.0 });
        s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.mode, ColorMode::Grayscale);
        assert_eq!(size(&s), (width, height));
        assert!(sample(background(doc), width as i32 - 1, 0) < 0.05, "{width}x{height}: last column");
        assert!(sample(background(doc), 0, height as i32 - 1) < 0.05, "{width}x{height}: last row");
        assert!(sample(background(doc), 0, 0) > 0.95);
    }

    // A dialog's number field gives a whole number as a float.
    let mut s = bitmap_session(16, 16, |_, _| 0.0);
    s.execute("image.mode.grayscale", json!({"ratio": 4.0})).unwrap();
    assert_eq!(size(&s), (4, 4));

    // Non-Bitmap grayscale call without ratio keeps size.
    let mut rgb = crate::session();
    rgb.execute("file.new", json!({"width": 32, "height": 16, "background": "white"})).unwrap();
    rgb.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!((rgb.active().unwrap().doc.size.width, rgb.active().unwrap().doc.size.height), (32, 16));
}

#[test]
fn bitmap_to_grayscale_ratio_keeps_the_default_pixel_of_masks() {
    for painted in [false, true] {
        let mut s = bitmap_session(600, 8, |_, _| 0.0);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        if painted {
            let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
            doc.layers[0].mask.as_mut().unwrap().surface.write_region(Rect::from_xywh(0, 0, 4, 4), &[0.0; 16]);
        }
        s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
        assert_eq!(size(&s), (150, 2));
        let mask = &s.active().unwrap().doc.layers[0].mask.as_ref().unwrap().surface;
        assert_eq!(mask.default_pixel(), vec![1.0]);
        assert_eq!(sample(mask, 0, 0), if painted { 0.0 } else { 1.0 });
        // Beside the painted block, and past every stored tile.
        assert_eq!((sample(mask, 1, 0), sample(mask, 149, 1)), (1.0, 1.0), "painted: {painted}");
    }
}

#[test]
fn bitmap_to_grayscale_ratio_scales_samples_stored_beyond_the_canvas() {
    let mut s = bitmap_session(600, 8, |_, _| 0.0);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let mask = &mut doc.layers[0].mask.as_mut().unwrap().surface;
    // Whole blocks past the left, right and bottom edges, and half of a block past the left edge.
    mask.write_region(Rect::from_xywh(-8, 0, 4, 4), &[0.0; 16]);
    mask.write_region(Rect::from_xywh(600, 0, 4, 4), &[0.0; 16]);
    mask.write_region(Rect::from_xywh(0, 8, 4, 4), &[0.0; 16]);
    mask.write_region(Rect::from_xywh(-2, 0, 2, 4), &[0.0; 8]);
    s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
    assert_eq!(size(&s), (150, 2));
    let mask = &s.active().unwrap().doc.layers[0].mask.as_ref().unwrap().surface;
    assert_eq!((sample(mask, -2, 0), sample(mask, 150, 0), sample(mask, 0, 2)), (0.0, 0.0, 0.0));
    assert!((sample(mask, -1, 0) - 0.5).abs() < 0.01);
    assert_eq!((sample(mask, -3, 0), sample(mask, 151, 0), sample(mask, 1, 2)), (1.0, 1.0, 1.0));
}

#[test]
fn bitmap_to_grayscale_ratio_converts_a_tile_at_the_coordinate_limit() {
    let mut s = bitmap_session(600, 9, |_, _| 0.0);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let mask = &mut doc.layers[0].mask.as_mut().unwrap().surface;
    // Its first block starts at -2147483649, below `i32::MIN`; the last one ends beyond `i32::MAX`.
    mask.write_region(Rect::from_xywh(i32::MIN, 0, 5, 3), &[0.0; 15]);
    mask.write_region(Rect::from_xywh(i32::MAX - 3, 0, 3, 3), &[0.0; 9]);
    s.execute("image.mode.grayscale", json!({"ratio": 3})).unwrap();
    assert_eq!(size(&s), (200, 3));
    let mask = &s.active().unwrap().doc.layers[0].mask.as_ref().unwrap().surface;
    // One sample of the first block cannot be stored: it reads as the default pixel.
    assert!((sample(mask, -715_827_883, 0) - 1.0 / 3.0).abs() < 0.01);
    assert_eq!(sample(mask, -715_827_882, 0), 0.0);
    assert_eq!(sample(mask, 0, 0), 1.0);
}

#[test]
fn bitmap_to_grayscale_ratio_scales_mask_feather_and_forgets_layer_rects() {
    let mut s = bitmap_session(16, 16, |_, _| 0.0);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.layers[0].mask.as_mut().unwrap().feather = 8.0;
    doc.layers[0].psd_rect = Some(Rect::from_xywh(0, 0, 16, 16));
    s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
    let layer = &s.active().unwrap().doc.layers[0];
    assert_eq!(layer.mask.as_ref().unwrap().feather, 2.0);
    assert_eq!(layer.psd_rect, None);
}

#[test]
fn bitmap_to_grayscale_ratio_averages_blocks_that_cross_a_tile_edge() {
    // Pixels 0..256 are selected: exactly the first tile. Block 85 holds pixels 255, 256 and 257.
    for (width, height) in [(300, 3), (3, 300)] {
        let mut s = bitmap_session(width, height, |_, _| 0.0);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": width.min(256), "height": height.min(256)})).unwrap();
        s.execute("image.mode.grayscale", json!({"ratio": 3})).unwrap();
        let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
        let (x, y) = if width > height { (85, 0) } else { (0, 85) };
        assert!((sample(selection, x, y) - 1.0 / 3.0).abs() < 0.01, "{width}x{height}: {}", sample(selection, x, y));
    }
}

#[test]
fn bitmap_to_grayscale_ratio_resizes_the_before_image_through_undo_and_redo() {
    let painted = bitmap_session(200, 100, |x, y| if x < 6 || y < 2 { 0.0 } else { 1.0 });
    // Opened as painted, so that the before image starts from these pixels.
    let mut s = crate::session();
    s.add_document((*painted.active().unwrap().doc).clone(), None);
    let pixels = |doc: &Document| background(doc).read_region(Rect::from_xywh(0, 0, doc.size.width, doc.size.height));
    let matches_the_document = |s: &Session| {
        let (doc, before) = (&s.active().unwrap().doc, s.before_image().unwrap());
        assert_eq!(before.size, doc.size);
        assert!(pixels(&before).iter().zip(pixels(doc)).all(|(a, b)| (a - b).abs() < 0.01));
    };
    for ratio in [2, 4] {
        s.execute("image.mode.grayscale", json!({"ratio": ratio})).unwrap();
        matches_the_document(&s);
        s.execute("edit.undo", json!({})).unwrap();
        matches_the_document(&s);
        s.execute("edit.redo", json!({})).unwrap();
        matches_the_document(&s);
        s.execute("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn a_saved_action_keeps_the_size_ratio() {
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("A", vec![ActionStep::new("image.mode.grayscale", json!({"ratio": 4}))])).unwrap();
    let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let mut loaded = bitmap_session(16, 8, |_, _| 0.0);
    loaded.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(loaded.actions().list.actions()[0].steps, vec![ActionStep::new("image.mode.grayscale", json!({"ratio": 4}))]);
    loaded.execute("actions.play", json!({"action": "A"})).unwrap();
    assert_eq!((loaded.active().unwrap().doc.mode, size(&loaded)), (ColorMode::Grayscale, (4, 2)));

    // A ratio the command refuses is not saved as some other step.
    s.actions_mut().list.push(Action::new("B", vec![ActionStep::new("image.mode.grayscale", json!({"ratio": 17}))])).unwrap();
    assert!(s.execute("actions.save", json!({"action": "B"})).is_err());
}
