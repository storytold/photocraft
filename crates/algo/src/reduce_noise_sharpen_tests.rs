//! #31741: Sharpen Details in Reduce Noise is gentle at the default and strong at 100 %, as measured in the reference
//! application.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply, apply_tiled};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 240, y1: 160 };
/// The first light column beside the dark part, and the flat gray part.
const EDGE: i32 = 80;
const GRAY: Rect = Rect { x0: 170, y0: 10, x1: 230, y1: 150 };

fn filter(sharpen_details: f32) -> FilterParams {
    FilterParams::ReduceNoise {
        strength: 0.0,
        preserve_details: 0.0,
        reduce_color_noise: 0.0,
        sharpen_details,
        remove_jpeg_artifact: false,
        channels: Default::default(),
    }
}

fn defaults(sharpen_details: f32) -> FilterParams {
    FilterParams::ReduceNoise {
        strength: 6.0,
        preserve_details: 60.0,
        reduce_color_noise: 45.0,
        sharpen_details,
        remove_jpeg_artifact: false,
        channels: Default::default(),
    }
}

/// The measured picture: dark (30) beside light (220) beside gray, with 10 % Gaussian noise in each channel.
fn picture() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let mut seed = 7u64;
    let mut uniform = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as f32 + 0.5) / 2f32.powi(31)
    };
    for y in AREA.y0..AREA.y1 {
        for x in AREA.x0..AREA.x1 {
            let level = if x < EDGE {
                30.0
            } else if x < 160 {
                220.0
            } else {
                128.0
            };
            let px = [0; 3].map(|_| {
                let noise = (-2.0 * uniform().ln()).sqrt() * (std::f32::consts::TAU * uniform()).cos();
                ((level + 25.5 * noise) / 255.0).clamp(0.0, 1.0)
            });
            s.write_pixel(x, y, &px);
        }
    }
    s
}

/// The brightness of the pixels in `area`, 0 to 255.
fn brightness(s: &Surface, area: Rect) -> Vec<f32> {
    s.read_region(area).as_chunks::<3>().0.iter().map(|px| (0.299 * px[0] + 0.587 * px[1] + 0.114 * px[2]) * 255.0).collect()
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

/// The standard deviation of the brightness in the gray part.
fn noise(s: &Surface) -> f32 {
    let v = brightness(s, GRAY);
    let middle = mean(&v);
    mean(&v.iter().map(|v| (v - middle).powi(2)).collect::<Vec<_>>()).sqrt()
}

/// The mean brightness of the column `x`.
fn column(s: &Surface, x: i32) -> f32 {
    mean(&brightness(s, Rect::new(x, 10, x + 1, 150)))
}

fn run(s: &Surface, params: &FilterParams) -> Surface {
    apply(s, params, AREA, AREA, None)
}

/// The mean difference between two sets of samples, in levels of 255.
fn change(before: &[f32], after: &[f32]) -> f32 {
    mean(&before.iter().zip(after).map(|(a, b)| (a - b).abs() * 255.0).collect::<Vec<_>>())
}

#[test]
fn the_full_setting_amplifies_the_noise_as_measured() {
    let before = picture();
    assert!((noise(&before) - 17.5).abs() < 1.0, "the measured picture has 17.5: {}", noise(&before));
    let after = run(&before, &filter(100.0));
    assert!((noise(&after) - 98.7).abs() < 5.0, "{}, not 98.7", noise(&after));
    let change = change(&before.read_region(AREA), &after.read_region(AREA));
    assert!((change - 69.11).abs() < 10.0, "the image changes by {change} levels, not 69.11");
}

/// What the default 25 % adds to the other defaults: a little noise and a light halo.
#[test]
fn the_default_adds_little_noise_and_a_light_halo() {
    let before = picture();
    let (plain, sharp) = (run(&before, &defaults(0.0)), run(&before, &defaults(25.0)));
    let noisier = noise(&sharp) / noise(&plain);
    assert!((noisier - 1.15).abs() < 0.05, "the noise grows {noisier} times, not 1.15");
    let (dark, light) = (column(&plain, EDGE - 1) - column(&sharp, EDGE - 1), column(&sharp, EDGE) - column(&plain, EDGE));
    assert!((dark - 6.0).abs() < 2.0 && (light - 7.0).abs() < 2.5, "the edge moves by {dark} and {light}, not 6 and 7");
}

/// A light area with one-pixel lines: the effect follows the contrast, so the order of the lines stays.
#[test]
fn a_stronger_line_is_sharpened_more() {
    // The brightness of a line on 220, before and after 25 % in the reference application.
    let lines = [(180.0, 178.0), (140.0, 134.0), (100.0, 92.0), (60.0, 51.0)];
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let area = Rect::new(0, 0, 100, 12);
    let line_x = |i: usize| 20 * (i as i32 + 1);
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            let level = (0..lines.len()).find(|&i| line_x(i) == x).map_or(220.0, |i| lines[i].0);
            s.write_pixel(x, y, &[level / 255.0; 3]);
        }
    }
    let levels = |sharpen: f32| {
        let after = apply(&s, &filter(sharpen), area, area, None);
        [0, 1, 2, 3].map(|i| brightness(&after, Rect::new(line_x(i), 6, line_x(i) + 1, 7))[0])
    };
    let gentle = levels(25.0);
    for ((before, measured), level) in lines.into_iter().zip(gentle) {
        assert!((level - measured).abs() < 4.0, "the line of {before} becomes {level}, not {measured}");
    }
    let drops = [0, 1, 2, 3].map(|i| lines[i].0 - gentle[i]);
    assert!(drops.windows(2).all(|pair| pair[0] < pair[1]), "a stronger line changes more: {drops:?}");
    let full = levels(100.0);
    // 101 in the reference application; the fit makes it darker.
    assert!((60.0..110.0).contains(&full[0]) && full[1..].iter().all(|&level| level < 1.0), "100 % makes the strong lines black: {full:?}");
}

