//! The Photomerge option that fills transparent areas leaves a top layer named after the first
//! source plus " (merged)", and selects the transparent area it filled (#14096).

#![cfg(not(target_arch = "wasm32"))]

use super::*;

use super::photomerge_layer_order_tests::{scene, three_tiles};

/// The three overlapping tiles of the layer-order tests, merged with or without the fill.
fn merged(fill: bool) -> Session {
    let mut s = three_tiles();
    s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "contentAwareFill": fill})).unwrap();
    s
}

/// Three overlapping tiles cut from a 700x300 scene: the first two span the full height and the
/// third starts 30 rows down, which leaves a transparent corner at the top right.
fn tiles_with_corner_gap() -> Session {
    let (sw, sh, t) = (700usize, 300usize, 300usize);
    let sc = scene(sw, sh);
    let mut s = crate::session();
    for (k, (x0, y0)) in [(0usize, 0usize), (200, 0), (400, 30)].into_iter().enumerate() {
        let th = sh - y0;
        let mut d = Document::new(format!("t{}.tif", k + 1), Size::new(t as u32, th as u32), ColorMode::Rgb, SampleType::U8);
        let fmt = d.pixel_format();
        let n = fmt.channels();
        let mut data = vec![0.0f32; t * th * n];
        for (i, o) in data.chunks_exact_mut(n).enumerate() {
            photocraft_raster::from_rgba_into(&fmt, sc[(y0 + i / t) * sw + x0 + i % t], o);
        }
        let mut surf = Surface::new(fmt);
        surf.write_region(Rect::new(0, 0, t as i32, th as i32), &data);
        d.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
        s.add_document(d, None);
    }
    s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "contentAwareFill": true})).unwrap();
    s
}

#[test]
fn the_filled_layer_is_named_after_the_first_source() {
    let s = merged(true);
    let top = s.active().unwrap().doc.layers.last().unwrap();
    assert_eq!(top.name, "t1.tif (merged)");
    assert!(top.mask.is_none(), "the merged layer has no mask");
}

#[test]
fn the_selection_is_the_transparent_area_the_fill_filled() {
    let s = tiles_with_corner_gap();
    let d = &s.active().unwrap().doc;
    let b = d.bounds();
    let sel = d.selection.as_ref().expect("a transparent corner leaves a selection");
    assert!(sel.rgba(b.x1 - 20, b.y0 + 10)[0] > 0.5, "a pixel in the transparent corner is selected");
    assert!(sel.rgba((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2)[0] < 0.5, "a pixel in the middle of the image is not");
    assert!(sel.rgba(b.x0 + 100, b.y0 + 150)[0] < 0.5, "a pixel inside the first tile is not");
}

#[test]
fn a_fully_covered_canvas_leaves_no_selection() {
    let s = merged(true);
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn without_the_fill_there_is_no_merged_layer_and_no_selection() {
    let s = merged(false);
    let d = &s.active().unwrap().doc;
    assert!(d.layers.iter().all(|l| !l.name.ends_with("(merged)")));
    assert!(d.selection.is_none());
}

#[test]
fn photomerge_edge_fill_observes_cancellation_during_the_solver() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let canvas = Rect::new(0, 0, 192, 144);
    let mut composite = Surface::new(PixelFormat::RGBA8);
    composite.fill_rect(canvas, &[0.25, 0.5, 0.75, 1.0]);
    // A genuine corner hole wide enough for a coarser solver level, with donors beside and below it.
    composite.fill_rect(Rect::new(132, 0, 192, 52), &[0.0; 4]);

    let cancelled = AtomicBool::new(false);
    let progressed_after_cancel = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |fraction: f32| {
        if cancel() {
            progressed_after_cancel.store(true, Ordering::Relaxed);
        } else if fraction > 0.0 && fraction < 0.9 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    let ctl = photocraft_raster::Interrupt::new(&cancel, &progress);
    let result = fill_photomerge_edges(&composite, canvas, &ctl);
    assert!(cancel(), "the fill reported intermediate solver progress");
    assert!(matches!(result, Err(photocraft_raster::Cancelled)), "the solver stopped after the cancellation request");
    assert!(!progressed_after_cancel.load(Ordering::Relaxed), "no later solver level completed");
}
