//! #17666: a Block-mode Eraser segment erases the whole square swept from the start square to the
//! end square (the convex hull of the two), with straight edges and no partly transparent pixels,
//! whatever the segment's length and direction.

use serde_json::json;

use crate::Session;

fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 400, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s
}

/// Erases along `pts`, given as the document pixels the pointer is over. The Block tool snaps each
/// point to the grid of its 16 px square (`grid_center`: the pointer pixel's far corner) before it
/// sends the stroke, so pixel (100, 100) arrives as (101, 101).
fn block(s: &mut Session, pts: &[[i32; 2]]) {
    let pts: Vec<[i32; 2]> = pts.iter().map(|p| [p[0] + 1, p[1] + 1]).collect();
    s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": 1, "points": pts})).unwrap();
}

/// Alpha of every pixel of the active layer.
fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    crate::active_layer_of(s).unwrap().surface().unwrap().rgba(x, y)[3]
}

/// The erased pixels of row `y` as `(first, last)`, and how many pixels in all are erased or partly so.
fn row(s: &Session, y: i32) -> Option<(i32, i32)> {
    let xs: Vec<i32> = (0..500).filter(|&x| alpha(s, x, y) < 1.0).collect();
    xs.first().zip(xs.last()).map(|(a, b)| (*a, *b))
}

fn erased(s: &Session) -> (usize, usize) {
    let mut n = (0, 0);
    for y in 0..400 {
        for x in 0..500 {
            let a = alpha(s, x, y);
            if a < 1.0 {
                n.0 += 1;
            }
            if a > 0.0 && a < 1.0 {
                n.1 += 1;
            }
        }
    }
    n
}

#[test]
fn a_diagonal_segment_erases_the_swept_square_to_its_end() {
    let mut s = doc();
    block(&mut s, &[[100, 100]]);
    block(&mut s, &[[100, 100], [300, 200]]);
    let (count, partial) = erased(&s);
    assert_eq!(partial, 0, "no partly transparent pixels");
    // The convex hull of the squares 93..109 and 293..309: wider than the one-pixel-short band.
    assert_eq!(count, 4956);
    assert_eq!(row(&s, 150), Some((176, 222)));
    assert_eq!(row(&s, 200), Some((276, 308)));
    assert_eq!(row(&s, 208), Some((292, 308)));
}

#[test]
fn every_segment_ends_with_the_full_square() {
    for end in [[137, 100], [101, 113], [263, 171], [100, 59], [59, 41], [123, 123]] {
        let mut s = doc();
        block(&mut s, &[[200, 200], end]);
        for (dx, dy) in [(-8, -8), (7, -8), (-8, 7), (7, 7)] {
            assert_eq!(alpha(&s, end[0] + dx + 1, end[1] + dy + 1), 0.0, "end {end:?}: corner ({dx},{dy}) of the end square");
        }
    }
}

#[test]
fn axis_aligned_bands_stay_sixteen_wide() {
    let mut s = doc();
    block(&mut s, &[[100, 300]]);
    block(&mut s, &[[100, 300], [400, 300]]);
    block(&mut s, &[[400, 300], [400, 350]]);
    assert_eq!(row(&s, 300), Some((93, 408)));
    assert_eq!(erased(&s).1, 0);
}

/// Erases along `pts` exactly as given, with no pointer snapping by the caller.
fn block_raw(s: &mut Session, pts: &[[f64; 2]]) {
    s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": 1, "points": pts})).unwrap();
}

#[test]
fn a_fractional_end_point_still_erases_its_full_square() {
    let mut s = doc();
    block_raw(&mut s, &[[100.0, 100.2], [103.2, 102.6]]);
    // The point snaps to the square centred (103, 103): x and y 95..=110, every corner and row.
    for (x, y) in [(95, 95), (110, 95), (95, 110), (110, 110), (103, 110), (110, 103)] {
        assert_eq!(alpha(&s, x, y), 0.0, "({x}, {y}) of the end square");
    }
    assert_eq!(erased(&s).1, 0, "no partly transparent pixels");
}

#[test]
fn the_vertical_leg_of_an_l_stays_sixteen_wide() {
    let mut s = doc();
    block(&mut s, &[[100, 300]]);
    block(&mut s, &[[100, 300], [400, 300]]);
    block(&mut s, &[[400, 300], [400, 350]]);
    for y in [310, 330, 345] {
        assert_eq!(row(&s, y), Some((393, 408)), "row {y}");
    }
    assert_eq!(erased(&s).1, 0);
}
