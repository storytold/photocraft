//! #29869, #29871: Field Blur spreads each point into an even disc, and only the pixels inside the image count.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use crate::gallery::{Layer, apply_field_bands};
use crate::{FieldPin, FilterParams};

const IMAGE: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

/// The grey picture `value(x, y)` of 0 to 255 with one pin of this blur in its centre, blurred in row bands and tile by
/// tile. Both give the same levels.
fn blurred(value: impl Fn(i32, i32) -> f32, blur: f32) -> impl Fn(i32, i32) -> f32 {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let samples: Vec<f32> = (0..IMAGE.y1).flat_map(|y| (0..IMAGE.x1).map(move |x| (x, y))).map(|(x, y)| value(x, y) / 255.0).collect();
    surface.write_region(IMAGE, &samples);
    let pins = [FieldPin { blur, ..FieldPin::default() }];
    let params = FilterParams::FieldBlur { pins: pins.to_vec() };
    let layer = Layer { surface: &surface, selection: None, extent: Some(IMAGE) };
    let bands = apply_field_bands(layer, &params, IMAGE, IMAGE, &Interrupt::NONE, u64::MAX).flatten().unwrap_or_else(|| surface.clone());
    // No band fits into a budget of one byte.
    assert!(apply_field_bands(layer, &params, IMAGE, IMAGE, &Interrupt::NONE, 1).is_none());
    let crate::Halo::Radius(reach) = params.halo_for(IMAGE) else { panic!("Field Blur has a radius halo") };
    let ctx = crate::Ctx { bounds: IMAGE, mode: ColorMode::Grayscale, alpha: false };
    let samples = bands.read_region(IMAGE);
    for tile in [Rect::new(0, 0, 130, 90), Rect::new(130, 60, 260, 190), Rect::new(250, 200, 400, 300)] {
        let source = crate::Image::read(&surface, tile.inflate(reach).intersect(&IMAGE));
        let alone = crate::gallery::field(&source, tile, &ctx, &pins);
        assert_eq!(alone.len(), tile.width() as usize * tile.height() as usize, "{blur} px");
        for (i, v) in alone.iter().enumerate() {
            let (x, y) = crate::fxutil::xy(tile, i);
            assert!((v - samples[(y * IMAGE.x1 + x) as usize]).abs() < 1e-5, "{blur} px: tile and band differ at {x}, {y}");
        }
    }
    move |x, y| samples[(y * IMAGE.x1 + x) as usize] * 255.0
}

#[track_caller]
fn check(name: &str, got: impl Iterator<Item = f32>, want: &[i32], tolerance: f32) {
    let got: Vec<f32> = got.map(f32::round).collect();
    assert!(got.iter().zip(want).all(|(got, want)| (got - *want as f32).abs() <= tolerance), "{name}: {got:?}, not {want:?}");
}

#[test]
fn a_square_spreads_into_the_measured_disc() {
    let square = |x: i32, y: i32| if (197..203).contains(&x) && (72..78).contains(&y) { 255.0 } else { 0.0 };
    // The blur, where the first value lies and where the last level above black lies.
    let rows: [(f32, i32, i32, &[i32]); 7] = [
        (0.0, 196, 197, &[0, 255, 255, 255, 255, 255, 255, 0]),
        (1.0, 196, 196, &[34, 221, 255, 255, 255, 255, 221, 34]),
        (2.0, 195, 195, &[14, 78, 177, 241, 255, 255, 241, 177, 78, 14]),
        (5.0, 192, 192, &[4, 16, 36, 60, 85, 110, 131, 143, 143, 131, 110, 85, 60, 36, 16, 4]),
        (10.0, 192, 187, &[26, 30, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 30, 26, 21]),
        (20.0, 190, 178, &[8; 20]),
        (50.0, 160, 150, &[1; 80]),
    ];
    for (blur, x0, first, want) in rows {
        let at = blurred(square, blur);
        check(&format!("{blur} px"), (x0..).take(want.len()).map(|x| at(x, 75)), want, 3.0);
        let (left, right) = (first, 399 - first);
        assert!(at(left + 1, 75).round() > 0.0 && at(right - 1, 75).round() > 0.0, "{blur} px reaches {left} and {right}");
        assert!(at(left - 2, 75).round() == 0.0 && at(right + 2, 75).round() == 0.0, "{blur} px ends at {left} and {right}");
    }
}

