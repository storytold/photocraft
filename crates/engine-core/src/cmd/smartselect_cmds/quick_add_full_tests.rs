//! #24861: a Quick Selection Add stroke whose result is a full selection keeps it. A selection
//! whose default pixel is selected (everything outside its tiles selected; the case #13183 names
//! "an inverted one, or a full one with no tiles") holds the unselected hole in its tiles. A stroke
//! that covers the whole hole leaves every tile fully selected, so the sparse combine drops them
//! all and the result has no tiles. That is everything selected, not nothing.
//!
//! The selection is built directly, as the #13183 tests do: Select > Inverse and Select > All
//! store tiles over the canvas with an unselected default pixel.

use super::*;

const W: u32 = 200;
const H: u32 = 150;

/// A uniform white document at `depth` bits whose selection has a selected default pixel and an
/// unselected 20 × 20 hole at 50..70 × 50..70: everything but the hole is selected.
fn inverted_hole(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "background": "white"})).unwrap();
    let mut sel = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
    sel.fill_rect(Rect::new(50, 50, 70, 70), &[0.0]);
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(sel);
    s
}

fn at(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0))
}

#[test]
fn an_add_stroke_over_the_whole_hole_selects_everything() {
    for depth in [8, 16] {
        let mut s = inverted_hole(depth);
        assert_eq!(at(&s, 60, 60), 0.0, "{depth} bit: the hole starts unselected");
        assert_eq!(at(&s, 10, 10), 1.0, "{depth} bit: outside the hole starts selected");
        let r = s.execute("select.quick", json!({"points": [[60.0, 60.0]], "size": 60, "mode": "add"})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_some(), "{depth} bit: the full result is kept, not dropped");
        assert_eq!(r["selected"], json!(true), "{depth} bit: {r}");
        for (x, y) in [(60, 60), (50, 50), (69, 69), (0, 0), (W as i32 - 1, H as i32 - 1)] {
            assert_eq!(at(&s, x, y), 1.0, "{depth} bit: ({x}, {y}) is selected");
        }
    }
}

/// The control: a Subtract stroke that empties the selection still leaves none.
#[test]
fn a_subtract_stroke_that_empties_the_selection_leaves_none() {
    for depth in [8, 16] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "background": "white"})).unwrap();
        s.execute("select.rect", json!({"x": 50, "y": 50, "width": 20, "height": 20})).unwrap();
        let r = s.execute("select.quick", json!({"points": [[60.0, 60.0]], "size": 60, "mode": "subtract"})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_none(), "{depth} bit: nothing is left selected");
        assert_eq!(r["selected"], json!(false), "{depth} bit: {r}");
    }
}

