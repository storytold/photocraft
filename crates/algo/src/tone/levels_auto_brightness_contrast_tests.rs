//! Levels' default Auto (#25741) on the two documents the issue measured in the reference application, and on
//! inputs with nothing to measure.
use super::{BrightnessContrast, brightness_contrast};

/// The red, green and blue histograms of an image made of `strips` of equal size.
fn histograms(strips: &[[u8; 3]]) -> [[u32; 256]; 3] {
    let mut channels = [[0u32; 256]; 3];
    for strip in strips {
        for (channel, &level) in channels.iter_mut().zip(strip) {
            channel[usize::from(level)] += 2400;
        }
    }
    channels
}

/// 17 strips, strip i = (40+4i, 50+4i, 30+3i): dark, low contrast, with a colour cast.
fn low_contrast() -> Vec<[u8; 3]> {
    (0..17u8).map(|i| [40 + 4 * i, 50 + 4 * i, 30 + 3 * i]).collect()
}

/// Top half: 17 grey strips 0, 16, ..., 240, 255. Bottom half: six colour strips, the rest white.
fn full_range() -> Vec<[u8; 3]> {
    let mut strips: Vec<[u8; 3]> = (0..17u16).map(|i| [(i * 16).min(255) as u8; 3]).collect();
    strips.extend([[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0], [30, 60, 90], [128, 128, 128]]);
    strips.extend([[255; 3]; 11]);
    strips
}

fn assert_near(got: BrightnessContrast, black: f32, gamma: f32, white: f32) {
    assert!((got.in_black - black).abs() <= 1., "black {} is not {black} +-1", got.in_black);
    assert!((got.gamma - gamma).abs() <= 0.02, "gamma {} is not {gamma} +-0.02", got.gamma);
    assert!((got.in_white - white).abs() <= 1., "white {} is not {white} +-1", got.in_white);
}

#[test]
fn low_contrast_document_gets_the_measured_composite_row() {
    assert_near(brightness_contrast(&histograms(&low_contrast())), 25., 1.34, 229.);
}

#[test]
fn full_range_document_keeps_its_ends_and_lifts_the_midtones_slightly() {
    assert_near(brightness_contrast(&histograms(&full_range())), 0., 1.03, 255.);
}

#[test]
fn nothing_to_measure_gives_valid_levels() {
    assert_eq!(brightness_contrast(&[[0; 256]; 3]), BrightnessContrast::IDENTITY);
    for level in [0u8, 1, 90, 254, 255] {
        let got = brightness_contrast(&histograms(&[[level; 3]]));
        assert!(got.in_black >= 0. && got.in_black + 2. <= got.in_white && got.in_white <= 255., "{level}: {got:?}");
        assert!((0.1..=9.99).contains(&got.gamma), "{level}: {got:?}");
    }
}
