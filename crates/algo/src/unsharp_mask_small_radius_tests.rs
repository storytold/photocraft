//! #32356: Unsharp Mask with a small radius against the values measured in 8 bits.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in, apply_tiled};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 60 };
const EDGE_X: i32 = 30;

fn grey_edge(turned: bool) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let place = |x: i32, y: i32| if turned { (y, x) } else { (x, y) };
    for y in AREA.y0..AREA.y1 {
        for x in AREA.x0..AREA.x1 {
            let level = if x < EDGE_X { 64 } else { 192 };
            let (u, v) = place(x, y);
            surface.write_pixel(u, v, &[level as f32 / 255.0; 3]);
        }
    }
    surface
}

fn read_row(surface: &Surface, turned: bool, xs: std::ops::Range<i32>) -> Vec<i32> {
    let place = |x: i32, y: i32| if turned { (y, x) } else { (x, y) };
    xs.map(|x| {
        let (u, v) = place(x, EDGE_X);
        (surface.pixel(u, v)[1] * 255.0).round() as i32
    })
    .collect()
}

fn sharpen_edge(amount: f32, radius: f32, turned: bool, xs: std::ops::Range<i32>) -> Vec<i32> {
    let surface = grey_edge(turned);
    let params = FilterParams::UnsharpMask { amount, radius, threshold: 0.0 };
    let out = apply_tiled(&surface, &params, AREA, AREA, None, 16, Some(AREA));
    read_row(&out, turned, xs)
}

#[test]
fn small_radius_matches_measured_edge_table_and_radius_0_1_is_unchanged() {
    let cases: [(f32, f32, std::ops::Range<i32>, &[i32]); 3] = [
        (100.0, 0.5, EDGE_X - 1..EDGE_X + 1, &[36, 219]),
        (200.0, 1.0, EDGE_X - 3..EDGE_X + 3, &[62, 44, 0, 255, 212, 194]),
        (500.0, 1.0, EDGE_X - 3..EDGE_X + 3, &[59, 14, 0, 255, 242, 197]),
    ];
    for (amount, radius, xs, want) in cases {
        for turned in [false, true] {
            let got = sharpen_edge(amount, radius, turned, xs.clone());
            let near = got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2);
            assert!(near, "amount {amount}, radius {radius}, turned {turned}: got {got:?}, want {want:?} (±2)");
        }
    }

    // Radius 0.1 at 100% leaves the 8-bit document unchanged.
    let surface = grey_edge(false);
    let out = apply_in(&surface, &FilterParams::UnsharpMask { amount: 100.0, radius: 0.1, threshold: 0.0 }, AREA, AREA, None, AREA);
    assert_eq!(out.to_interleaved(AREA), surface.to_interleaved(AREA));
}

#[test]
fn radius_two_and_above_stays_within_two_levels_of_gaussian_and_monotonic_on_edge() {
    let surface = grey_edge(false);
    // At radius >= 2, pixels change by at most 2 levels from the sampled Gaussian kernel.
    for (amount, radius, threshold) in
        [(100.0, 2.0, 0.0), (100.0, 2.0, 50.0), (200.0, 2.0, 0.0), (100.0, 2.5, 0.0), (500.0, 2.5, 0.0), (200.0, 3.0, 0.0), (500.0, 5.0, 0.0)]
    {
        let unsharp = apply_in(&surface, &FilterParams::UnsharpMask { amount, radius, threshold }, AREA, AREA, None, AREA);
        let gaussian = apply_in(&surface, &FilterParams::UnsharpMaskGaussian { amount, radius, threshold }, AREA, AREA, None, AREA);
        for (u, g) in unsharp.to_interleaved(AREA).into_iter().zip(gaussian.to_interleaved(AREA)) {
            assert!(u.abs_diff(g) <= 2, "amount {amount}, radius {radius}, threshold {threshold}: Unsharp Mask {u} vs Gaussian {g}");
        }
    }

    // A larger radius never gives a weaker result on this edge.
    let mut best = sharpen_edge(100.0, 0.1, false, EDGE_X - 4..EDGE_X + 4);
    for tenth in 2..=60 {
        let now = sharpen_edge(100.0, tenth as f32 / 10.0, false, EDGE_X - 4..EDGE_X + 4);
        let grows = now.iter().zip(&best).enumerate().all(|(i, (n, b))| if i < 4 { *n <= *b } else { *n >= *b });
        assert!(grows, "radius {:.1}: {best:?} -> {now:?}", tenth as f32 / 10.0);
        for (i, (b, n)) in best.iter_mut().zip(now).enumerate() {
            *b = if i < 4 { n.min(*b) } else { n.max(*b) };
        }
    }
}

#[test]
fn halo_covers_measured_kernel_and_tiling_matches_full_image() {
    let surface = grey_edge(false);
    for radius in [0.1, 0.25, 0.5, 0.71, 1.01, 1.51, 1.99, 2.0, 2.01, 2.5, 2.51, 3.0] {
        let reach = (crate::blur::unsharp_kernel(radius).len() / 2) as i32;
        assert!(crate::sharpen::exact::halo(radius) >= reach, "radius {radius}: halo {} < reach {reach}", crate::sharpen::exact::halo(radius));
        let params = FilterParams::UnsharpMask { amount: 200.0, radius, threshold: 0.0 };
        let full = apply_in(&surface, &params, AREA, AREA, None, AREA);
        let tiled = apply_tiled(&surface, &params, AREA, AREA, None, 16, Some(AREA));
        assert_eq!(full.to_interleaved(AREA), tiled.to_interleaved(AREA), "radius {radius} tile seam mismatch");
    }
}

#[test]
fn gaussian_variant_keeps_sampled_gaussian_pixels_for_other_sharpen_callers() {
    let surface = grey_edge(false);
    let src = crate::image::Image::read_clamped(&surface, AREA.inflate(8), AREA);
    // Sharpen, Sharpen More, Sharpen Edges, and 2x Preserve Details parameters.
    for (amount, radius, threshold) in [(60.0, 0.5, 0.0), (150.0, 0.6, 0.0), (100.0, 0.8, 6.0), (127.0, 1.2, 0.0)] {
        let params = FilterParams::UnsharpMaskGaussian { amount, radius, threshold };
        let actual = apply_in(&surface, &params, AREA, AREA, None, AREA);
        let k = crate::blur::gaussian_kernel(radius);
        let blurred = crate::blur::conv_sep(&src, AREA, &k, &k, false);
        let mut expected_data = src.crop(AREA);
        let (amt, thr) = (amount / 100.0, threshold / 255.0);
        for (o, b) in expected_data.iter_mut().zip(&blurred) {
            let d = *o - *b;
            if d.abs() + 1e-6 >= thr {
                *o += amt * d;
            }
        }
        let mut expected = surface.clone();
        expected.write_region(AREA, &expected_data);
        assert_eq!(actual.to_interleaved(AREA), expected.to_interleaved(AREA), "gaussian variant mismatch for ({amount}, {radius}, {threshold})");
    }
}
