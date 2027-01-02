//! Layer > New Adjustment Layer > Photo Filter is greyed in Grayscale and refused in Indexed Color,
//! Bitmap and Multichannel documents (#25853); RGB (8/16/32 bit), CMYK and Lab keep working.

use serde_json::json;

use photocraft_engine::Session;

const PHOTO_FILTER: &str = "layer.newAdjustmentLayer.photoFilter";

fn document(mode: &str, depth: u32) -> Session {
    let mut session = photocraft_engine::session();
    session.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    session
}

fn assert_refused(mut session: Session, what: &str) {
    assert!(!session.is_enabled(PHOTO_FILTER), "{what}: the menu entry is greyed out");
    let (steps, layers) = {
        let open = session.active().unwrap();
        (open.history.past_len(), open.doc.layers.len())
    };
    assert!(session.execute(PHOTO_FILTER, json!({})).is_err(), "{what}: running it is refused");
    let open = session.active().unwrap();
    assert_eq!(open.history.past_len(), steps, "{what}: no history state");
    assert_eq!(open.doc.layers.len(), layers, "{what}: no layer added");
}

#[test]
fn grayscale_bitmap_indexed_and_multichannel_refuse_the_photo_filter_layer() {
    assert_refused(document("grayscale", 8), "Grayscale");
    assert_refused(document("bitmap", 1), "Bitmap");
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_refused(indexed, "Indexed Color");
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    assert_refused(multichannel, "Multichannel");
}

#[test]
fn rgb_cmyk_and_lab_keep_the_photo_filter_layer() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 8)] {
        let mut session = document(mode, depth);
        assert!(session.is_enabled(PHOTO_FILTER), "{mode} {depth} bit");
        let steps = session.active().unwrap().history.past_len();
        session.execute(PHOTO_FILTER, json!({})).unwrap();
        assert_eq!(session.active().unwrap().history.past_len(), steps + 1, "{mode} {depth} bit: one history state");
    }
}
