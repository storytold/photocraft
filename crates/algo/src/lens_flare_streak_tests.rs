//! Movie Prime streaks on a black canvas at small and large image sizes (#30721).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, LensType, apply_tiled};

/// The Movie Prime flare at 100 % on a black `width` × `height` image, as RGB in 0 to 1.
fn movie(width: i32, height: i32, tile: i32) -> Vec<f32> {
    movie_at(width, height, tile, 100.0)
}

/// The Movie Prime flare at `brightness` on a black `width` × `height` image, as RGB in 0 to 1.
fn movie_at(width: i32, height: i32, tile: i32, brightness: f32) -> Vec<f32> {
    let b = Rect::new(0, 0, width, height);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(b, &[0.0; 3]);
    let params = FilterParams::LensFlare { lens: LensType::MoviePrime, brightness, center_x: 0.3, center_y: 0.3 };
    apply_tiled(&s, &params, b, b, None, tile, Some(b)).read_region(b)
}

/// The blue of the pixel at `x`, `y` in a picture `width` wide, 0 to 255.
fn blue(picture: &[f32], width: usize, x: usize, y: usize) -> f32 {
    picture.as_chunks::<3>().0[y * width + x][2] * 255.0
}

/// The strongest blue in the rows `y - 5` to `y + 5` of column `x`: the line through there, wherever it falls between rows.
fn peak(picture: &[f32], width: usize, x: usize, y: usize) -> f32 {
    (y - 5..=y + 5).map(|j| blue(picture, width, x, j)).fold(0.0, f32::max)
}

/// The blue light across a line in column `x`: the sum of the rows `y - 5` to `y + 5`.
fn light(picture: &[f32], width: usize, x: usize, y: usize) -> f32 {
    (y - 5..=y + 5).map(|j| blue(picture, width, x, j)).sum()
}

/// `large` (twice as wide as the 300 px picture it is halved to) averaged down in 2 × 2 blocks.
fn halved(large: &[f32]) -> Vec<f32> {
    let mut half = Vec::with_capacity(large.len() / 4);
    for rows in large.as_chunks::<{ 2 * 600 * 3 }>().0 {
        let (top, bottom) = rows.split_at(600 * 3);
        for (a, b) in top.as_chunks::<6>().0.iter().zip(bottom.as_chunks::<6>().0) {
            for c in 0..3 {
                half.push((a[c] + a[c + 3] + b[c] + b[c + 3]) * 0.25);
            }
        }
    }
    half
}

fn steps_are_below(values: &[f32], limit: f32) -> bool {
    values.windows(2).all(|p| (p[1] - p[0]).abs() < limit)
}

#[test]
fn the_light_across_each_streak_is_the_same_on_an_image_twice_as_large() {
    let small = movie(300, 200, 300);
    let half = halved(&movie(600, 400, 600));
    // The horizontal streaks, the far diagonal and both sides of the main diagonal.
    for (x, y) in [(250, 60), (200, 140), (240, 174), (60, 30), (120, 90), (130, 100), (160, 130)] {
        let (a, b) = (light(&small, 300, x, y), light(&half, 300, x, y));
        assert!(a > 20.0 && (a - b).abs() < 0.1 * a, "at {x},{y}: {a} and {b}");
    }
}

#[test]
fn the_two_horizontal_streaks_and_the_far_diagonal_are_clear_and_blue() {
    let out = movie(300, 200, 300);
    assert!(out == movie(300, 200, 37));
    let row = |y: usize, xs: std::ops::Range<usize>| xs.map(|x| peak(&out, 300, x, y)).collect::<Vec<_>>();
    // The two horizontal streaks and the far diagonal.
    for (name, values) in [
        ("first horizontal", row(60, 150..285)),
        ("second horizontal", row(140, 212..250)),
        ("far diagonal", (215..240).map(|x| peak(&out, 300, x, x - 66)).collect()),
    ] {
        assert!(steps_are_below(&values, 3.0) && values.iter().all(|v| *v > 8.0), "{name}: {values:?}");
    }
}

#[test]
fn the_main_diagonal_has_no_gaps_or_bright_fragments_on_either_side_of_the_core() {
    let out = movie(300, 200, 300);
    // On either side of the core, and the outer part where bright rays used to double up the line.
    for xs in [42..70, 111..139, 140..168] {
        let blues: Vec<f32> = xs.map(|x| peak(&out, 300, x, x - 30)).collect();
        assert!(blues.iter().all(|v| (15.0..120.0).contains(v)), "{blues:?}");
        assert!(steps_are_below(&blues, 5.0), "{blues:?}");
    }
}

#[test]
fn a_large_image_keeps_the_measured_streaks_and_rays() {
    use crate::lens_flare_data::MOVIE_PRIME;
    let (w, h) = (1024usize, 768usize);
    let unit = w as f32 / 800.0;
    // The horizontal streak through the flare centre at 100 %, in a column the other elements do not reach.
    let out = movie(1024, 768, 1024);
    let level = MOVIE_PRIME.iter().find(|l| l.brightness == 100.0).unwrap();
    let s = &level.streaks[0];
    let (x, y) = (700, (0.3 * h as f32) as usize);
    let table_peak = s.rgb[2] * 255.0;
    let got_peak = peak(&out, w, x, y);
    assert!((got_peak - table_peak).abs() < 0.03 * table_peak, "peak {got_peak} of {table_peak}");
    // A Gaussian across with the measured width carries its peak times the width times the root of pi.
    let table_light = table_peak * s.width * unit * std::f32::consts::PI.sqrt();
    let got_light = (y - 8..=y + 8).map(|j| blue(&out, w, x, j)).sum::<f32>();
    assert!((got_light - table_light).abs() < 0.04 * table_light, "light {got_light} of {table_light}");
    // The bright ray beside the main diagonal is still drawn (it is a measured part of the flare here).
    let ray = level.rays.iter().find(|r| r.angle == 43.81).unwrap();
    let (sin, cos) = ray.angle.to_radians().sin_cos();
    let r = (ray.r0 + ray.r1) / 2.0 * unit;
    let (rx, ry) = ((0.3 * w as f32 + r * cos) as usize, (0.3 * h as f32 + r * sin) as usize);
    let best = (ry - 2..=ry + 2).flat_map(|j| (rx - 2..=rx + 2).map(move |i| (i, j))).map(|(i, j)| blue(&out, w, i, j)).fold(0.0, f32::max);
    assert!(best > 0.8 * ray.rgb[2] * 255.0, "ray {best}");
}

#[test]
fn no_ray_pixel_stands_out_beside_the_main_diagonal_at_600_by_400() {
    // Where the rays leave the area of the streak they are left out in, each lights its pixels gradually: no pixel beside
    // the diagonal is far brighter than the one next to it (a ray pixel at full strength next to a left-out one stepped by
    // more than 140 levels).
    let (w, h) = (600usize, 400usize);
    let out = movie(600, 400, 600);
    let mut worst = (0.0f32, 0, 0);
    for y in 4..h / 2 {
        for x in w / 6..w / 2 {
            if (x as i32 - y as i32 - w as i32 / 10).abs() > 26 {
                continue;
            }
            let a = blue(&out, w, x, y);
            let step = (a - blue(&out, w, x + 1, y)).abs().max((a - blue(&out, w, x, y + 1)).abs());
            if step > worst.0 {
                worst = (step, x, y);
            }
        }
    }
    assert!(worst.0 < 100.0, "step of {} at {},{}", worst.0, worst.1, worst.2);
}