#[test]
fn the_image_edge_brings_no_band() {
    let stripes = |x: i32, y: i32| match y {
        0..150 => ((x / 8) % 2) as f32 * 255.0,
        _ if y == 225 && x % 100 == 0 && x > 0 => 255.0,
        _ => 128.0,
    };
    let at = blurred(stripes, 15.0);
    check("15 px, row 75", (0..16).map(|x| at(x, 75)), &[94, 99, 104, 107, 107, 106, 105, 103, 101, 100, 100, 103, 106, 111, 117, 124], 5.0);
    check("15 px, row 10", (0..16).map(|x| at(x, 10)), &[100, 105, 110, 111, 110, 108, 104, 101, 98, 96, 96, 99, 103, 109, 116, 123], 5.0);
    let at = blurred(stripes, 40.0);
    let want = [108, 108, 109, 110, 111, 112, 114, 115, 117, 118, 118, 118, 118, 118, 117, 116, 116];
    check("40 px, row 75", (0..17).map(|x| at(x, 75)), &want, 5.0);
    for blur in [3.0, 40.0, 500.0] {
        let at = blurred(|_, _| 77.0, blur);
        assert!([(0, 0), (399, 0), (1, 298), (399, 299), (200, 150)].iter().all(|&(x, y)| (at(x, y) - 77.0).abs() < 0.01), "an even picture at {blur} px");
    }
}

/// The blur of `params` over `area` of an image at `image`, whose grey is `value`, in tiles of this size.
fn in_tiles(image: Rect, area: Rect, value: impl Fn(i32) -> f32, blur: f32, tile: i32) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let samples: Vec<f32> = (image.y0..image.y1).flat_map(|_| image.x0..image.x1).map(value).collect();
    surface.write_region(image, &samples);
    let params = FilterParams::FieldBlur { pins: vec![FieldPin { blur, ..FieldPin::default() }] };
    crate::apply_tiled(&surface, &params, area, image, None, tile, Some(image))
}

/// Also where the area to write goes past the image, so that a tile lies across its edge.
#[test]
fn a_pixel_does_not_depend_on_its_tile() {
    let image = Rect::new(0, 0, 40, 40);
    let [small, large] = [10, 64].map(|tile| in_tiles(image, Rect::new(-10, 0, 40, 40), |x| if x < 8 { 0.0 } else { 1.0 }, 15.0, tile).read_region(image));
    assert!(small.iter().zip(&large).all(|(a, b)| (a - b).abs() < 1e-5), "{} and {}", small[800], large[800]);
}

/// In row bands, and in tiles where the area goes past the image.
#[test]
fn far_away_and_huge_samples_give_an_even_picture_too() {
    let past = |image: Rect| Rect::new(image.x0 - 1, image.y0, image.x1, image.y1);
    let far = Rect::new(1 << 24, 0, (1 << 24) + 100, 10);
    for area in [far, past(far)] {
        assert!(in_tiles(far, area, |_| 0.5, 40.0, 64).read_region(far).iter().all(|v| (v - 0.5).abs() < 1e-5), "{area:?}");
    }
    let image = Rect::new(0, 0, 40, 40);
    for blur in [15.0, 40.0, 200.0] {
        for area in [image, past(image)] {
            let blurred = in_tiles(image, area, |_| f32::MAX, blur, 64).read_region(image);
            assert!(blurred.iter().all(|v| (v / f32::MAX - 1.0).abs() < 1e-5), "{blur} px, {area:?}");
        }
    }
}

/// Far above one row of pixels the disc reaches a single cell, so neighbouring averages are as far apart as the samples.
#[test]
fn huge_samples_of_both_signs_stay_finite() {
    let row: Vec<f32> = (0..40).map(|x| if x % 4 < 2 { 2e38 } else { -2e38 }).collect();
    let blurred = super::disc::blur(&row, Rect::new(0, 0, 40, 1), 1, Rect::new(0, -44, 40, 2), 38.6501, &photocraft_raster::Interrupt::NONE);
    assert!(blurred.unwrap().iter().all(|v| v.is_finite()));
}

#[test]
fn the_first_and_the_last_pixels_there_are_blur_too() {
    let (first, last) = (Rect::new(i32::MIN, i32::MIN, i32::MIN + 40, i32::MIN + 2), Rect::new(i32::MAX - 40, i32::MAX - 2, i32::MAX, i32::MAX));
    for image in [first, last] {
        for radius in [1.0, 15.0, 24.0, 40.0, 500.0] {
            let blurred = super::disc::blur(&[0.5; 80], image, 1, image, radius, &photocraft_raster::Interrupt::NONE).unwrap();
            assert!(blurred.iter().all(|v| (v - 0.5).abs() < 1e-5), "{image:?}, {radius} px");
        }
    }
}
