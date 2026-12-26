//! #29796: with Level-based heights an RGB cell rises by the plain average of its three channels.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams, apply_in};

const SIDE: i32 = 128;
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: SIDE, y1: SIDE };
/// Off the centre in both directions, by different amounts.
const CELL: Rect = Rect { x0: 96, y0: 16, x1: 112, y1: 32 };

/// `cell` in the colour `ink` on `ground`, extruded; every pixel's samples.
fn extruded(kind: ExtrudeType, mode: ColorMode, ground: &[f32], ink: &[f32], cell: Rect) -> Vec<Vec<f32>> {
    let format = PixelFormat::new(mode, SampleType::U8, false);
    let mut s = Surface::new(format);
    s.fill_rect(CANVAS, ground);
    s.fill_rect(cell, ink);
    let params = FilterParams::Extrude { kind, size: 16.0, depth: 60.0, level_based: true, solid_front: false, mask_incomplete: false, seed: 0 };
    let out = apply_in(&s, &params, CANVAS, CANVAS, None, CANVAS).read_region(CANVAS);
    out.chunks(format.channels()).map(<[f32]>::to_vec).collect()
}

fn channel(c: usize) -> [f32; 3] {
    std::array::from_fn(|i| if i == c { 1.0 } else { 0.0 })
}

/// The same height puts the same pixels in the same places: only the channel differs.
#[test]
fn pure_red_green_and_blue_rise_equally() {
    for kind in [ExtrudeType::Blocks, ExtrudeType::Pyramids] {
        let red = extruded(kind, ColorMode::Rgb, &[0.0; 3], &channel(0), CELL);
        assert!(red.iter().any(|p| p[0] > 0.0 && p[0] < 1.0), "{kind:?}: the cell shows sides");
        for c in [1, 2] {
            let mut other = extruded(kind, ColorMode::Rgb, &[0.0; 3], &channel(c), CELL);
            other.iter_mut().for_each(|p| p.swap(0, c));
            assert_eq!(red, other, "{kind:?}, channel {c} against red");
        }
    }
}

/// The pairs of the issue: the same sum of channels, mirrored across the diagonal of a square image.
#[test]
fn mirrored_cells_with_the_same_sum_rise_equally() {
    let mirrored = Rect::new(CELL.y0, CELL.x0, CELL.y1, CELL.x1);
    let reddish = extruded(ExtrudeType::Blocks, ColorMode::Rgb, &[0.0; 3], &[0.94, 0.06, 0.5], CELL);
    let greenish = extruded(ExtrudeType::Blocks, ColorMode::Rgb, &[0.0; 3], &[0.94, 0.06, 0.5].map(|v: f32| 1.0 - v), mirrored);
    // Where a front face is: the cell's own colour. The sides differ, since the light comes from one corner.
    let front =
        |out: &[Vec<f32>], red: f32| -> Vec<usize> { (0..out.len()).filter(|i| (out[*i][0] - red).abs() < 0.01 && (out[*i][2] - 0.5).abs() < 0.01).collect() };
    let side = SIDE as usize;
    let mut turned: Vec<usize> = front(&greenish, 0.06).into_iter().map(|i| i % side * side + i / side).collect();
    turned.sort_unstable();
    assert_eq!(front(&reddish, 0.94), turned);
}

/// Not measured: CMYK cells keep a height that follows their luminance.
#[test]
fn cmyk_cells_keep_their_height() {
    let paper = [1.0, 1.0, 1.0, 1.0];
    let moved = |ink: [f32; 4]| extruded(ExtrudeType::Blocks, ColorMode::Cmyk, &paper, &ink, CELL).iter().filter(|p| p[3] < 0.99).count();
    assert_ne!(moved([0.0, 0.0, 1.0, 0.0]), moved([1.0, 1.0, 0.0, 0.0]), "yellow and blue ink");
}
