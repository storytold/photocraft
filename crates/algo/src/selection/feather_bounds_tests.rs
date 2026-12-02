use photocraft_geom::Rect;

use crate::selection::{SelectionMode, combine, ellipse_surface, feather, feather_reach, mask_from_surface};

#[test]
fn elliptical_feather_keeps_the_measured_bounds_row_and_area() {
    let canvas = Rect::new(0, 0, 400, 350);
    let ellipse = Rect::new(100, 100, 300, 250);
    let original = ellipse_surface(ellipse, canvas, true);
    let full_mask = mask_from_surface(Some(&original), canvas);
    let exact_area = 23561.9;
    let expected_row = [1_i32, 3, 6, 10, 16, 24, 34, 46, 60, 77, 94, 113, 133];

    for (radius, expected) in [
        (2.0, [95_i32, 95, 305, 255]),
        (5.0, [88, 88, 312, 262]),
        (10.0, [76, 75, 324, 275]),
        (20.0, [52, 51, 348, 299]),
    ] {
        let feathered = feather(&full_mask, canvas.width() as usize, canvas.height() as usize, radius);
        let selection = combine(None, &feathered, canvas, SelectionMode::Replace);
        let Some(selection) = selection else { panic!("radius {radius} lost the selection") };
        let bounds = selection.content_bounds();
        let got = [bounds.x0, bounds.y0, bounds.x1, bounds.y1];
        assert!(got.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1), "radius {radius}: {got:?}, expected {expected:?}");
        let stored = mask_from_surface(Some(&selection), canvas);
        let area: f64 = stored.iter().map(|v| f64::from(*v)).sum();
        assert!((area - exact_area).abs() <= 0.001 * exact_area, "radius {radius} area: {area}");

        if radius == 5.0 {
            for (x, expected) in (88..).zip(expected_row) {
                let actual = (selection.sample_channel(x, 175, 0) * 255.0).round() as i32;
                assert!(actual.abs_diff(expected) <= 5, "x {x}: {actual}, expected {expected}");
            }
        }

        // The marquee blurs just its padded shape window. It must store the same selection as
        // feathering the completed ellipse in a larger window.
        let margin = i32::try_from(feather_reach(radius)).unwrap_or(i32::MAX).saturating_add(1);
        let window = ellipse.inflate(margin).intersect(&canvas);
        let mask = mask_from_surface(Some(&original), window);
        let feathered = feather(&mask, window.width() as usize, window.height() as usize, radius);
        let local = combine(None, &feathered, window, SelectionMode::Replace);
        assert_eq!(mask_from_surface(local.as_ref(), canvas), stored, "radius {radius}: the working window changed coverage");
    }
}

#[test]
fn the_fringe_guard_keeps_existing_faint_input_coverage() {
    let mut mask = vec![0.0; 17 * 17];
    let center = 8 * 17 + 8;
    mask[center] = 1.0 / 255.0;
    let result = feather(&mask, 17, 17, 2.0);
    assert!(result[center] > 0.0);
    assert_eq!(result[center + 1], 0.0);
}
