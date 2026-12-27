//! Glass: how far it moves pixels for Distortion and Scaling (#28680) and for Smoothness (#28688).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

/// The shift of every pixel along x and y. Red holds a pixel's x and green its y, as in the picture that was measured.
fn shifts(settings: &[(&str, f32)], texture: &str, invert: bool, tile: i32) -> Vec<[f32; 2]> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let place = |x: i32, y: i32| [x as f32 / SIDE as f32, y as f32 / SIDE as f32, 0.5, if x % 3 == 0 { 0.25 } else { 0.75 }];
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x, y, &place(x, y));
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Glass);
    for (key, value) in settings {
        e.set(key, *value);
    }
    assert!(e.set_choice("texture", texture));
    e.set("invert", f32::from(u8::from(invert)));
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS);
    let pixels = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    pixels
        .zip(out.as_chunks::<4>().0)
        .map(|((x, y), p)| {
            let from = place(x, y);
            assert_eq!(p[3], from[3], "the transparency stays");
            [(p[0] - from[0]) * SIDE as f32, (p[1] - from[1]) * SIDE as f32]
        })
        .collect()
}

/// The average shift along an axis and the largest.
fn reach(shifts: &[[f32; 2]]) -> (f32, f32) {
    let all = || shifts.iter().flatten().map(|v| v.abs());
    (all().sum::<f32>() / (2 * shifts.len()) as f32, all().fold(0.0, f32::max))
}

fn frosted(settings: &[(&str, f32)]) -> (f32, f32) {
    reach(&shifts(settings, "frosted", false, 256))
}

#[test]
fn frosted_moves_pixels_as_far_as_measured() {
    for (key, value, average, largest) in [
        ("distortion", 1.0, 1.1, 5.0),
        ("distortion", 5.0, 4.3, 17.0),
        ("distortion", 10.0, 10.2, 36.0),
        ("distortion", 20.0, 30.4, 108.0),
        ("scaling", 50.0, 3.0, 11.0),
        ("scaling", 200.0, 5.9, 22.0),
        ("smoothness", 1.0, 17.6, 43.0),
    ] {
        let got = frosted(&[(key, value)]);
        assert!((got.0 - average).abs() <= 0.3 + 0.1 * average, "{key} {value}: {got:?}, not {average}");
        assert!((0.6..1.6).contains(&(got.1 / largest)), "{key} {value}: {got:?}, not {largest}");
    }
    assert_eq!(frosted(&[("distortion", 0.0)]), (0.0, 0.0));
    let (inverted, _) = reach(&shifts(&[], "frosted", true, 256));
    assert!((inverted - 4.3).abs() < 0.6, "inverted: {inverted}");
}

#[test]
fn a_higher_smoothness_is_calmer() {
    let average = |smoothness: f32, texture| reach(&shifts(&[("smoothness", smoothness)], texture, false, 256)).0;
    let frost = [1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 15.0].map(|smoothness| average(smoothness, "frosted"));
    assert!(frost.is_sorted_by(|a, b| a > b), "{frost:?}");
    // How much was not measured for the others.
    for texture in ["blocks", "canvas", "tinyLens"] {
        let steps = [1.0, 3.0, 8.0, 15.0].map(|smoothness| average(smoothness, texture));
        assert!(steps.is_sorted_by(|a, b| a > b) && steps[1] > 1.5 * steps[3], "{texture}: {steps:?}");
    }
    let (average, largest) = frosted(&[("smoothness", 15.0)]);
    assert!(average < 1.0 && largest < 3.0, "{average} {largest}");
}

/// Next to each other along x: 1 when neighbours move together, 0 when they are independent.
fn agreement(shifts: &[[f32; 2]]) -> f32 {
    let (mut both, mut own) = (0.0, 0.0);
    for row in shifts.chunks(SIDE as usize) {
        for pair in row.windows(2) {
            both += pair[0][0] * pair[1][0];
            own += pair[0][0] * pair[0][0];
        }
    }
    both / own
}

#[test]
fn neighbours_move_independently_only_at_the_lowest_smoothness() {
    let [low, default] = [1.0, 3.0].map(|smoothness| agreement(&shifts(&[("smoothness", smoothness)], "frosted", false, 256)));
    assert!(low.abs() < 0.1 && default > 0.4, "{low} {default}");
}

