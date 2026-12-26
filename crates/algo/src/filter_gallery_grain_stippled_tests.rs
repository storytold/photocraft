//! Grain, Stippled: dots of the foreground and background colour only (#28845).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const FG: [u8; 3] = [0, 0, 160];
const BG: [u8; 3] = [255, 230, 150];
const SIDE: i32 = 64;

/// Runs Stippled Grain over a flat `colour` square and returns the share of background dots,
/// checking that every pixel is one of the two colours and keeps its alpha.
fn background_share(colour: [u8; 3]) -> f32 {
    let unit = |c: [u8; 3]| [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0];
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x, y, &unit(colour));
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    assert!(e.set_choice("grainType", "stippled"));
    e.foreground = unit(FG);
    e.background = unit(BG);
    let b = Rect::new(0, 0, SIDE, SIDE);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b);
    let mut light = 0;
    for px in out.chunks(4) {
        let got = [0, 1, 2].map(|c| (px[c] * 255.0).round() as u8);
        assert!(got == FG || got == BG, "{colour:?} gave a third colour {got:?}");
        assert_eq!(px[3], 1.0);
        light += usize::from(got == BG);
    }
    light as f32 / (SIDE * SIDE) as f32
}

#[test]
fn stippled_uses_two_colours_and_more_background_in_lighter_areas() {
    let mut last = 0.0;
    for v in [0, 32, 63, 96, 128, 160, 192, 224, 255] {
        let share = background_share([v, v, v]);
        assert!(share >= last, "gray {v}: {share} after {last}");
        if v < 64 {
            assert!(share < 0.15, "gray {v}: {share}");
        }
        if v >= 192 {
            assert_eq!(share, 1.0, "gray {v}");
        }
        last = share;
    }
}

#[test]
fn stippled_brightness_is_the_middle_of_the_extreme_channels() {
    let gray = background_share([128, 128, 128]);
    for colour in [[200, 50, 50], [50, 200, 50], [50, 50, 200]] {
        let share = background_share(colour);
        assert!((share - gray).abs() < 0.05, "{colour:?}: {share}, gray {gray}");
    }
}
