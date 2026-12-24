//! #25880: Place Scale Marker is greyed in Bitmap and Indexed Color documents, and running it there changes nothing.

use super::*;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn markers(s: &Session) -> usize {
    scale_marker_groups(&s.active().unwrap().doc).len()
}

fn assert_refused(s: &mut Session) {
    assert!(s.disabled_reason(PLACE).is_some(), "greyed");
    let (before, layers) = (steps(s), markers(s));
    assert!(s.execute(PLACE, json!({"color": "black"})).is_err(), "refused");
    assert_eq!(steps(s), before, "no History step");
    assert_eq!(markers(s), layers, "no marker group");
}

#[test]
fn bitmap_document_refuses_the_scale_marker() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "mode": "bitmap", "background": "white"})).unwrap();
    assert_refused(&mut s);
}

#[test]
fn indexed_document_refuses_the_scale_marker() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_refused(&mut s);
}

#[test]
fn other_modes_and_no_document_keep_their_state() {
    let mut s = crate::session();
    assert!(s.disabled_reason(PLACE).is_some(), "greyed with no document");
    for (mode, depth) in [("rgb", 8), ("grayscale", 8), ("cmyk", 8), ("lab", 16)] {
        s.execute("file.new", json!({"width": 160, "height": 120, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        assert!(s.disabled_reason(PLACE).is_none(), "{mode} stays enabled");
    }
}