#[test]
fn the_last_coordinates_of_a_document_work() {
    for start in [i32::MIN, i32::MAX - 16] {
        for area in [Rect::new(0, start, 16, start + 16), Rect::new(start, 0, start + 16, 16)] {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
            s.write_region(area, &[0.5; 16 * 16 * 4]);
            for texture in ["blocks", "frosted"] {
                let mut e = GalleryEffect::new(GalleryFilter::Glass);
                assert!(e.set_choice("texture", texture));
                let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, area, area, None, 256, Some(area));
                assert_eq!(out.read_region(area), s.read_region(area), "{texture} at {area:?}: a flat area stays");
            }
        }
    }
}

#[test]
fn the_shift_does_not_depend_on_the_tiles() {
    for (settings, texture) in [(&[("distortion", 20.0)][..], "frosted"), (&[("smoothness", 15.0)], "frosted"), (&[("smoothness", 9.0)], "tinyLens")] {
        let (whole, tiled) = (shifts(settings, texture, false, 256), shifts(settings, texture, false, 40));
        let worst = whole.iter().flatten().zip(tiled.iter().flatten()).fold(0.0, |max: f32, (a, b)| max.max((a - b).abs()));
        assert!(worst < 0.05, "{settings:?}, {texture}: {worst} px");
    }
}

fn glass_only(distortion: f32) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::Glass);
    e.set("distortion", distortion);
    e
}

/// Bytes for a pixel: the colours twice, two texture grids and the shift.
const HELD: u64 = 2 * 12 + 2 * 4 + 8;

/// Admission counts what Glass holds beside its source window, on every worker.
#[test]
fn admission_counts_what_glass_holds_per_tile() {
    let area = Rect::new(0, 0, 1024, 1024);
    let bytes = |effects: Vec<GalleryEffect>| crate::working_bytes(&FilterParams::FilterGallery { effects }, area, area, 4);
    // Colored Pencil and Glass at Distortion 0 both reach 2 pixels, so the stacks differ only in what Glass holds.
    let pencil = bytes(vec![GalleryEffect::new(GalleryFilter::ColoredPencil)]);
    let glass = bytes(vec![glass_only(0.0)]);
    let workers = (rayon::current_num_threads().max(1) as u64).min(16);
    let side = 256 + 4;
    let extra = glass - pencil;
    assert!(extra >= workers * HELD * side * side, "{extra}");
    assert!(extra <= workers * HELD * (side + 40) * (side + 40), "{extra}");
}

/// A Glass before a Cutout runs over the whole image, one after it over each worker's tile.
#[test]
fn admission_counts_what_glass_holds_around_a_cutout() {
    let area = Rect::new(0, 0, 600, 400);
    let bytes = |effects: Vec<GalleryEffect>| crate::working_bytes(&FilterParams::FilterGallery { effects }, area, area, 4);
    let cutout = || GalleryEffect::new(GalleryFilter::Cutout);
    let alone = bytes(vec![cutout()]);
    // Another effect in its place, so that what every effect before a Cutout may count does not matter here.
    let pencil = bytes(vec![GalleryEffect::new(GalleryFilter::ColoredPencil), cutout()]);
    let extra = bytes(vec![glass_only(5.0), cutout()]) - pencil;
    let whole = 600 * 400 * HELD;
    assert!(extra >= whole && extra <= whole + whole / 5, "{extra}");
    assert!(bytes(vec![cutout(), glass_only(5.0)]) > alone);

    // After the last Cutout, every worker holds Glass's buffers over its tile grown by Glass's reach (2 pixels at Distortion 0). The
    // 600 x 400 area has 3 x 2 tiles of 256 pixels, and no more workers than tiles are in flight.
    let after_pencil = bytes(vec![cutout(), GalleryEffect::new(GalleryFilter::ColoredPencil)]);
    let after = bytes(vec![cutout(), glass_only(0.0)]) - after_pencil;
    let workers = (rayon::current_num_threads().max(1) as u64).min(6);
    let side = 256 + 4;
    assert!(after >= workers * HELD * side * side, "{after}");
    assert!(after <= workers * HELD * (side + 40) * (side + 40), "{after}");
}
