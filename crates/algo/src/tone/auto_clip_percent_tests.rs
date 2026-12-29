//! #28045: the share of samples Auto leaves out at the dark and at the light end can be set apart. Checked against the
//! five clip pairs measured on the issue's document (Enhance Per Channel Contrast, Blue channel), and on images with
//! nothing to stretch.

use super::{Kind, analyze, analyze_clipped, contrast_ends};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 340, y1: 120 };

/// (shadows %, highlights %) → Blue input (black, white), as measured. For 5.68 % at the highlight end the issue
/// accepts 140 and 145 until the exact rule is measured; today's rule gives 145.
/// A clip pair in percent and the Blue input black and white it gives (the white as the accepted range).
type Row = ((f64, f64), (f32, [f32; 2]));

const TABLE: [Row; 5] = [
    ((0.10, 0.10), (30.0, [150.0, 150.0])),
    ((4.00, 0.10), (34.0, [150.0, 150.0])),
    ((9.99, 0.10), (42.0, [150.0, 150.0])),
    ((9.99, 5.68), (42.0, [140.0, 145.0])),
    ((9.99, 9.99), (42.0, [135.0, 135.0])),
];

/// The issue's 340 x 120 document: 17 colour strips on top, 17 gray ones below with one brown among them.
fn document(sample: SampleType) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    for i in 0..17 {
        let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
        let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
        for (y, colour) in [(0, top), (60, bottom)] {
            let [r, g, b] = colour.map(|v| v as f32 / 255.0);
            s.fill_rect(Rect::new(i * 20, y, i * 20 + 20, y + 60), &[r, g, b, 1.0]);
        }
    }
    s
}

fn shares((shadows, highlights): (f64, f64)) -> [f64; 2] {
    [shadows / 100.0, highlights / 100.0]
}

/// The Blue row of Enhance Per Channel Contrast in levels.
fn blue_ends(s: &Surface, clip: [f64; 2]) -> (f32, f32) {
    let [_, _, [black, white, gamma]] = analyze_clipped(s, AREA, Kind::Tone, clip, &Interrupt::NONE).unwrap();
    assert_eq!(gamma, 1.0);
    (black * 255.0, white * 255.0)
}

/// Whether `got` is within one level of either accepted value (both are the same where only one is accepted).
fn within_one_level(got: f32, accepted: [f32; 2]) -> bool {
    accepted.iter().any(|value| (got - value).abs() <= 1.0)
}

/// Between the two accepted values is not near either: 142 and 143 fail for 140 and 145, 141 and 144 pass.
#[test]
fn within_one_level_checks_each_accepted_value() {
    for got in [139.0, 141.0, 144.0, 146.0, 140.0, 145.0] {
        assert!(within_one_level(got, [140.0, 145.0]), "{got}");
    }
    for got in [138.0, 142.0, 143.0, 147.0] {
        assert!(!within_one_level(got, [140.0, 145.0]), "{got}");
    }
}

#[test]
fn the_five_measured_clip_pairs_at_8_and_16_bit() {
    for sample in [SampleType::U8, SampleType::U16] {
        let s = document(sample);
        for (clip, (black, white)) in TABLE {
            let (got_black, got_white) = blue_ends(&s, shares(clip));
            assert!(within_one_level(got_black, [black, black]), "{sample:?} {clip:?}: black {got_black}, measured {black}");
            assert!(within_one_level(got_white, white), "{sample:?} {clip:?}: white {got_white}, measured {white:?}");
        }
    }
}

/// The dialog's path (#34508) counts one channel's histogram with `contrast_ends`: it gives the same table.
#[test]
fn contrast_ends_of_the_blue_histogram_give_the_same_table() {
    let mut blue = [0u32; 256];
    for i in 0..17 {
        blue[(30 + 4 * i) as usize] += 1200;
        blue[if i == 8 { 100 } else { (70 + 5 * i) as usize }] += 1200;
    }
    for (clip, (black, white)) in TABLE {
        let (got_black, got_white) = contrast_ends(&[blue], shares(clip)).unwrap();
        assert!(within_one_level(got_black, [black, black]), "{clip:?}: black {got_black}");
        assert!(within_one_level(got_white, white), "{clip:?}: white {got_white}");
    }
}

