//! #30416: Bitmap uses the gray plane of an 8-bit Duotone image. Higher depths are unavailable.

use photocraft_color::ColorMode;
use serde_json::json;

use crate::{EngineError, Session};

fn duotone() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "mode": "gray", "background": "white"})).unwrap();
    s.edit("Black left half", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::from_xywh(0, 0, 8, 8), &[0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    // Even the black half prints light with these inks.
    s.execute("image.mode.duotone", json!({"inks": [{"color": "#ffffaa"}, {"color": "#aaffff"}]})).unwrap();
    s
}

#[test]
fn bitmap_threshold_reads_the_gray_plane_and_undo_restores_the_inks() {
    let mut s = duotone();
    let before = s.active().unwrap().doc.clone();
    assert!(s.is_enabled("image.mode.bitmap"));
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Bitmap);
    assert!(doc.duotone.is_none());
    let pixels = doc.layers[0].surface().unwrap();
    assert!(pixels.rgba(2, 4)[0] < 0.01);
    assert!(pixels.rgba(12, 4)[0] > 0.99);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Duotone);
    assert_eq!(s.active().unwrap().doc.duotone, before.duotone);
}

#[test]
fn higher_depths_are_refused_without_touching_the_document_or_history() {
    let mut s = duotone();
    assert!(s.is_enabled("image.mode.bits8"));
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    for cmd in ["image.mode.bits16", "image.mode.bits32"] {
        assert!(s.disabled_reason(cmd).is_some_and(|why| why.contains("Duotone")), "{cmd}");
        assert!(matches!(s.execute(cmd, json!({})), Err(EngineError::Disabled(..))), "{cmd}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.entries(), history);
    }
}

#[test]
fn an_oversized_bitmap_output_leaves_a_moved_floating_piece_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 8, "mode": "gray", "background": "white", "resolution": 72})).unwrap();
    s.execute("image.mode.duotone", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    // 1000 px at 72 ppi is 416,667 px at 30,000 ppi: more than a document may have.
    for params in [json!({"resolution": 30000}), json!({"resolution": 30000, "method": "threshold"}), json!({"method": "halftone", "angle": 200})] {
        assert!(s.execute("image.mode.bitmap", params.clone()).is_err(), "{params}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{params}: the piece still floats");
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "{params}");
        assert_eq!(s.active().unwrap().history.entries(), history, "{params}");
    }
}
