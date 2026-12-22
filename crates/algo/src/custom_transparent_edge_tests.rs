//! Filter › Other: Custom next to fully transparent pixels (#27887).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 20, y1: 10 };

/// `px` in `shape`, nothing elsewhere, filtered with `weights` (cell index, weight).
fn filtered(mode: ColorMode, depth: SampleType, shape: Rect, px: &[f32], weights: &[(usize, f32)]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, depth, true));
    s.fill_rect(shape, px);
    let mut kernel = vec![0.0; 25];
    for &(i, w) in weights {
        kernel[i] = w;
    }
    apply_in(&s, &FilterParams::Custom { kernel, scale: 1.0, offset: 0.0 }, CANVAS, CANVAS, None, CANVAS)
}

#[test]
fn empty_neighbours_do_not_darken_the_edge() {
    let grey = 200.0 / 255.0;
    let px = [grey, grey, grey, 1.0];
    // Only a 1 right of the centre, then only a 1 left of it.
    for (shape, cell, edge, empty) in [(Rect::new(0, 0, 10, 10), 13, 9, 10), (Rect::new(10, 0, 20, 10), 11, 10, 9)] {
        let out = filtered(ColorMode::Rgb, SampleType::U8, shape, &px, &[(cell, 1.0)]);
        let got = out.pixel(edge, 5);
        assert!((got[0] - grey).abs() < 1e-4 && got[3] == 1.0, "{got:?}");
        assert_eq!(out.pixel(empty, 5)[3], 0.0);
    }
}

#[test]
fn a_flat_shape_matches_a_full_layer_in_every_model_and_depth() {
    let shape = Rect::new(5, 3, 15, 7);
    // Weights sum to 1, with negative ones on all four sides.
    let weights = [(12, 5.0), (7, -1.0), (11, -1.0), (13, -1.0), (17, -1.0)];
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let channels = PixelFormat::new(mode, depth, true).channels();
            let mut px = vec![0.6; channels];
            px[channels - 1] = 1.0;
            let part = filtered(mode, depth, shape, &px, &weights);
            let full = filtered(mode, depth, CANVAS, &px, &weights);
            for y in shape.y0..shape.y1 {
                for x in shape.x0..shape.x1 {
                    assert_eq!(part.pixel(x, y), full.pixel(x, y), "{mode:?} {depth:?} at {x},{y}");
                }
            }
            assert_eq!(part.pixel(4, 5)[channels - 1], 0.0);
        }
    }
}