/// A clip that is a whole number of samples leaves all of them out: 1.13 % of 10,000 samples is 113, though
/// 10,000 x 0.0113 is 112.99... in floating point. 113 samples at level 20, 5,000 at 80 and 4,887 at 220: the black
/// moves to 80. 1.12 % keeps it at 20.
#[test]
fn a_clip_of_a_whole_number_of_samples_leaves_all_of_them_out() {
    let mut histogram = [0u32; 256];
    (histogram[20], histogram[80], histogram[220]) = (113, 5000, 4887);
    let percent = |value: f64| (value * 100.0).round() / 100.0 / 100.0;
    assert_eq!(contrast_ends(&[histogram], [percent(1.13), 0.0]), Some((80.0, 220.0)));
    assert_eq!(contrast_ends(&[histogram], [percent(1.12), 0.0]), Some((20.0, 220.0)));
    // The light end likewise: 4,887 at 220 is 48.87 %, beyond the range, so 1.13 % of a mirrored histogram.
    let mirrored: [u32; 256] = std::array::from_fn(|level| histogram[255 - level]);
    assert_eq!(contrast_ends(&[mirrored], [0.0, percent(1.13)]), Some((35.0, 175.0)));
}

/// A whole count within floating-point error is that count, and a real fraction still rounds down, however close to the
/// next count: 9.99 % of 10,001,001 samples is 999,099.9999.
#[test]
fn clip_count_rounds_only_floating_point_error_up() {
    use super::clip_count;
    let percent = |value: f64| (value * 100.0).round() / 100.0 / 100.0;
    assert_eq!(clip_count(10_000, percent(1.13)), 113);
    assert_eq!(clip_count(10_000, percent(1.12)), 112);
    assert_eq!(clip_count(10_001_001, percent(9.99)), 999_099);
    assert_eq!(clip_count(10_001_001, 0.0), 0);
    assert_eq!(clip_count(10_001_001, 1.0), 10_001_001);
    assert_eq!(clip_count(100, f64::NAN), 0);
}

/// Without a clip of their own the Auto kinds keep 0.1 % at both ends: their results don't change.
#[test]
fn the_default_clip_keeps_every_kind_as_it_was() {
    let s = document(SampleType::U8);
    for kind in [Kind::Tone, Kind::Contrast, Kind::Color, Kind::DarkLight] {
        let before = analyze(&s, AREA, kind, &Interrupt::NONE).unwrap();
        assert_eq!(analyze_clipped(&s, AREA, kind, [0.001; 2], &Interrupt::NONE).unwrap(), before, "{kind:?}");
    }
}

/// The highlight clip moves only the white and the shadow clip only the black.
#[test]
fn each_end_takes_its_own_clip() {
    let s = document(SampleType::U8);
    let (black, white) = blue_ends(&s, [0.0999, 0.001]);
    assert_eq!((black.round(), white.round()), (42.0, 150.0));
    let (black, white) = blue_ends(&s, [0.001, 0.0999]);
    assert_eq!((black.round(), white.round()), (30.0, 135.0));
}

/// An empty image and a one-colour one give valid rows at both ends of the range, for every kind.
#[test]
fn empty_and_one_colour_images_give_valid_rows() {
    let empty = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let mut flat = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    flat.fill_rect(AREA, &[0.4, 0.5, 0.6, 1.0]);
    for s in [&empty, &flat] {
        for clip in [[0.0; 2], [0.0999; 2]] {
            for kind in [Kind::Tone, Kind::Contrast, Kind::Color, Kind::DarkLight] {
                for [black, white, gamma] in analyze_clipped(s, AREA, kind, clip, &Interrupt::NONE).unwrap() {
                    assert!(black.is_finite() && white.is_finite() && gamma.is_finite(), "{kind:?} {clip:?}");
                    assert!((0.0..=1.0).contains(&black) && (0.0..=1.0).contains(&white) && black < white, "{kind:?} {clip:?}: {black} {white}");
                }
            }
        }
    }
}
