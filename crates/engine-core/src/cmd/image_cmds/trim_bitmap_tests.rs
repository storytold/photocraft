//! Image > Trim is unavailable in Bitmap mode (#26693).

use super::*;

const TRIM: &str = "image.trim";

fn session(mode: &str, depth: u8) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn bitmap_refuses_trim_without_changing_the_document_or_history() {
    let mut s = session("grayscale", 8);
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    // Trimming the white border by its top-left colour would leave just the black square.
    s.edit("Black square", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        let black = photocraft_raster::from_rgba(&surface.format(), [0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(2, 2, 6, 6), &black);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap();
    assert_eq!(before.doc.mode, ColorMode::Bitmap);
    let (doc, steps) = (before.doc.clone(), before.history.past_len());
    assert!(!s.is_enabled(TRIM));
    let reason = s.disabled_reason(TRIM).unwrap();
    assert!(reason.contains("Bitmap"), "{reason}");
    let error = s.execute(TRIM, json!({"basedOn": "topLeft"})).unwrap_err();
    assert_eq!(error, EngineError::Disabled(TRIM.into(), reason));
    let after = s.active().unwrap();
    assert_eq!(after.doc, doc, "canvas and pixels unchanged");
    assert_eq!(after.history.past_len(), steps);
}

#[test]
fn trim_stays_available_in_other_modes_and_depths() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("grayscale", 8), ("cmyk", 8), ("lab", 8)] {
        assert!(session(mode, depth).is_enabled(TRIM), "{mode} at {depth} bits");
    }
    let mut s = session("rgb", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    assert!(s.is_enabled(TRIM));
}
