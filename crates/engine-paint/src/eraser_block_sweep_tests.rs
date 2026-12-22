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

/// Erases along `pts`, given as the document pixels the pointer is over. The square is anchored on the
/// pointer (#17667): pointer pixel 100 erases 93..=108.
fn block(s: &mut Session, pts: &[[i32; 2]]) {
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

/// How many pixels the squares `block_square` gives at one-pixel steps along `path`, and at its end, cover in all:
/// worked out from the geometry alone, without the erase code.
fn swept_pixels(path: &[[f64; 2]]) -> usize {
    let mut cells = std::collections::HashSet::new();
    let mut stamp = |x: f64, y: f64| {
        let [x0, y0, x1, y1] = photocraft_paint::block_square(x, y, 16.0);
        for cy in y0 as i32..y1 as i32 {
            cells.extend((x0 as i32..x1 as i32).map(|cx| (cx, cy)));
        }
    };
    for pair in path.windows(2) {
        let (dx, dy) = (pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]);
        let steps = dx.hypot(dy).floor() as u32;
        for i in 0..=steps {
            let f = f64::from(i) / dx.hypot(dy);
            stamp(pair[0][0] + dx * f, pair[0][1] + dy * f);
        }
        stamp(pair[1][0], pair[1][1]);
    }
    cells.len()
}

#[test]
fn a_diagonal_segment_erases_the_swept_square_to_its_end() {
    let mut s = doc();
    block(&mut s, &[[100, 100]]);
    block(&mut s, &[[100, 100], [300, 200]]);
    let (count, partial) = erased(&s);
    assert_eq!(partial, 0, "no partly transparent pixels");
    // The convex hull of the squares 93..109 and 293..309: wider than the one-pixel-short band.
    assert_eq!(count, swept_pixels(&[[100.0, 100.0], [300.0, 200.0]]), "the union of the squares at one-pixel steps along the segment");
    assert_eq!(row(&s, 150), Some((176, 222)));
    assert_eq!(row(&s, 200), Some((276, 308)));
    assert_eq!(row(&s, 208), Some((292, 308)));
}

#[test]
fn every_segment_ends_with_the_full_square() {
    for end in [[137, 100], [101, 113], [263, 171], [100, 59], [59, 41], [123, 123]] {
        let mut s = doc();
        block(&mut s, &[[200, 200], end]);
        for (dx, dy) in [(-7, -7), (8, -7), (-7, 8), (8, 8)] {
            assert_eq!(alpha(&s, end[0] + dx, end[1] + dy), 0.0, "end {end:?}: corner ({dx},{dy}) of the end square");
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

/// The issue's measured L: click 100,300, Shift+click 400,300, Shift+click 400,500 erases 8256 px.
#[test]
fn the_measured_l_erases_its_two_bands_and_nothing_else() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 600, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    block(&mut s, &[[100, 300]]);
    block(&mut s, &[[100, 300], [400, 300]]);
    block(&mut s, &[[400, 300], [400, 500]]);
    let alphas: Vec<f32> = (0..600).flat_map(|y| (0..500).map(move |x| (x, y))).map(|(x, y)| alpha(&s, x, y)).collect();
    assert_eq!(alphas.iter().filter(|&&a| a < 1.0).count(), 8256);
    assert!(alphas.iter().all(|&a| a == 0.0 || a == 1.0), "no partly transparent pixels");
    for y in [400, 508] {
        assert_eq!(alpha(&s, 393, y), 0.0, "row {y}: the vertical band's left edge");
        assert_eq!(alpha(&s, 408, y), 0.0, "row {y}: the vertical band's right edge");
        assert_eq!(alpha(&s, 392, y), 1.0, "row {y}: left of the band");
        assert_eq!(alpha(&s, 409, y), 1.0, "row {y}: right of the band");
    }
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

/// The rows that hold an erased pixel, first to last.
fn erased_rows(s: &Session) -> Vec<i32> {
    (0..400).filter(|&y| row(s, y).is_some()).collect()
}

/// Erased pixels inside the spans of their rows that are not erased: gaps in a band.
fn gaps(s: &Session) -> usize {
    (0..400).filter_map(|y| row(s, y).map(|(a, b)| (a..=b).filter(|&x| alpha(s, x, y) > 0.0).count())).sum()
}

#[test]
fn a_horizontal_band_is_one_square_tall_and_has_no_gaps() {
    let mut s = doc();
    block(&mut s, &[[100, 300]]);
    block(&mut s, &[[100, 300], [400, 300]]);
    let rows = erased_rows(&s);
    assert_eq!(rows.len(), 16, "the band is one square tall: {rows:?}");
    assert!(rows.windows(2).all(|pair| pair[1] == pair[0] + 1), "the rows are consecutive");
    for y in rows {
        assert_eq!(row(&s, y), Some((93, 408)), "row {y} spans the band");
    }
    assert_eq!(gaps(&s), 0, "every pixel between a row's ends is erased");
}

#[test]
fn a_vertical_band_is_one_square_wide_and_has_no_gaps() {
    let mut s = doc();
    block(&mut s, &[[300, 50]]);
    block(&mut s, &[[300, 50], [300, 350]]);
    let rows = erased_rows(&s);
    assert!(rows.windows(2).all(|pair| pair[1] == pair[0] + 1), "no row is skipped");
    assert_eq!(rows.len(), 300 + 16, "the band runs from the first square to the last");
    for y in rows {
        let (first, last) = row(&s, y).unwrap();
        assert_eq!(last - first + 1, 16, "row {y} is one square wide");
    }
    assert_eq!(gaps(&s), 0);
}

/// Far zoomed out, the Block square is more than 100 px: its segment still ends on the full square.
#[test]
fn a_zoomed_out_square_over_a_hundred_pixels_still_ends_on_its_full_square() {
    let zoom = 0.08;
    let size = crate::brush_cmds::block_size(zoom, 1.0);
    assert!(size > 100.0, "the square is the case under test: {size}");
    for end in [[701.0, 523.0], [655.0, 640.0], [300.0, 777.0]] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 1400, "height": 1000, "background": "transparent"})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": zoom, "points": [[300.0, 300.0], end]})).unwrap();
        let [x0, y0, x1, y1] = photocraft_paint::block_square(end[0], end[1], size);
        for (x, y) in [(x0, y0), (x1 - 1.0, y0), (x0, y1 - 1.0), (x1 - 1.0, y1 - 1.0)] {
            assert_eq!(alpha(&s, x as i32, y as i32), 0.0, "end {end:?}: corner ({x},{y}) of the end square");
        }
    }
}

