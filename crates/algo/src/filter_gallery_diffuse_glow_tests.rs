//! Diffuse Glow against the measurements in #28598 (strength), #28660 (spread) and #28679 (grain).

use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);
const WHITE: [f32; 4] = [1.0; 4];
/// Graininess, Glow Amount and Clear Amount, first without grain.
const SMOOTH: [f32; 3] = [0.0, 10.0, 15.0];
const DEFAULTS: [f32; 3] = [6.0, 10.0, 15.0];

fn gray(tone: u8) -> [u8; 3] {
    [tone; 3]
}

/// A picture with an alpha of 0.6, after Diffuse Glow, in values from 0 to 255.
fn glow(color: impl Fn(i32, i32) -> [u8; 3], settings: [f32; 3], background: [f32; 4], tile: i32) -> Vec<[f32; 4]> {
    glow_on(SIDE, color, settings, background, tile)
}

/// The same on a picture `side` px wide and high.
fn glow_on(side: i32, color: impl Fn(i32, i32) -> [u8; 3], settings: [f32; 3], background: [f32; 4], tile: i32) -> Vec<[f32; 4]> {
    let bounds = Rect::new(0, 0, side, side);
    let mut s = Surface::new(photocraft_color::PixelFormat::RGBA8);
    for y in 0..side {
        for x in 0..side {
            let [r, g, b] = color(x, y).map(|v| f32::from(v) / 255.0);
            s.write_pixel(x, y, &[r, g, b, 0.6]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    for (key, value) in ["graininess", "glowAmount", "clearAmount"].into_iter().zip(settings) {
        e.set(key, value);
    }
    e.background = background;
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds);
    let out: Vec<_> = out.as_chunks::<4>().0.iter().map(|p| p.map(|v| (v * 255.0).round())).collect();
    assert!(out.iter().all(|p| p[3] == 153.0), "the transparency stays");
    out
}

/// The average colour of the pixels for which `take` holds.
fn average(pixels: &[[f32; 4]], take: impl Fn(i32, i32) -> bool) -> [f32; 3] {
    let taken: Vec<_> = (0..).zip(pixels).filter(|(i, _)| take(i % SIDE, i / SIDE)).map(|(_, p)| p).collect();
    std::array::from_fn(|c| taken.iter().map(|p| p[c]).sum::<f32>() / taken.len() as f32)
}

fn flat(color: [u8; 3], settings: [f32; 3], background: [f32; 4]) -> [f32; 3] {
    // One colour needs no large picture, only enough pixels for the grain to even out.
    average(&glow_on(96, |_, _| color, settings, background, 256), |_, _| true)
}

fn near(got: f32, want: f32, by: f32, what: &str) {
    assert!((got - want).abs() <= by, "{what}: {got}, not {want}");
}

#[test]
fn tones_glow_as_measured() {
    for (tone, want) in [(0, 0.0), (64, 64.0), (80, 80.0), (96, 107.0), (112, 145.0), (128, 179.0), (144, 208.0), (160, 232.0), (176, 249.0), (192, 255.0)] {
        near(flat(gray(tone), SMOOTH, WHITE)[0], want, 4.0, &format!("{tone}"));
    }
    let grain = DEFAULTS[0];
    for (amount, clear, rows) in [
        (0.0, 15.0, [(0, 9.0), (64, 71.0), (128, 133.0), (160, 164.0), (192, 195.0)]),
        (20.0, 15.0, [(0, 9.0), (64, 240.0), (128, 248.0), (160, 251.0), (192, 253.0)]),
        (10.0, 0.0, [(0, 245.0), (64, 249.0), (128, 251.0), (160, 252.0), (192, 253.0)]),
        (10.0, 20.0, [(0, 10.0), (64, 71.0), (128, 133.0), (160, 209.0), (192, 252.0)]),
    ] {
        for (tone, want) in rows {
            near(flat(gray(tone), [grain, amount, clear], WHITE)[0], want, 8.0, &format!("Glow Amount {amount}, Clear Amount {clear}, {tone}"));
        }
    }
}

#[test]
fn colours_glow_by_the_average_of_their_channels() {
    let [red, green] = [[200, 50, 50], [50, 200, 50]].map(|color| flat(color, SMOOTH, WHITE));
    assert!(red[0] == green[1] && red[1] == green[0] && red[2] == green[2], "{red:?} {green:?}");
    assert!(red[1] > 60.0 && red[1] < 80.0, "{red:?}");
    for (background, want) in [([1.0, 0.0, 0.0, 1.0], [255.0, 9.0, 9.0]), ([0.0, 0.0, 0.0, 1.0], [9.0; 3]), ([0.5, 0.5, 0.5, 1.0], [133.0; 3])] {
        let white = flat(gray(255), DEFAULTS, background);
        assert!(white.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3.0), "white on {background:?}: {white:?}");
    }
}

/// The picture the issues measured: a ramp, four patches, black beside white with a gray square on the border, and a checker.
fn picture(x: i32, y: i32) -> [u8; 3] {
    match y / 64 {
        0 => gray(x as u8),
        1 => [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0]][(x / 64) as usize],
        2 if (112..144).contains(&x) && (144..176).contains(&y) => gray(128),
        2 => gray(if x < 128 { 0 } else { 255 }),
        _ => gray(if (x / 8 + y / 8) % 2 == 0 { 0 } else { 255 }),
    }
}

