use photocraft_geom::Rect;
use serde_json::json;

use super::tests::paint_halves;

fn cmyk(depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "mode": "cmyk", "depth": depth})).unwrap();
    paint_halves(&mut s);
    s
}

fn inks(s: &crate::Session) -> Vec<Vec<f32>> {
    let st = s.active().unwrap();
    st.doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.surface.read_region(Rect::new(0, 0, 8, 4))).collect()
}

#[test]
fn deep_cmyk_is_refused_and_left_unchanged() {
    for depth in [16, 32] {
        let mut s = cmyk(depth);
        assert!(!s.is_enabled("image.trap"), "{depth}-bit CMYK");
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        assert!(s.execute("image.trap", json!({"width": 1})).is_err(), "{depth}-bit CMYK");
        let st = s.active().unwrap();
        assert_eq!(*st.doc, *before);
        assert_eq!(st.history.past_len(), steps);
    }
    assert!(cmyk(8).is_enabled("image.trap"));
}

#[test]
fn multichannel_from_cmyk_traps_its_inks_in_one_step() {
    let mut s = cmyk(8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.is_enabled("image.trap"));
    let before = inks(&s);
    assert_eq!(before.len(), 4);
    let steps = s.active().unwrap().history.past_len();

    // 2 px: each of the two inks moves at least 1 px into the other, however the overlap is shared.
    s.execute("image.trap", json!({"width": 2})).unwrap();
    let after = inks(&s);
    assert!(after[1][3] > before[1][3], "magenta spread into the cyan edge");
    assert!(after[0][4] > before[0][4], "cyan spread into the magenta edge");
    assert_eq!(after[1][0], 0.0, "no magenta away from the edge");
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("Trap"));

    s.undo();
    assert_eq!(inks(&s), before);
}

#[test]
fn other_multichannel_documents_stay_refused() {
    let mut deep = cmyk(16);
    deep.execute("image.mode.multichannel", json!({})).unwrap();
    let mut from_rgb = crate::session();
    from_rgb.execute("file.new", json!({"width": 8, "height": 4, "mode": "rgb"})).unwrap();
    from_rgb.execute("image.mode.multichannel", json!({})).unwrap();
    for (what, mut s) in [("16-bit", deep), ("from RGB", from_rgb)] {
        assert_eq!(s.active().unwrap().doc.mode, photocraft_color::ColorMode::Multichannel);
        assert!(!s.is_enabled("image.trap"), "Multichannel {what}");
        assert!(s.execute("image.trap", json!({"width": 1})).is_err(), "Multichannel {what}");
    }
}

#[test]
fn multichannel_enlarged_past_the_memory_budget_is_refused() {
    let mut s = cmyk(8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("image.canvasSize", json!({"width": 300_000, "height": 300_000, "extensionColor": "transparent"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let e = s.execute("image.trap", json!({"width": 1})).unwrap_err().to_string();
    assert!(e.contains("working memory"), "{e}");
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "the document is untouched");
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn multichannel_trap_stores_no_blank_tiles() {
    let mut s = cmyk(8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("image.canvasSize", json!({"width": 2000, "height": 2000, "extensionColor": "transparent"})).unwrap();
    let tiles =
        |s: &crate::Session| -> Vec<usize> { s.active().unwrap().doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.surface.tile_count()).collect() };
    let before = tiles(&s);
    s.execute("image.trap", json!({"width": 1})).unwrap();
    assert_eq!(tiles(&s), before);
}

#[test]
fn a_failed_multichannel_trap_allocation_changes_nothing() {
    let mut s = cmyk(8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    // The interleaved inks, the four planes read into them and the plane written back.
    for skip in 0..6 {
        crate::allocation::fail_after_for_test(skip);
        let e = s.execute("image.trap", json!({"width": 1})).unwrap_err().to_string();
        assert!(e.contains("not enough memory for Trap"), "allocation {skip}: {e}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "allocation {skip}");
        assert_eq!(st.history.past_len(), steps, "allocation {skip}: no history step");
    }
}