/// The pixels the squares of `size` cover at every `step` along the segment from `a` to `b`, worked out from the
/// geometry alone.
fn swept_cells(a: [f64; 2], b: [f64; 2], size: f32, step: f64) -> std::collections::HashSet<(i32, i32)> {
    let mut cells = std::collections::HashSet::new();
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let n = (dx.hypot(dy) / step).ceil() as u32;
    for i in 0..=n {
        let f = f64::from(i) / f64::from(n.max(1));
        let [x0, y0, x1, y1] = photocraft_paint::block_square(a[0] + dx * f, a[1] + dy * f, size);
        for cy in y0 as i32..y1 as i32 {
            cells.extend((x0 as i32..x1 as i32).map(|cx| (cx, cy)));
        }
    }
    cells
}

/// Zoomed far in, the Block square is only a few pixels: a sweep of it must keep every pixel a finer walk covers,
/// not only the ones a one-pixel walk does.
#[test]
fn a_small_square_at_high_zoom_covers_what_a_fine_walk_covers() {
    let zoom = 8.0;
    let size = crate::brush_cmds::block_size(zoom, 1.0);
    assert!(size <= 2.0, "the square is the case under test: {size}");
    let mut s = doc();
    s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": zoom, "points": [[100, 100], [110, 105]]})).unwrap();
    let want = swept_cells([100.0, 100.0], [110.0, 105.0], size, 0.05);
    let got: std::collections::HashSet<(i32, i32)> = (0..400).flat_map(|y| (0..500).map(move |x| (x, y))).filter(|&(x, y)| alpha(&s, x, y) < 1.0).collect();
    let missing: Vec<_> = want.difference(&got).collect();
    assert!(missing.is_empty(), "zoom {zoom}: pixels a finer walk erases are left: {missing:?}");
    assert!(alpha(&s, 101, 99) < 1.0, "zoom {zoom}: the pixel the first half-pixel dab covers is erased");
}

/// #21054: the 47 px square of 33.33 % zoom has a measured place of its own. A scaled display reaches the same edge at
/// another zoom, where the square stays 7/16 of its edge before the pointer and 9/16 after it.
#[test]
fn a_47_pixel_square_at_another_zoom_keeps_the_ordinary_place() {
    let measured = f64::from(photocraft_paint::BLOCK_EDGE_AT_ONE_THIRD);
    for edge in [47.0, measured] {
        let mut s = doc();
        s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": 16.0 / edge, "displayScale": 1.5, "points": [[100, 100]]})).unwrap();
        assert_eq!(row(&s, 100), Some((79, 125)), "edge {edge}");
    }
    // A plain square tip of 47 pixels is no measured case either.
    assert_eq!(photocraft_paint::block_square(100.0, 100.0, 47.0), [79.0, 79.0, 126.0, 126.0]);
    let mut s = doc();
    s.execute("paint.pencil", json!({"erase": true, "block": true, "zoom": 1.0 / 3.0, "points": [[100, 100]]})).unwrap();
    assert_eq!(row(&s, 100), Some((78, 124)), "33.33 % zoom");
}