#[test]
fn the_glow_spreads_into_dark_neighbours() {
    // The black beside the white, above and below the gray square.
    let column = |pixels: &[[f32; 4]], distance: i32| average(pixels, |x, y| x == 128 - distance && (132..188).contains(&y) && !(142..178).contains(&y));
    let pixels = glow(picture, SMOOTH, WHITE, 256);
    for (distance, want) in [(1, 106.0), (4, 76.0), (8, 42.0)] {
        near(column(&pixels, distance)[0], want, 5.0, &format!("{distance} px"));
    }
    for (patch, want) in (0..).zip([[204.0, 66.0, 66.0], [67.0, 205.0, 67.0], [84.0, 84.0, 209.0], [255.0, 186.0, 117.0]]) {
        let got = average(&pixels, |x, y| x / 64 == patch && (8..56).contains(&(x % 64)) && (72..120).contains(&y));
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 7.0), "patch {patch}: {got:?}, not {want:?}");
    }
    let far = |amount: f32| column(&glow(picture, [0.0, amount, 15.0], WHITE, 256), 24)[0];
    let steps = [0.0, 5.0, 10.0, 15.0, 20.0].map(far);
    assert!(steps[0] == 0.0 && steps.is_sorted() && steps[4] > steps[2] + 40.0, "24 px away: {steps:?}");
    let red = column(&glow(picture, SMOOTH, [1.0, 0.0, 0.0, 1.0], 256), 2);
    assert!(red[0] > 60.0 && red[1] == 0.0 && red[2] == 0.0, "{red:?}");
}

#[test]
fn a_fine_pattern_glows_as_its_average() {
    for (clear, want) in [(15.0, 178.0), (20.0, 139.0)] {
        let pixels = glow(picture, [DEFAULTS[0], DEFAULTS[1], clear], WHITE, 256);
        near(average(&pixels, |x, y| (8..248).contains(&x) && (200..248).contains(&y))[0], want, 6.0, &format!("Clear Amount {clear}"));
    }
}

#[test]
fn the_result_does_not_depend_on_the_tiles() {
    let whole = glow(picture, [6.0, 20.0, 15.0], WHITE, 256);
    let tiled = glow(picture, [6.0, 20.0, 15.0], WHITE, 48);
    assert!(whole.iter().zip(&tiled).all(|(a, b)| (a[0] - b[0]).abs() <= 1.0));
}

/// Black on the left of a layer whose right half has `hidden` as its colour with an alpha of `cover`.
fn beside(hidden: f32, cover: f32) -> Vec<[f32; 4]> {
    let mut s = Surface::new(photocraft_color::PixelFormat::RGBA8);
    s.fill_rect(BOUNDS, &[0.0, 0.0, 0.0, 1.0]);
    let right: Vec<f32> = [hidden, hidden, hidden, cover].repeat(128 * SIDE as usize);
    s.write_region(Rect::new(128, 0, SIDE, SIDE), &right);
    let mut e = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    e.set("graininess", 0.0);
    e.background = WHITE;
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, 256, Some(BOUNDS)).read_region(BOUNDS);
    out.as_chunks::<4>().0.iter().map(|p| p.map(|v| (v * 255.0).round())).collect()
}

#[test]
fn hidden_colours_do_not_glow() {
    let black = |pixels: &[[f32; 4]]| average(pixels, |x, _| x < 128)[0];
    assert_eq!(black(&beside(1.0, 0.0)), 0.0, "white that is fully transparent");
    let (faint, full) = (black(&beside(1.0, 0.2)), black(&beside(1.0, 1.0)));
    assert!(0.0 < faint && faint < full, "white glows by how much of it shows: {faint} and {full}");
}

