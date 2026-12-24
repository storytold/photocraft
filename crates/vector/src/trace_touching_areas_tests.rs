use super::*;

/// Traces a 30 x 30 mask that is selected where `selected` says so.
fn trace(selected: impl Fn(i32, i32) -> bool) -> Path {
    let mut values = Vec::new();
    for y in 0..30 {
        for x in 0..30 {
            values.push(if selected(x, y) { 1.0 } else { 0.0 });
        }
    }
    trace_mask(&values, Rect::new(0, 0, 30, 30), 0.0, 2.0)
}

fn subpaths(selected: impl Fn(i32, i32) -> bool) -> usize {
    trace(selected).subpaths.len()
}

fn square(x: i32, y: i32, left: i32, top: i32) -> bool {
    (left..left + 10).contains(&x) && (top..top + 10).contains(&y)
}

#[test]
fn areas_touching_at_a_corner_are_separate_subpaths() {
    assert_eq!(subpaths(|x, y| square(x, y, 5, 5) || square(x, y, 15, 15)), 2);
    assert_eq!(subpaths(|x, y| square(x, y, 5, 15) || square(x, y, 15, 5)), 2);
}

#[test]
fn the_path_around_touching_areas_covers_both() {
    for (left_top, right_top) in [(5, 15), (15, 5)] {
        let selected = |x: i32, y: i32| square(x, y, 5, left_top) || square(x, y, 15, right_top);
        let covered = crate::path_coverage(&trace(selected), Rect::new(0, 0, 30, 30));
        for y in 0..30 {
            for x in 0..30 {
                // Pixels near an outline depend on the curve fit, so only the others count.
                let near = (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (x + dx, y + dy))).filter(|&(x, y)| selected(x, y)).count();
                let value = covered[(y * 30 + x) as usize];
                assert!(near != 25 || value > 0.99, "({x}, {y}) is selected: {value}");
                assert!(near != 0 || value < 0.01, "({x}, {y}) is not selected: {value}");
            }
        }
    }
}

#[test]
fn areas_sharing_an_edge_stay_one_subpath() {
    assert_eq!(subpaths(|x, y| square(x, y, 5, 5) || square(x, y, 15, 14)), 1);
}

#[test]
fn holes_touching_at_a_corner_stay_two_subpaths() {
    // The outline of one area and its two holes, on either diagonal.
    let area = |x: i32, y: i32| (2..28).contains(&x) && (2..28).contains(&y);
    assert_eq!(subpaths(|x, y| area(x, y) && !square(x, y, 5, 5) && !square(x, y, 15, 15)), 3);
    assert_eq!(subpaths(|x, y| area(x, y) && !square(x, y, 5, 15) && !square(x, y, 15, 5)), 3);
}
