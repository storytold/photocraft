//! #30435: `image.mode.grayscale` on a Bitmap document accepts a `ratio` (1..=16) and averages each
//! `ratio x ratio` block into a Grayscale pixel while keeping the resolution unchanged.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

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

    // Indivisible size (not measured) stays valid and converts without panic.
    let mut s = bitmap_session(10, 7, |x, _| if x < 5 { 0.0 } else { 1.0 });
    s.execute("image.mode.grayscale", json!({"ratio": 4})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert!(st.doc.size.width >= 1 && st.doc.size.height >= 1);

    // Non-Bitmap grayscale call without ratio keeps size.
    let mut rgb = crate::session();
    rgb.execute("file.new", json!({"width": 32, "height": 16, "background": "white"})).unwrap();
    rgb.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!((rgb.active().unwrap().doc.size.width, rgb.active().unwrap().doc.size.height), (32, 16));
}
