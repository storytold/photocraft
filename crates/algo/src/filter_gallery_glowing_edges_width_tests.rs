//! Edge Width of Glowing Edges draws lines that many pixels wide.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::artistic::{GalleryEffect, GalleryFilter};
use crate::{FilterParams, apply_tiled};

const N: i32 = 40;

/// Glowing Edges at Smoothness 1 over an `N` square of grey `v(x, y)`; the RGBA result.
fn run(v: impl Fn(i32, i32) -> f32, width: f32, tile: i32) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..N {
        for x in 0..N {
            let c = v(x, y);
            s.write_pixel(x, y, &[c, c, c, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::GlowingEdges);
    e.set("smoothness", 1.0);
    e.set("edgeWidth", width);
    let b = Rect::new(0, 0, N, N);
    apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, tile, Some(b)).read_region(b)
}

fn red(out: &[f32], x: i32, y: i32) -> f32 {
    out[((y * N + x) * 4) as usize]
}

#[test]
fn a_step_gives_a_line_edge_width_pixels_wide() {
    for width in [1, 2, 3, 4, 14] {
        let lit = 20 - width / 2..20 - width / 2 + width;
        let across = run(|x, _| if x < 20 { 0.0 } else { 1.0 }, width as f32, 256);
        let down = run(|_, y| if y < 20 { 0.0 } else { 1.0 }, width as f32, 256);
        for i in 0..N {
            let want = if lit.contains(&i) { 1.0 } else { 0.0 };
            assert_eq!(red(&across, i, 7), want, "width {width}, column {i}");
            assert_eq!(red(&down, 7, i), want, "width {width}, row {i}");
        }
        assert!(across.chunks(4).all(|p| p[3] == 1.0), "alpha changed");
    }
}

#[test]
fn brightness_holds_on_a_step_and_grows_with_width_on_a_gradient() {
    let peak = |out: &[f32]| (0..N).map(|x| red(out, x, 20)).fold(0.0, f32::max);
    let step = |width| peak(&run(|x, _| if x < 20 { 0.0 } else { 0.1 }, width, 256));
    assert!((step(2.0) - step(14.0)).abs() < 1e-5);
    let ramp = |width| red(&run(|x, _| x as f32 / 255.0, width, 256), 20, 20);
    let widths = [1.0, 2.0, 4.0, 7.0, 14.0].map(ramp);
    assert!(widths.windows(2).all(|p| p[1] > p[0] * 1.5), "{widths:?}");
}

#[test]
fn flat_areas_and_the_border_stay_black_and_tiles_have_no_seams() {
    let flat = run(|_, _| 0.7, 14.0, 16);
    assert!(flat.chunks(4).all(|p| p[..3] == [0.0; 3]));
    let checker = |x: i32, y: i32| if (x / 11 + y / 11) % 2 == 0 { 0.0 } else { 0.2 };
    for width in [1.0, 13.0, 14.0] {
        assert_eq!(run(checker, width, 16), run(checker, width, 256), "width {width}");
    }
}
