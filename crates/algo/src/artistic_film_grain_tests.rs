//! #28464: Film Grain is as strong on black as on gray and keeps the proportions of a colour.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const AREA: Rect = Rect::new(0, 0, 96, 96);

/// The pixels of an area of one colour (0 to 255) after Film Grain, with `intensity` 0 without the highlights.
fn grainy(color: [u8; 3], grain: f32, intensity: f32) -> Vec<[f32; 4]> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let [r, g, b] = color.map(|v| f32::from(v) / 255.0);
    s.fill_rect(AREA, &[r, g, b, 0.6]);
    let mut e = GalleryEffect::new(GalleryFilter::FilmGrain);
    e.set("grain", grain);
    e.set("intensity", intensity);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, AREA, AREA, None, 64, Some(AREA)).read_region(AREA);
    out.as_chunks::<4>().0.iter().map(|p| p.map(|v| (v * 255.0).round())).collect()
}

/// The lowest, the average and the highest red.
fn red(pixels: &[[f32; 4]]) -> [f32; 3] {
    let all = || pixels.iter().map(|p| p[0]);
    [all().fold(f32::MAX, f32::min), all().sum::<f32>() / pixels.len() as f32, all().fold(f32::MIN, f32::max)]
}

#[test]
fn black_gets_as_much_grain_as_gray() {
    for (grain, tone, want) in [
        (4.0, 0, [0.0, 26.0, 51.0]),
        (4.0, 128, [102.0, 128.0, 153.0]),
        (20.0, 0, [0.0, 128.0, 255.0]),
        (20.0, 128, [0.0, 125.0, 255.0]),
        (0.0, 0, [0.0; 3]),
        (0.0, 128, [128.0; 3]),
    ] {
        let pixels = grainy([tone; 3], grain, 10.0);
        assert!(pixels.iter().all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 153.0), "gray and the transparency stay");
        let got = red(&pixels);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 4.0), "Grain {grain} on {tone}: {got:?}, not {want:?}");
    }
}

#[test]
fn a_colour_keeps_its_proportions() {
    for (grain, want) in [(4.0, 185.0), (20.0, 128.0)] {
        let pixels = grainy([200, 50, 50], grain, 10.0);
        assert!(pixels.iter().all(|p| (p[0] / 4.0 - p[1]).abs() <= 1.0 && p[1] == p[2]), "Grain {grain}");
        let [low, average, high] = red(&pixels);
        assert!((average - want).abs() <= 4.0 && low < average && average < high, "Grain {grain}: {average}, not {want}");
    }
}

#[test]
fn white_stays_white_only_with_the_highlights() {
    assert!(red(&grainy([255; 3], 20.0, 10.0)) == [255.0; 3]);
    assert!(red(&grainy([255; 3], 4.0, 0.0))[1] < 235.0);
}
