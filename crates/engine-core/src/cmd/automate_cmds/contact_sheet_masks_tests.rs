//! #13701: editable Contact Sheet images carry cell masks; flattened output is unchanged.
//! Synthetic PNGs only; adapted from the released rmsff #13881 test coverage.

use super::tests::{images, tmp};
use super::*;
use photocraft_doc::{BlendMode, Document};
use photocraft_geom::Rect;

fn sheet(s: &mut Session, dir: &str, extra: Value) -> Vec<usize> {
    let mut p = json!({"input":dir,"units":"pixels","width":200,"height":120,"resolution":72,
        "columns":2,"rows":2,"caption":false,"autoSpacing":false,"horizontal":10,"vertical":10,"flatten":false});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let r = s.execute("file.automate.contactSheetII", p).unwrap();
    r["documents"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect()
}

fn image_layers(d: &Document) -> Vec<&Layer> {
    d.layers.iter().filter(|l| l.name.starts_with("img") && matches!(l.content, LayerContent::Raster(_))).collect()
}

#[test]
fn editable_images_have_cell_masks_in_rgb_and_gray_at_both_depths() {
    let dir = tmp("masks-model-depth");
    images(&dir, 3, 20, 40);
    for mode in ["rgb", "gray"] {
        for depth in [8, 16] {
            let mut s = crate::session();
            let idx = sheet(&mut s, &dir, json!({"mode":mode,"depth":depth}))[0];
            let d = &s.documents()[idx].doc;
            assert!(d.background().is_some_and(|l| l.mask.is_none()));
            assert!(d.selection.is_none());
            let layers = image_layers(d);
            assert_eq!(layers.len(), 3);
            for (l, cell) in layers.into_iter().zip([Rect::new(5, 5, 105, 55), Rect::new(105, 5, 200, 55), Rect::new(5, 65, 105, 115)]) {
                let m = l.mask.as_ref().unwrap_or_else(|| panic!("{} has no cell mask ({mode}/{depth})", l.name));
                assert!(m.enabled && m.linked && m.density == 1.0 && m.feather == 0.0);
                assert_eq!((l.opacity, l.blend), (1.0, BlendMode::Normal));
                assert_eq!(m.surface.format().sample, d.depth);
                assert_eq!(m.surface.content_bounds(), cell);
                for (x, y) in [(cell.x0, cell.y0), (cell.x1 - 1, cell.y1 - 1)] {
                    assert_eq!(m.value(x, y), 1.0);
                }
                for (x, y) in [(cell.x0 - 1, cell.y0), (cell.x1, cell.y0), (cell.x0, cell.y0 - 1), (cell.x0, cell.y1), (-1, -1), (200, 120)] {
                    assert_eq!(m.value(x, y), 0.0);
                }
            }
        }
    }
}

#[test]
fn fractional_cells_preserve_pixels_and_flattened_runs_have_no_masks() {
    let dir = tmp("masks-flat-pixels");
    images(&dir, 4, 30, 60);
    for (mode, depth) in [("rgb", 8), ("gray", 8), ("rgb", 16), ("gray", 16)] {
        let mut s = crate::session();
        let extra = |flat| json!({"width":231,"height":131,"columns":3,"resolution":300,"autoSpacing":true,"mode":mode,"depth":depth,"flatten":flat});
        let layered = sheet(&mut s, &dir, extra(false))[0];
        let flat = sheet(&mut s, &dir, extra(true))[0];
        let d = &s.documents()[layered].doc;
        let mut old = (**d).clone();
        for l in &mut old.layers {
            l.mask = None;
        }
        assert!(image_layers(d).iter().all(|l| l.mask.is_some()));
        assert_eq!(photocraft_compose::flatten(d), photocraft_compose::flatten(&old), "mask must preserve current placement: {mode}/{depth}");
        let flat = &s.documents()[flat].doc;
        assert_eq!(photocraft_compose::flatten(flat), photocraft_compose::flatten(&old), "exact flattened pixels: {mode}/{depth}");
        assert!(flat.layers.iter().all(|l| l.mask.is_none()));
    }
}

#[test]
fn captions_are_unmasked_and_the_image_mask_stops_above_the_caption_band() {
    let dir = tmp("masks-captions");
    images(&dir, 3, 60, 30);
    let mut s = crate::session();
    let idx = sheet(&mut s, &dir, json!({"caption":true,"fontSize":10}))[0];
    let d = &s.documents()[idx].doc;
    let texts: Vec<_> = d.layers.iter().filter(|l| matches!(l.content, LayerContent::Text(_))).collect();
    assert_eq!(texts.len(), 3);
    assert!(texts.iter().all(|l| l.mask.is_none()));
    for (l, end) in image_layers(d).into_iter().zip([44, 44, 104]) {
        let m = l.mask.as_ref().unwrap();
        assert_eq!(m.surface.content_bounds().y1, end);
        let b = l.surface().unwrap().content_bounds();
        assert_eq!(m.value(b.x0, b.y0), 1.0);
        assert_eq!(m.value(b.x1 - 1, b.y1 - 1), 1.0);
        assert_eq!(m.value(b.x0, end), 0.0);
    }
}

#[test]
fn down_first_and_multipage_cells_are_clipped_to_the_page() {
    let dir = tmp("masks-down-pages");
    images(&dir, 5, 4, 8);
    let mut s = crate::session();
    let docs = sheet(&mut s, &dir, json!({"placeAcrossFirst":false}));
    assert_eq!(docs.len(), 2);
    let expected = [Rect::new(5, 5, 105, 55), Rect::new(5, 65, 105, 115), Rect::new(105, 5, 200, 55), Rect::new(105, 65, 200, 115)];
    for (page, idx) in docs.into_iter().enumerate() {
        for (l, cell) in image_layers(&s.documents()[idx].doc).into_iter().zip(expected) {
            assert_eq!(l.mask.as_ref().unwrap().surface.content_bounds(), cell, "page {page}");
        }
    }
    // A spacing wider than the cells leaves each image box one pixel at most, so its mask covers at most that pixel.
    let idx = sheet(&mut s, &dir, json!({"width":100,"height":100,"columns":3,"rows":2,"horizontal":110,"vertical":110}))[0];
    for l in image_layers(&s.documents()[idx].doc) {
        let m = l.mask.as_ref().unwrap();
        let b = m.surface.content_bounds();
        assert!(b.x1 - b.x0 <= 1 && b.y1 - b.y0 <= 1, "{b:?}");
        assert_eq!(m.value(110, 110), 0.0);
    }
}
