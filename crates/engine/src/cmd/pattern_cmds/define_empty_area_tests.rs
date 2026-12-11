use serde_json::json;

use super::*;

/// Selects `area` of the active document.
fn select(s: &mut Session, area: Rect) {
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(area, &[1.0]);
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(selection);
}

#[test]
fn transparent_document_without_selection_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8, "background": "transparent"})).unwrap();
    let before = s.patterns.items.len();
    let err = s.execute("edit.definePattern", json!({})).unwrap_err().to_string();
    assert!(err.contains(EMPTY_AREA_ERROR), "{err}");
    assert_eq!(s.patterns.items.len(), before);
}

#[test]
fn transparent_selection_over_nothing_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8, "background": "transparent"})).unwrap();
    select(&mut s, Rect::new(5, 5, 10, 10));
    let before = s.patterns.items.len();
    let err = s.execute("edit.definePattern", json!({})).unwrap_err().to_string();
    assert!(err.contains(EMPTY_AREA_ERROR), "{err}");
    assert_eq!(s.patterns.items.len(), before);
}

#[test]
fn hidden_or_zero_opacity_layer_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "depth": 8, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, None, "#ff0000");
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert!(s.execute("edit.definePattern", json!({})).unwrap_err().to_string().contains(EMPTY_AREA_ERROR));

    s.execute("layer.setProps", json!({"visible": true, "opacity": 0.0})).unwrap();
    assert!(s.execute("edit.definePattern", json!({})).unwrap_err().to_string().contains(EMPTY_AREA_ERROR));
}

#[test]
fn one_by_one_white_document_still_defines() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1, "height": 1, "depth": 8, "background": "white"})).unwrap();
    let r = s.execute("edit.definePattern", json!({"name": "WhitePx"})).unwrap();
    assert_eq!(r["info"]["width"], 1);
    assert_eq!(r["info"]["height"], 1);
}

#[test]
fn partly_transparent_area_defines_and_keeps_transparency() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(5, 5, 25, 25)), "#ff0000");
    let r = s.execute("edit.definePattern", json!({"name": "RedSquare"})).unwrap();
    let id = r["pattern"].as_str().unwrap();
    let pat = s.patterns.items.iter().find(|p| p.id == id).unwrap();
    assert_eq!((pat.width, pat.height), (40, 30));
    let corner = pat.surface.read_region(Rect::new(0, 0, 1, 1));
    assert_eq!(corner[3], 0.0, "outside red rect stays transparent");
    let inside = pat.surface.read_region(Rect::new(10, 10, 11, 11));
    assert!(inside[0] > 0.9 && inside[3] > 0.9, "inside red rect is red and opaque: {inside:?}");
}
