//! #30230: Filter › Render › Clouds tile along every side that is a multiple of 128 px, each side
//! by itself, as in the reference application; other sizes keep their seam.

use crate::image::Image;
use crate::{Ctx, FilterParams, kernel};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

/// Clouds (or Difference Clouds over a flat `under`) of seed `seed` on `w` × `h` bounds, rendered
/// only for `out`: the red channel, row by row.
fn render(w: i32, h: i32, out: Rect, seed: u32, under: Option<[f32; 4]>) -> Vec<f32> {
    let bounds = Rect::new(0, 0, w, h);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let params = FilterParams::Clouds { seed, difference: under.is_some(), foreground: BLACK, background: WHITE };
    let mut src = Image::new(out, 4);
    if let Some(px) = under {
        for p in src.data.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&px);
        }
    }
    kernel(&params, &src, out, &ctx).as_chunks::<4>().0.iter().map(|p| p[0]).collect()
}

fn column(w: i32, h: i32, x: i32, under: Option<[f32; 4]>) -> Vec<f32> {
    render(w, h, Rect::new(x, 0, x + 1, h), 7, under)
}

fn row(w: i32, h: i32, y: i32, under: Option<[f32; 4]>) -> Vec<f32> {
    render(w, h, Rect::new(0, y, w, y + 1), 7, under)
}

fn mean_jump(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32
}

/// The mean jump from the last column into the first, and between two neighbouring columns
/// in the middle.
fn x_jumps(w: i32, h: i32, under: Option<[f32; 4]>) -> (f32, f32) {
    let seam = mean_jump(&column(w, h, w - 1, under), &column(w, h, 0, under));
    let inside = mean_jump(&column(w, h, w / 2, under), &column(w, h, w / 2 + 1, under));
    (seam, inside)
}

/// [`x_jumps`] down the columns: from the last row into the first, and inside.
fn y_jumps(w: i32, h: i32) -> (f32, f32) {
    let seam = mean_jump(&row(w, h, h - 1, None), &row(w, h, 0, None));
    let inside = mean_jump(&row(w, h, h / 2, None), &row(w, h, h / 2 + 1, None));
    (seam, inside)
}

fn tiles((seam, inside): (f32, f32)) -> bool {
    inside > 0.0 && seam < inside * 3.0 + 0.01
}

fn seam((seam, inside): (f32, f32)) -> bool {
    seam > inside * 3.0
}

/// 384, 640, 896 and 1536 px squares tile left to right and top to bottom.
#[test]
fn clouds_tile_at_multiples_of_128() {
    for s in [384, 640, 896, 1536] {
        let x = x_jumps(s, s, None);
        assert!(tiles(x), "{s} px: right edge into the left: {x:?}");
        let y = y_jumps(s, s);
        assert!(tiles(y), "{s} px: bottom row into the top: {y:?}");
    }
}

/// Each side counts by itself: 640 × 480 tiles left to right but not top to bottom, 64 × 896
/// and 32 × 256 tile top to bottom, 384 × 256 both ways, 128 × 1024 left to right.
#[test]
fn each_side_tiles_by_itself() {
    assert!(tiles(x_jumps(640, 480, None)), "640 × 480 left to right");
    assert!(seam(y_jumps(640, 480)), "640 × 480 top to bottom keeps its seam");
    assert!(tiles(y_jumps(64, 896)), "64 × 896 top to bottom");
    assert!(tiles(y_jumps(32, 256)), "32 × 256 top to bottom");
    assert!(tiles(x_jumps(384, 256, None)), "384 × 256 left to right");
    assert!(tiles(y_jumps(384, 256)), "384 × 256 top to bottom");
    assert!(tiles(x_jumps(128, 1024, None)), "128 × 1024 left to right");
}

/// Sides that aren't a multiple of 128 px (or a power of two) keep their seam.
#[test]
fn other_sizes_keep_their_seam() {
    assert!(seam(x_jumps(300, 200, None)), "300 × 200 left to right");
    assert!(seam(y_jumps(300, 200)), "300 × 200 top to bottom");
    assert!(seam(x_jumps(100, 100, None)), "100 × 100 left to right");
    assert!(seam(y_jumps(100, 100)), "100 × 100 top to bottom");
    assert!(seam(x_jumps(257, 256, None)), "257 × 256 left to right");
}

/// Difference Clouds tile in the same places over a flat fill.
#[test]
fn difference_clouds_tile_over_a_flat_fill() {
    let grey = Some([0.3, 0.3, 0.3, 1.0]);
    assert!(tiles(x_jumps(640, 480, grey)), "640 × 480 left to right");
    assert!(seam(x_jumps(300, 200, grey)), "300 × 200 left to right");
}

/// The pattern doesn't repeat inside one document: no column of a 640 px render equals the one
/// 64..576 px further on.
#[test]
fn the_pattern_does_not_repeat_inside_the_document() {
    let cols: Vec<Vec<f32>> = (0..640).map(|x| column(640, 64, x, None)).collect();
    for d in (64..640).step_by(64) {
        for x in 0..640 - d {
            assert_ne!(cols[x], cols[x + d], "column {x} repeats {d} px further on");
        }
    }
}

/// The same seed gives the same clouds; another seed other clouds.
#[test]
fn tiling_clouds_stay_deterministic_per_seed() {
    let all = Rect::new(0, 0, 640, 480);
    assert_eq!(render(640, 480, all, 7, None), render(640, 480, all, 7, None));
    assert_ne!(render(640, 480, all, 7, None), render(640, 480, all, 8, None));
}

/// FNV-1a over a full render's red samples.
fn digest(w: i32, h: i32) -> u64 {
    let px = render(w, h, Rect::new(0, 0, w, h), 7, None);
    px.iter().fold(0xcbf2_9ce4_8422_2325u64, |a, v| (a ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3))
}

/// A seed renders the same pixels on every run and every build, so a smart filter re-renders
/// what it showed from its stored seed: digests of seed 7 at sizes whose lattice fits their
/// sides, is fitted to them, or doesn't tile. (Before #30229 these were the digests from before
/// #30230; the noise scale changed every pattern, so they were computed again on this branch.
/// 128 × 64, 256 × 1024, 640 × 480 and 32 × 256 changed once more when a side holding a single
/// coarse cell got two fitted ones, fitted cells stopped halving below 2 px, and a finer octave
/// that would wrap to one cell stopped wrapping.)
#[test]
fn clouds_render_the_same_pixels_per_seed() {
    for (w, h, want) in [
        (256, 256, 0x2d11_1c24_0f18_c72fu64),
        (512, 512, 0xcd16_bb14_d821_6bbc),
        (128, 64, 0xb812_9e6c_b94a_505f),
        (32, 256, 0x4a08_8ee0_cbef_ef24),
        (256, 1024, 0x8349_fe9a_528f_ad74),
        (512, 300, 0xb205_f81d_1968_f46c),
        (300, 200, 0x03ab_40e0_ca7e_cfd5),
        (640, 480, 0x9f92_0a09_36d2_0d9b),
    ] {
        assert_eq!(digest(w, h), want, "{w} × {h}");
    }
}
