use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::*;

const MASK_FORMAT: PixelFormat = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);

fn new_filled_doc(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    crate::tests::fill_active(&mut s, None, "#336699");
    s
}

#[test]
fn elliptical_feathered_and_multi_part_selections_disable_and_reject_define() {
    let mut s = new_filled_doc(160, 120);
    let before = s.patterns.items.len();

    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 60, "height": 40, "ellipse": true})).unwrap();
    assert!(!s.is_enabled("edit.definePattern"));
    assert!(s.execute("edit.definePattern", json!({})).is_err());

    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 40, "feather": 5})).unwrap();
    assert!(!s.is_enabled("edit.definePattern"));
    assert!(s.execute("edit.definePattern", json!({})).is_err());

    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.rect", json!({"x": 65, "y": 45, "width": 20, "height": 20, "mode": "add"})).unwrap();
    assert!(!s.is_enabled("edit.definePattern"));
    assert!(s.execute("edit.definePattern", json!({})).is_err());

    assert_eq!(s.patterns.items.len(), before);
}

#[test]
fn single_sharp_rectangle_and_clipped_selection_and_explicit_rect_succeed() {
    let mut s = new_filled_doc(120, 80);
    for (x, y) in [(60, 30), (100, 60), (5, 5)] {
        crate::tests::fill_active(&mut s, Some(Rect::new(x, y, x + 1, y + 1)), "#ffffff");
    }

    assert!(s.is_enabled("edit.definePattern"));
    let whole = s.execute("edit.definePattern", json!({"name": "Whole"})).unwrap();
    assert_eq!(whole["info"]["width"], json!(120));
    assert_eq!(whole["info"]["height"], json!(80));

    s.execute("select.rect", json!({"x": 60, "y": 30, "width": 50, "height": 45})).unwrap();
    assert!(s.is_enabled("edit.definePattern"));
    let sub = s.execute("edit.definePattern", json!({"name": "Sub"})).unwrap();
    assert_eq!(sub["info"]["width"], json!(50));
    assert_eq!(sub["info"]["height"], json!(45));

    s.execute("select.rect", json!({"x": 100, "y": 60, "width": 40, "height": 40})).unwrap();
    assert!(s.is_enabled("edit.definePattern"));
    let clipped = s.execute("edit.definePattern", json!({"name": "Clipped"})).unwrap();
    assert_eq!(clipped["info"]["width"], json!(20));
    assert_eq!(clipped["info"]["height"], json!(20));

    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 30, "ellipse": true})).unwrap();
    let explicit = s.execute("edit.definePattern", json!({"name": "Explicit", "rect": [5, 5, 25, 25]})).unwrap();
    assert_eq!(explicit["info"]["width"], json!(20));
    assert_eq!(explicit["info"]["height"], json!(20));
}

#[test]
fn oversized_sharp_selections_report_the_pattern_size_limit() {
    let mut s = crate::session();
    let side = photocraft_doc::pattern::MAX_PAINT_PIXELS.isqrt() as u32 + 1;
    s.execute("file.new", json!({"width": side, "height": side, "background": "transparent"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let before = s.patterns.items.len();

    // A reloaded mask may have no solid-selection proof even when it is a sharp rectangle.
    let mut unproven = Surface::new(MASK_FORMAT);
    unproven.fill_rect(s.active().unwrap().doc.bounds(), &[1.0]);
    for selection in [s.active().unwrap().doc.selection.clone().unwrap(), unproven] {
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(selection);
        assert!(s.is_enabled("edit.definePattern"), "the sharp rectangle reaches the size check");
        for err in [default_capture_bounds(&s).unwrap_err(), s.execute("edit.definePattern", json!({})).unwrap_err()] {
            assert!(err.to_string().contains("patterns are limited to"), "{err}");
        }
        assert_eq!(s.patterns.items.len(), before, "oversized captures never create a pattern");
    }
}

#[test]
fn odd_selection_masks_never_panic() {
    let mut s = new_filled_doc(64, 64);

    crate::tests::fill_active(&mut s, Some(Rect::new(0, 0, 1, 1)), "#ffffff");
    // Empty mask
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(Surface::new(MASK_FORMAT));
    assert!(!s.is_enabled("edit.definePattern"));
    assert!(s.execute("edit.definePattern", json!({})).is_err());

    // One-pixel sharp selection
    let mut one_px = Surface::new(MASK_FORMAT);
    one_px.write_region(Rect::new(10, 10, 11, 11), &[1.0]);
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(one_px);
    assert!(s.is_enabled("edit.definePattern"));
    let one = s.execute("edit.definePattern", json!({"name": "OnePx"})).unwrap();
    assert_eq!(one["info"]["width"], json!(1));
    assert_eq!(one["info"]["height"], json!(1));

    // Larger than the canvas
    let mut huge = Surface::new(MASK_FORMAT);
    huge.write_region(Rect::new(-10, -10, 80, 80), &vec![1.0; 90 * 90]);
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(huge);
    assert!(s.is_enabled("edit.definePattern"));
    let full = s.execute("edit.definePattern", json!({"name": "Full"})).unwrap();
    assert_eq!(full["info"]["width"], json!(64));
    assert_eq!(full["info"]["height"], json!(64));
}
