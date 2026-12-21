use super::*;
use photocraft_color::PixelFormat;
use serde_json::json;

/// A 400 × 300 canvas with nothing selected.
fn canvas() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

/// Selection strength at a pixel, 0 to 1; pixels past the canvas are read too.
fn strength(s: &Session, x: i32, y: i32) -> f32 {
    s.active().and_then(|d| d.doc.selection.as_ref()).map_or(0.0, |m| m.sample_channel(x, y, 0))
}

/// Bounds of the selected pixels, past the canvas included.
fn extent(s: &Session) -> Rect {
    s.active().and_then(|d| d.doc.selection.as_ref()).map_or(Rect::EMPTY, |m| m.content_bounds())
}

#[test]
fn border_follows_selection_past_canvas_edge() {
    // Reference (Border 4): a selection past the left edge keeps its band at its own edge, outside
    // the canvas. Its interior past the left edge makes no band along the canvas edge.
    let mut s = canvas();
    s.execute("select.lasso", json!({"points": [[-50, 100], [200, 100], [200, 200], [-50, 200]]})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(-54, 96, 204, 204));
    assert!((0..8).all(|x| strength(&s, x, 150) <= 0.01), "no band on the canvas edge");
    assert!(strength(&s, -51, 150) > 0.0, "the band runs along the selection's own edge");

    // Mirrored: past the top edge, past the right edge and past the bottom edge.
    let mut s = canvas();
    s.execute("select.lasso", json!({"points": [[100, -50], [200, -50], [200, 100], [100, 100]]})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(96, -54, 204, 104));
    assert!((0..8).all(|y| strength(&s, 150, y) <= 0.01), "no band on the top canvas edge");

    let mut s = canvas();
    s.execute("select.lasso", json!({"points": [[300, 100], [450, 100], [450, 200], [300, 200]]})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(296, 96, 454, 204));
    assert!((392..400).all(|x| strength(&s, x, 150) <= 0.01), "no band on the right canvas edge");

    let mut s = canvas();
    s.execute("select.lasso", json!({"points": [[100, 200], [200, 200], [200, 350], [100, 350]]})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(96, 196, 204, 354));
    assert!((292..300).all(|y| strength(&s, 150, y) <= 0.01), "no band on the bottom canvas edge");

    // Select All keeps its band on the canvas and extends it by the radius past each edge.
    let mut s = canvas();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(-4, -4, 404, 304));
    let band = [0, 1, 2, 3].map(|x| strength(&s, x, 150));
    assert!(band[0] > band[1] && band[1] > band[2] && band[2] > band[3] && band[3] > 0.0, "{band:?}");
    assert!(strength(&s, 150, 0) > strength(&s, 150, 3), "the top edge keeps its band");

    // A selection that ends exactly at the left edge: the same band as Select All on that edge.
    let mut s = canvas();
    s.execute("select.lasso", json!({"points": [[0, 100], [200, 100], [200, 200], [0, 200]]})).unwrap();
    s.execute("select.modify.border", json!({"radius": 4})).unwrap();
    assert_eq!(extent(&s), Rect::new(-4, 96, 204, 204));
    let band = [0, 1, 2, 3].map(|x| strength(&s, x, 150));
    assert!(band[0] > band[1] && band[1] > band[2] && band[2] > band[3] && band[3] > 0.0, "{band:?}");
}

#[test]
fn border_refuses_a_window_past_the_modify_limit_before_reading_it() {
    let mut s = canvas();
    // Two single pixels 40000 apart: the content spans about 1.6e9 pixels, past MAX_MODIFY_PIXELS,
    // yet only two tiles are stored.
    let mut far = Surface::new(PixelFormat::GRAY8);
    far.fill_rect(Rect::new(-20000, -20000, -19999, -19999), &[1.0]);
    far.fill_rect(Rect::new(20000, 20000, 20001, 20001), &[1.0]);
    s.edit("Set Far Selection", |doc, _| {
        doc.selection = Some(far);
        Ok(())
    })
    .unwrap();
    let before = extent(&s);
    let err = s.execute("select.modify.border", json!({"radius": 4})).unwrap_err().to_string();
    assert!(err.contains("the selection is too large to modify"), "{err}");
    assert_eq!(extent(&s), before);
}
