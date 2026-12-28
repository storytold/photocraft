//! #28498: above 1600 % zoom the Eraser's Block is smaller than a document pixel, and its edges round on their own, so
//! a click erases a pixel only where both its ranges round to one.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::Session;

const SIDE: i32 = 64;

fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIDE, "height": SIDE, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s
}

fn block(s: &mut Session, zoom: f64, points: &[[f64; 2]]) -> Value {
    s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": zoom, "points": points})).unwrap()
}

/// The erased pixels, after checking that none is partly erased.
fn erased(s: &Session) -> BTreeSet<(i32, i32)> {
    let layer = crate::active_layer_of(s).unwrap();
    let surface = layer.surface().unwrap();
    let mut cells = BTreeSet::new();
    for (x, y) in (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))) {
        let alpha = surface.rgba(x, y)[3];
        assert!(alpha == 0.0 || alpha == 1.0, "({x}, {y}) is partly erased: {alpha}");
        if alpha == 0.0 {
            cells.insert((x, y));
        }
    }
    cells
}

/// The history states so far, as their names.
fn states(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

/// At 2000 % the square is 0.8 px, from 0.35 before the pointer to 0.45 after it: with the pointer at .95 of a pixel it
/// runs from .60 to 1.40, and both ends round to the same pixel edge.
#[test]
fn a_click_erases_a_pixel_only_where_both_ranges_round_to_one() {
    let (hit, miss) = (0.5, 0.95);
    for (x, y, count) in [(hit, hit, 1), (hit, miss, 0), (miss, hit, 0), (miss, miss, 0)] {
        let mut s = doc();
        block(&mut s, 20.0, &[[20.0 + x, 30.0 + y]]);
        assert_eq!(erased(&s).len(), count, "at .{x} .{y}");
    }
}

#[test]
fn a_click_that_erases_nothing_still_adds_one_eraser_state() {
    let mut s = doc();
    let before = states(&s);
    block(&mut s, 20.0, &[[20.95, 30.95]]);
    assert!(erased(&s).is_empty());
    let after = states(&s);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().map(String::as_str), Some("Eraser"));
}

/// Up to 1600 % no place of the pointer misses, also where the zoom carries rounding noise.
#[test]
fn up_to_1600_percent_every_click_erases() {
    for zoom in [12.0, 16.0, 16.000_001] {
        let mut s = doc();
        for i in 0..16 {
            let before = erased(&s).len();
            block(&mut s, zoom, &[[f64::from(3 * i + 4) + f64::from(i) / 16.0, 30.0 + f64::from(i) / 16.0]]);
            assert!(erased(&s).len() > before, "zoom {zoom}: a click at {i}/16 of a pixel");
        }
    }
}

/// The reference's drags of 320 screen pixels at 2000 %: a flat one on a row that rounds to nothing erases nothing.
/// The diagonal one erases every pixel the square covers anywhere on its way, more than one per column.
#[test]
fn a_drag_sweeps_the_small_square() {
    let mut s = doc();
    let before = states(&s).len();
    block(&mut s, 20.0, &[[20.5, 30.95], [36.5, 30.95]]);
    assert!(erased(&s).is_empty());
    assert_eq!(states(&s).len(), before + 1);

    let mut s = doc();
    block(&mut s, 20.0, &[[20.5, 30.5], [36.5, 30.5]]);
    assert_eq!(erased(&s), (20..=36).map(|x| (x, 30)).collect(), "a flat drag along the middle of a row");

    // Every pixel the 0.35 + 0.45 px square covers after rounding, from a walk far finer than a screen pixel.
    let (a, d) = ([20.1, 30.3], [16.0, 8.0]);
    let mut want = BTreeSet::new();
    for i in 0..=100_000 {
        let f = f64::from(i) / 100_000.0;
        let cell = |v: f64| ((v - 0.35).round() < (v + 0.45).round()).then(|| (v - 0.35).round() as i32);
        if let (Some(x), Some(y)) = (cell(a[0] + d[0] * f), cell(a[1] + d[1] * f)) {
            want.insert((x, y));
        }
    }
    let mut s = doc();
    block(&mut s, 20.0, &[a, [a[0] + d[0], a[1] + d[1]]]);
    assert_eq!(erased(&s), want);
    assert_eq!(want.len(), 25, "as many as the reference's diagonal drag");
}

/// The square keeps shrinking with the zoom, and a zoom far past the view's limit is no error.
#[test]
fn the_square_shrinks_with_the_zoom() {
    let hits = |zoom: f64| {
        (0..20)
            .filter(|&i| {
                let mut s = doc();
                block(&mut s, zoom, &[[20.0 + f64::from(i) / 20.0, 30.5]]);
                !erased(&s).is_empty()
            })
            .count()
    };
    let (at_2000, at_3200, at_6400) = (hits(20.0), hits(32.0), hits(64.0));
    assert!(at_2000 > at_3200 && at_3200 > at_6400, "{at_2000} {at_3200} {at_6400}");
    block(&mut doc(), 1e300, &[[20.5, 30.5], [40.5, 30.5]]);
}

/// Erase to History sweeps the same square, also where it is smaller than the smallest brush (past 3200 %).
#[test]
fn erase_to_history_restores_with_the_same_square() {
    for (zoom, y, restored) in [(20.0, 30.95, 0), (20.0, 30.5, 17), (64.0, 30.5, 17)] {
        let mut s = doc();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let before = states(&s).len();
        s.execute(
            "paint.historyBrush",
            json!({"eraseToHistory": true, "block": true, "zoom": zoom, "state": 1, "smoothing": false, "points": [[20.5, y], [36.5, y]]}),
        )
        .unwrap();
        let layer = crate::active_layer_of(&s).unwrap();
        let surface = layer.surface().unwrap();
        let blue = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).filter(|&(x, y)| surface.rgba(x, y)[2] > 0.5).count();
        assert_eq!((blue, states(&s).len()), (restored, before + 1), "zoom {zoom}, row {y}");
    }
}

/// Only the Block can miss: a square Pencil tip of half a pixel still paints the pixel under the pointer.
#[test]
fn a_square_pencil_tip_below_a_pixel_still_paints_one() {
    for at in [0.05, 0.5, 0.95] {
        let mut s = doc();
        s.execute("paint.pencil", json!({"erase": true, "brush": {"square": true}, "size": 0.5, "points": [[20.0 + at, 30.0 + at]]})).unwrap();
        assert_eq!(erased(&s).len(), 1, "at {at}");
    }
}

/// A square tip is no Block: in the Eraser's Brush mode on a Bitmap document, which makes the tip aliased, a square
/// tip of half a pixel still erases the pixel under the pointer wherever in it the pointer is.
#[test]
fn a_square_brush_tip_below_a_pixel_erases_one_pixel_on_a_bitmap_document() {
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::{Document, Size};

    for at in [0.05, 0.5, 0.95] {
        let mut s = crate::session();
        s.add_document(Document::with_background("bmp", Size::new(SIDE as u32, SIDE as u32), ColorMode::Bitmap, SampleType::U8, Color::BLACK), None);
        s.execute("paint.stroke", json!({"erase": true, "brush": {"square": true}, "size": 0.5, "smoothing": false, "points": [[20.0 + at, 30.0 + at]]}))
            .unwrap();
        let layer = crate::active_layer_of(&s).unwrap();
        let surface = layer.surface().unwrap();
        let erased = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).filter(|&(x, y)| surface.rgba(x, y)[0] > 0.5).count();
        assert_eq!(erased, 1, "at {at}");
    }
}
