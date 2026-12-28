//! #32466: Wind is not available in Indexed Color, 16-bit RGB, 32-bit RGB, or Bitmap documents.

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Session};

const WIND: &str = "filter.stylize.wind";
const LAST_FILTER: &str = "filter.lastFilter";
const BOX_BLUR: &str = "filter.blur.boxBlur";

fn doc_session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.edit("edge", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut dark = vec![0.0; surf.channels()];
        *dark.last_mut().unwrap() = 1.0;
        surf.fill_rect(Rect::new(0, 0, 12, 8), &dark);
        Ok(())
    })
    .unwrap();
    s
}

fn assert_refused(s: &mut Session, id: &str, expected: &str) {
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    assert!(!s.is_enabled(id), "{id} should be disabled ({expected})");
    let reason = s.disabled_reason(id).expect("disabled reason");
    assert!(reason.contains(expected), "{id}: expected `{expected}` in `{reason}`");
    let err = s.execute(id, json!({})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(cmd, why) if cmd == WIND && why.contains(expected)), "{id}: {err}");
    let job_err = s.start(id, json!({})).unwrap_err();
    assert_eq!(job_err, err, "{id} background job refusal");
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} changed document");
    assert_eq!(s.active().unwrap().history.entries(), history, "{id} changed history");
}

#[test]
fn wind_is_refused_in_indexed_high_bit_rgb_and_bitmap_and_last_filter_follows() {
    for (depth, expected) in [(16, "16-bit"), (32, "32-bit")] {
        let mut s = doc_session("rgb", depth);
        assert_refused(&mut s, WIND, expected);
        // Other filters are unchanged, and Last Filter repeating them still works.
        assert!(s.is_enabled(BOX_BLUR), "Box Blur in {depth}-bit RGB");
        s.execute(BOX_BLUR, json!({"radius": 2})).unwrap();
        assert!(s.is_enabled(LAST_FILTER), "Last Filter (Box Blur) in {depth}-bit RGB");
        s.execute(LAST_FILTER, json!({})).unwrap();
    }

    // Indexed Color and Bitmap stay refused.
    let mut indexed = doc_session("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_refused(&mut indexed, WIND, "Indexed Color");

    let mut bitmap = doc_session("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_refused(&mut bitmap, WIND, "Bitmap");

    // Last Filter that would repeat Wind is refused in 16-bit RGB, 32-bit RGB and Indexed Color.
    let mut s = doc_session("rgb", 8);
    s.execute(WIND, json!({})).unwrap();
    assert!(s.is_enabled(LAST_FILTER));

    s.execute("image.mode.bits16", json!({})).unwrap();
    assert_refused(&mut s, WIND, "16-bit");
    assert_refused(&mut s, LAST_FILTER, "16-bit");

    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_refused(&mut s, WIND, "32-bit");
    assert_refused(&mut s, LAST_FILTER, "32-bit");

    s.execute("image.mode.bits8", json!({})).unwrap();
    assert!(s.is_enabled(WIND));
    assert!(s.is_enabled(LAST_FILTER));
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_refused(&mut s, LAST_FILTER, "Indexed Color");
}

#[test]
fn wind_keeps_allowed_modes_and_unmeasured_mask_channel_and_smart_filter_paths() {
    for (mode, depth) in [("rgb", 8), ("grayscale", 8), ("grayscale", 16), ("grayscale", 32), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)] {
        let mut s = doc_session(mode, depth);
        assert!(s.is_enabled(WIND), "{mode} {depth}-bit");
        s.execute(WIND, json!({})).unwrap_or_else(|e| panic!("{mode} {depth}-bit: {e}"));
    }

    // Unmeasured targets in 16-bit and 32-bit RGB keep today's behaviour: layer mask, alpha channel, Quick Mask.
    for depth in [16, 32] {
        let mut s = doc_session("rgb", depth);
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        assert!(s.is_enabled(WIND), "layer mask in {depth}-bit RGB");
        s.execute(WIND, json!({})).unwrap();

        s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        assert!(s.is_enabled(WIND), "alpha channel in {depth}-bit RGB");
        s.execute(WIND, json!({})).unwrap();

        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 8})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert!(s.is_enabled(WIND), "Quick Mask in {depth}-bit RGB");
        s.execute(WIND, json!({})).unwrap();

        // A shown smart filter mask takes Wind, and Last Filter repeating it agrees.
        let mut s = doc_session("rgb", depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 8})).unwrap();
        s.execute(BOX_BLUR, json!({"radius": 2})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
        s.execute(WIND, json!({})).unwrap();
        assert!(s.is_enabled(LAST_FILTER), "Last Filter on a filter mask in {depth}-bit RGB: {:?}", s.disabled_reason(LAST_FILTER));
        s.execute(LAST_FILTER, json!({})).unwrap();

        // With the mask view off, both would add a Wind smart filter, which is refused.
        s.execute("view.layerMask", json!({"mode": "off", "mask": "filter"})).unwrap();
        assert_refused(&mut s, WIND, &format!("{depth}-bit"));
        assert_refused(&mut s, LAST_FILTER, &format!("{depth}-bit"));
    }
}
