use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const INK: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const PAPER: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Share of ink over a flat grey square, after checking that every pixel is one of the two colours.
fn ink(grey: f32, stroke_length: f32, balance: f32) -> f32 {
    let b = Rect::new(0, 0, 128, 128);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(b, &[grey, grey, grey, 1.0]);
    let mut e = GalleryEffect::new(GalleryFilter::GraphicPen);
    e.foreground = INK;
    e.background = PAPER;
    e.set("strokeLength", stroke_length);
    e.set("lightDarkBalance", balance);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b);
    assert!(out.chunks(4).all(|p| p == INK || p == PAPER), "grey {grey}, length {stroke_length}, balance {balance}: a third colour");
    out.chunks(4).filter(|p| *p == INK).count() as f32 / (128 * 128) as f32
}

#[test]
fn balance_keeps_the_ends_and_never_loses_ink() {
    for length in [1.0, 15.0] {
        for grey in [0.0, 0.25, 0.5, 0.75, 1.0] {
            assert_eq!(ink(grey, length, 0.0), 0.0, "grey {grey}, length {length}");
            let shares = [0.0, 25.0, 50.0, 75.0, 100.0].map(|balance| ink(grey, length, balance));
            assert!(shares.windows(2).all(|w| w[0] <= w[1]), "grey {grey}, length {length}: {shares:?}");
        }
        for balance in [50.0, 100.0] {
            assert_eq!(ink(0.0, length, balance), 1.0, "black, length {length}, balance {balance}");
            assert_eq!(ink(1.0, length, balance), 0.0, "white, length {length}, balance {balance}");
        }
        assert!(ink(0.5, length, 100.0) > ink(0.5, length, 50.0) + 0.04, "length {length}");
    }
}

#[test]
fn single_dots_follow_the_tone() {
    for grey in [0.1, 0.3, 0.5, 0.7, 0.9] {
        let share = ink(grey, 1.0, 50.0);
        assert!((share - (1.0 - grey)).abs() < 0.03, "grey {grey} inks {share}");
    }
}
