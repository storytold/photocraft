//! #29829: Feather can store real selection coverage beyond the canvas.

use super::{Rect, Session, Surface, json};

fn canvas() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

fn selection(s: &Session) -> &Surface {
    s.active().unwrap().doc.selection.as_ref().unwrap()
}

fn feather(s: &mut Session, enabled: bool) {
    s.execute("select.modify.feather", json!({"radius": 10, "applyAtCanvasBounds": enabled})).unwrap();
}

fn check_strength(mask: &Surface, x: i32, expected: i32) {
    let actual = (mask.pixel(x, 150)[0] * 255.0).round() as i32;
    assert!((actual - expected).abs() <= 3, "x={x}: expected {expected}, got {actual}");
}

#[test]
fn the_fade_outside_select_all_moves_back_onto_the_canvas() {
    let mut s = canvas();
    s.execute("select.all", json!({})).unwrap();
    feather(&mut s, true);
    let mask = selection(&s);
    assert_eq!(mask.content_bounds(), Rect::new(-26, -26, 426, 326));
    for (x, expected) in [132, 142, 151, 161, 170, 179, 187, 195, 203, 210, 216, 222].into_iter().enumerate() {
        check_strength(mask, x as i32, expected);
    }
    let falloff = [123, 113, 104, 94, 85, 76, 68, 60, 52, 45, 39, 33, 28, 23, 19, 16, 13, 10, 8, 6, 4, 3, 2, 1, 1];
    for (i, expected) in falloff.into_iter().enumerate() {
        check_strength(mask, -1 - i as i32, expected);
    }
    s.execute("select.transformSelection", json!({"dx": 30})).unwrap();
    for (i, expected) in falloff.into_iter().enumerate() {
        check_strength(selection(&s), 29 - i as i32, expected);
    }
}

#[test]
fn only_the_enabled_option_extends_a_selection_ending_at_the_edge() {
    let mut s = canvas();
    s.execute("select.all", json!({})).unwrap();
    feather(&mut s, false);
    assert_eq!(selection(&s).content_bounds(), Rect::new(0, 0, 400, 300));
    assert_eq!(selection(&s).pixel(0, 0), vec![1.0]);
    for enabled in [false, true] {
        s.execute("select.rect", json!({"x": 0, "y": 100, "width": 200, "height": 100})).unwrap();
        feather(&mut s, enabled);
        let left = if enabled { -26 } else { 0 };
        assert_eq!(selection(&s).content_bounds(), Rect::new(left, 74, 226, 226));
        check_strength(selection(&s), 0, if enabled { 132 } else { 255 });
        check_strength(selection(&s), -1, if enabled { 123 } else { 0 });
    }
}

#[test]
fn feather_follows_the_lasso_across_each_canvas_edge() {
    for ([l, t, r, b], x, y) in
        [([-50, 100, 200, 200], 0, 150), ([200, 100, 450, 200], 399, 150), ([100, -50, 300, 150], 200, 0), ([100, 150, 300, 350], 200, 299)]
    {
        let mut s = canvas();
        s.execute("select.lasso", json!({"points": [[l,t], [r,t], [r,b], [l,b]]})).unwrap();
        feather(&mut s, true);
        let mask = selection(&s);
        assert_eq!(mask.content_bounds(), Rect::new(l, t, r, b).inflate(26));
        assert_eq!(mask.pixel(x, y), vec![1.0]);
    }
}

#[test]
fn an_interior_selection_on_a_small_canvas_keeps_the_old_samples_and_gains_a_fringe() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 75, "height": 61})).unwrap();
    s.execute("select.rect", json!({"x": 28, "y": 22, "width": 11, "height": 11})).unwrap();
    let area = s.active().unwrap().doc.bounds();
    let before = super::sel::mask_from_surface(Some(selection(&s)), area);
    let expected = super::sel::feather(&before, 75, 61, 25.0);
    let clipped = super::sel::mask_to_surface(&expected, area);
    s.execute("select.modify.feather", json!({"radius": 25, "applyAtCanvasBounds": true})).unwrap();
    assert_eq!(super::sel::mask_from_surface(Some(selection(&s)), area), super::sel::mask_from_surface(Some(&clipped), area));
    assert!(selection(&s).pixel(-1, 27)[0] > 0.0);
}

#[test]
fn oversized_feather_is_rejected_before_materializing_the_mask() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_geom::Size;
    let mut doc = super::Document::new("wide", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    let mut sparse = Surface::new(PixelFormat::GRAY8);
    sparse.write_pixel(0, 0, &[1.0]);
    sparse.write_pixel(50_000, 30_000, &[1.0]);
    doc.selection = Some(sparse);
    let mut s = crate::session();
    s.add_document(doc, None);
    let error = s.execute("select.modify.feather", json!({"radius": 10, "applyAtCanvasBounds": true})).unwrap_err();
    assert!(error.to_string().contains("the selection is too large to modify"), "{error}");
    assert_eq!(selection(&s).pixel(50_000, 30_000), vec![1.0]);
}
