//! #32456: Wind streaks reach measured lengths (mostly 7–27 px on white-on-black, up to ~41 px), fade evenly toward
//! the dark colour without gaps, skip roughly a third to a half of edge rows, shorten on lower contrast, and are
//! independent of image width and tile boundaries.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::image::Image;
use crate::stylize2::wind;
use crate::{Ctx, FilterParams, WindMethod, apply_in, apply_tiled};

fn wind_surface(w: u32, h: u32, x_bright: i32, bright_width: i32, fg: f32, bg: f32) -> Surface {
    let r = Rect::new(0, 0, w as i32, h as i32);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(r, &[bg, bg, bg, 1.0]);
    s.fill_rect(Rect::new(x_bright, 0, x_bright + bright_width, h as i32), &[fg, fg, fg, 1.0]);
    s
}

fn row_streak_lengths(s: &Surface, start_x: i32, bg: f32) -> Vec<usize> {
    let r = s.content_bounds();
    let w = r.width() as usize;
    let h = r.height() as usize;
    let out = apply_in(s, &FilterParams::Wind { method: WindMethod::Wind, from_right: false, seed: 7 }, r, r, None, r);
    let px = out.read_region(r);
    let mut lengths = Vec::with_capacity(h);
    for y in 0..h {
        let mut len = 0usize;
        let mut prev = f32::INFINITY;
        let mut ended = false;
        for x in start_x as usize..w {
            let v = px[(y * w + x) * 4];
            if (v - bg).abs() > 1e-5 {
                assert!(!ended, "row {y}: streak must not restart after a gap (x={x}, v={v})");
                assert!(v < prev, "row {y}: streak must move monotonically toward dark ({prev} -> {v} at x={x})");
                prev = v;
                len += 1;
            } else {
                // The first background pixel ends the streak, even when it is the first one downwind.
                ended = true;
            }
        }
        lengths.push(len);
    }
    lengths
}

#[test]
fn wind_streaks_skip_some_rows_reach_7_to_27_plus_fade_monotonically_and_scale_with_contrast() {
    let s = wind_surface(100, 120, 10, 1, 1.0, 0.0);
    let lengths = row_streak_lengths(&s, 11, 0.0);
    let active: Vec<usize> = lengths.iter().copied().filter(|&l| l > 0).collect();

    // 50 to 75 % of rows with an edge have a streak; the rest stay unchanged.
    assert!((60..=90).contains(&active.len()), "active rows out of 120: {}", active.len());

    // Most active streaks are 7..=27 px, some exceed 20 px, and none have gaps.
    let in_7_27 = active.iter().filter(|&&l| (7..=27).contains(&l)).count();
    assert!(in_7_27 * 2 > active.len(), "expected most streaks in 7..=27 px: {in_7_27}/{}", active.len());
    assert!(active.iter().any(|&l| l > 20), "expected some streaks > 20 px: {active:?}");

    // Behind a 10 px white bar, streaks can reach beyond 27 px, and the longest one reaches the full 41 px.
    let bar = wind_surface(100, 600, 10, 10, 1.0, 0.0);
    let bar_max = row_streak_lengths(&bar, 20, 0.0).into_iter().max().unwrap_or(0);
    assert_eq!(bar_max, 41, "expected the longest white bar streak to reach 41 px");

    // Lower contrast (step of 16/255 levels from 128/255) gives shorter streaks than white on black.
    let low = wind_surface(100, 120, 10, 1, 128.0 / 255.0, 112.0 / 255.0);
    let low_active: Vec<usize> = row_streak_lengths(&low, 11, 112.0 / 255.0).into_iter().filter(|&l| l > 0).collect();
    let high_mean = active.iter().sum::<usize>() as f64 / active.len() as f64;
    let low_mean = low_active.iter().sum::<usize>() as f64 / low_active.len() as f64;
    assert!(low_mean < high_mean * 0.5 && *low_active.iter().max().unwrap_or(&0) <= 12, "low contrast: mean {low_mean:.2}, max {:?}", low_active.iter().max());
}

#[test]
fn wind_streaks_do_not_depend_on_image_width_or_tile_splits() {
    let base = row_streak_lengths(&wind_surface(100, 40, 10, 1, 1.0, 0.0), 11, 0.0);
    for width in [400, 1000] {
        let wide = row_streak_lengths(&wind_surface(width, 40, 10, 1, 1.0, 0.0), 11, 0.0);
        assert_eq!(wide, base, "width {width} changed streak lengths");
    }

    let s = wind_surface(96, 32, 20, 5, 1.0, 0.0);
    let area = s.content_bounds();
    let params = FilterParams::Wind { method: WindMethod::Wind, from_right: false, seed: 7 };
    let expected: Vec<u32> = apply_in(&s, &params, area, area, None, area).read_region(area).into_iter().map(f32::to_bits).collect();
    for tile in [7, 17, 64] {
        let got: Vec<u32> = apply_tiled(&s, &params, area, area, None, tile, Some(area)).read_region(area).into_iter().map(f32::to_bits).collect();
        assert_eq!(got, expected, "tile {tile} changed pixels");
    }
}

#[test]
fn wind_near_the_coordinate_limits_does_not_overflow() {
    // The streak reach is longer than the distance from these pixels to the end of the coordinate range, so
    // upstream sources past it must be skipped instead of overflowing.
    for (from_right, x0) in [(false, i32::MIN + 32), (false, i32::MIN), (true, i32::MAX - 32), (true, i32::MAX - 1)] {
        let out = Rect::new(x0, 0, x0 + 1, 1);
        let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha: true };
        let mut src = Image::new(out, 4);
        src.data.fill(1.0);
        for seed in 0..8 {
            let res = wind(&src, out, &ctx, WindMethod::Wind, from_right, seed);
            assert_eq!(res.len(), 4);
            assert!(res.iter().all(|v| v.is_finite()), "from_right {from_right} x0 {x0} seed {seed}: {res:?}");
        }
    }
}