#[test]
fn a_pixel_that_is_no_number_leaves_the_others_alone() {
    let area = Rect::new(0, 0, 64, 32);
    let glow = |broken: f32| {
        let mut s = Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::F32, false));
        s.fill_rect(area, &[0.0; 3]);
        s.fill_rect(Rect::new(20, 0, 30, 32), &[1.0; 3]);
        s.write_pixel(5, 16, &[broken; 3]);
        let mut e = GalleryEffect::new(GalleryFilter::DiffuseGlow);
        e.set("graininess", 0.0);
        e.background = WHITE;
        apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, area, area, None, 256, Some(area)).read_region(Rect::new(30, 0, 64, 32))
    };
    let clean = glow(0.0);
    assert!(clean.iter().any(|v| *v > 0.0) && glow(f32::NAN) == clean);
}

/// One pixel of [`float_layer`].
const SPOT: Rect = Rect::new(5, 16, 6, 17);

/// A 32-bit layer of one tone with `spot` of it replaced, after Diffuse Glow.
fn float_layer(alpha: bool, spot: Rect, pixel: &[f32], other: &[f32]) -> Vec<f32> {
    let area = Rect::new(0, 0, 64, 32);
    let mut s = Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::F32, alpha));
    s.fill_rect(area, other);
    s.fill_rect(spot, pixel);
    let mut e = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    e.set("graininess", 0.0);
    e.background = WHITE;
    // Right of the replaced pixels.
    apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, area, area, None, 256, Some(area)).read_region(Rect::new(6, 0, 64, 32))
}

#[test]
fn an_infinite_pixel_or_alpha_does_not_change_the_glow_around_it() {
    let same = |got: Vec<f32>, want: &[f32]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5);
    let opaque = float_layer(false, SPOT, &[0.5; 3], &[0.5; 3]);
    let covered = float_layer(true, SPOT, &[0.5, 0.5, 0.5, 0.6], &[0.5, 0.5, 0.5, 0.6]);
    for broken in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(same(float_layer(false, SPOT, &[broken; 3], &[0.5; 3]), &opaque), "{broken}");
        assert!(same(float_layer(true, SPOT, &[broken, broken, broken, 0.6], &[0.5, 0.5, 0.5, 0.6]), &covered), "{broken} with alpha");
    }
    assert!(same(float_layer(true, SPOT, &[0.5, 0.5, 0.5, f32::NAN], &[0.5, 0.5, 0.5, 0.6]), &covered), "an alpha that is no number");
}

#[test]
fn a_huge_but_finite_pixel_still_glows() {
    // Three channels of 2e38 sum to infinity in 32 bits, but the pixel is a number and a light one.
    let dark = float_layer(false, SPOT, &[0.0; 3], &[0.0; 3]);
    let huge = float_layer(false, SPOT, &[2e38; 3], &[0.0; 3]);
    assert!(huge.iter().zip(&dark).any(|(a, b)| a > b), "the pixel glows into its black neighbours");
    assert_eq!(huge, float_layer(false, SPOT, &[1e3; 3], &[0.0; 3]), "as a tone of 1000");
}

#[test]
fn a_layer_that_is_faint_all_over_glows_as_an_opaque_one() {
    let colours = |alpha: f32| {
        let out = float_layer(true, Rect::new(0, 0, 6, 32), &[1.0, 1.0, 1.0, alpha], &[0.0, 0.0, 0.0, alpha]);
        out.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<_>>()
    };
    let (faint, full) = (colours(1e-7), colours(1.0));
    assert!(full.iter().any(|v| *v > 0.0), "the white strip glows");
    assert!(faint.iter().zip(&full).all(|(a, b)| (a - b).abs() < 1e-5));
}

#[test]
fn the_grain_is_even_noise_around_the_glow() {
    for (graininess, mean, brightest) in [(6.0, 9.0, 38.0), (10.0, 15.0, 63.0)] {
        let pixels = glow(|_, _| gray(0), [graininess, 0.0, 15.0], WHITE, 256);
        let lighter = pixels.iter().filter(|p| p[0] > 0.0).count() as f32 / pixels.len() as f32;
        assert!((0.42..0.53).contains(&lighter), "Graininess {graininess}: {lighter} of the pixels");
        near(average(&pixels, |_, _| true)[0], mean, 2.0, &format!("Graininess {graininess}"));
        near(pixels.iter().fold(0.0, |max: f32, p| max.max(p[0])), brightest, 2.0, "the brightest pixel");
        assert!(pixels.iter().all(|p| p[0] == p[1] && p[1] == p[2]), "gray stays gray");
    }
    // Where there is glow it goes both ways, and the average stays.
    let smooth = flat(gray(128), SMOOTH, WHITE)[0];
    let pixels = glow(|_, _| gray(128), DEFAULTS, WHITE, 256);
    let weaker = pixels.iter().filter(|p| p[0] < smooth).count() as f32 / pixels.len() as f32;
    assert!((0.4..0.6).contains(&weaker), "{weaker}");
    near(average(&pixels, |_, _| true)[0], smooth, 1.0, "the average");
}
