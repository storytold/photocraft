//! Dust & Scratches through a soft-edged selection.

use super::*;
use photocraft_color::PixelFormat;

#[test]
fn any_selection_coverage_cleans_the_pixel_whole() {
    let bounds = Rect::new(0, 0, 24, 11);
    let light = 200.0 / 255.0;
    let mut source = Surface::new(PixelFormat::RGBA8);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    // Coverage along x: none, a rising soft edge, full, a falling soft edge, none.
    let coverage = |x: i32| match x {
        4..8 => (x - 3) as f32 * 0.2,
        8..16 => 1.0,
        16..20 => (20 - x) as f32 * 0.2,
        _ => 0.0,
    };
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            let v = if y == 5 { light } else { 0.0 };
            source.write_pixel(x, y, &[v, v, v, 1.0]);
            selection.write_pixel(x, y, &[coverage(x)]);
        }
    }
    let params = FilterParams::DustAndScratches { radius: 1.0, threshold: 0.0 };
    let out = apply(&source, &params, bounds, bounds, Some(&selection));
    for x in bounds.x0..bounds.x1 {
        let expected = if (4..20).contains(&x) { 0.0 } else { light };
        let got = out.pixel(x, 5)[0];
        assert!((got - expected).abs() < 1e-6, "x {x}: {got}");
    }
    // The same median without a threshold still mixes by the coverage.
    let median = apply(&source, &FilterParams::Median { radius: 1.0 }, bounds, bounds, Some(&selection));
    for x in bounds.x0..bounds.x1 {
        let got = median.pixel(x, 5)[0];
        assert!((got - light * (1.0 - coverage(x))).abs() < 1.0 / 255.0, "median x {x}: {got}");
    }
}