/// The hidden colour of transparent pixels (black here) must not draw a rim around a flat shape.
#[test]
fn transparent_neighbours_draw_no_rim() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let shape = Rect::new(20, 20, 40, 40);
    s.fill_rect(shape, &[0.5, 0.5, 0.5, 1.0]);
    let area = Rect::new(0, 0, 60, 60);
    let after = apply(&s, &filter(100.0), area, area, None);
    assert_eq!(after.read_region(shape), s.read_region(shape));
    // The same black, opaque, does draw one: the shape stayed flat because of its alpha.
    let mut opaque = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    opaque.fill_rect(area, &[0.0, 0.0, 0.0, 1.0]);
    opaque.fill_rect(shape, &[0.5, 0.5, 0.5, 1.0]);
    let rimmed = apply(&opaque, &filter(100.0), area, area, None);
    assert_ne!(rimmed.read_region(shape), opaque.read_region(shape));
}

#[test]
fn an_evenly_transparent_layer_is_sharpened_like_an_opaque_one() {
    let area = Rect::new(0, 0, 40, 12);
    let line = |alpha: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        s.fill_rect(area, &[0.8, 0.8, 0.8, alpha]);
        s.fill_rect(Rect::new(20, 0, 21, 12), &[0.6, 0.6, 0.6, alpha]);
        apply(&s, &filter(50.0), area, area, None).pixel(20, 6)[0]
    };
    assert!(line(1.0) < 0.58, "the line is sharpened: {}", line(1.0));
    assert_eq!(line(0.5), line(1.0));
}

#[test]
fn the_effect_grows_from_nothing_as_measured() {
    let before = picture();
    let mut last = noise(&before);
    assert_eq!(noise(&run(&before, &filter(0.0))), last, "0 % changes nothing");
    // The noise in the reference application, which changes nothing yet at 5 %.
    for (sharpen, measured) in [(10.0, 17.8), (25.0, 20.1), (50.0, 32.2), (75.0, 65.7)] {
        let after = noise(&run(&before, &filter(sharpen)));
        assert!((after / measured - 1.0).abs() < 0.07, "{sharpen} %: {after}, not {measured}");
        assert!(after > last, "{sharpen} %: {after} after {last}");
        last = after;
    }
}

#[test]
fn the_size_of_the_tiles_does_not_show() {
    let before = picture();
    // The settings that read furthest.
    let widest = FilterParams::ReduceNoise {
        strength: 10.0,
        preserve_details: 0.0,
        reduce_color_noise: 100.0,
        sharpen_details: 100.0,
        remove_jpeg_artifact: true,
        channels: Default::default(),
    };
    let tiled = |tile: i32| apply_tiled(&before, &widest, AREA, AREA, None, tile, Some(AREA)).read_region(AREA);
    let (small, large) = (tiled(64), tiled(256));
    // A filter that fails hands back its input, which would agree at any tile size.
    let changed = change(&before.read_region(AREA), &small);
    assert!(changed > 10.0, "the picture is filtered: {changed} levels");
    assert!(small.iter().zip(large).all(|(a, b)| (a - b).abs() < 1.5 / 255.0));
}
