//! #28046: Auto aims the ends it finds at target colours. The targets widen the input levels and the output levels stay
//! 0 and 255. Checked against the issue's document (Enhance Per Channel Contrast, Clip 0.10 % at both ends, Shadows
//! (20,30,40), Highlights (240,230,220)), and on targets and images the issue did not measure.

use super::{Kind, NO_TARGETS, aim_ends, analyze_clipped};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 340, y1: 120 };
const SHADOWS: [f32; 3] = [20., 30., 40.];
const HIGHLIGHTS: [f32; 3] = [240., 230., 220.];

/// The issue's 340 x 120 document: 17 colour strips on top, 17 gray ones below with one brown among them.
fn document(sample: SampleType) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    for i in 0..17 {
        let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
        let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
        for (y, colour) in [(0, top), (60, bottom)] {
            let [r, g, b] = colour.map(|v| v as f32 / 255.);
            s.fill_rect(Rect::new(i * 20, y, i * 20 + 20, y + 60), &[r, g, b, 1.]);
        }
    }
    s
}

/// Channel `c`'s shadow and highlight targets, 0..=1.
fn targets(c: usize) -> [f32; 2] {
    [SHADOWS[c] / 255., HIGHLIGHTS[c] / 255.]
}

/// The input black and white of each channel in levels, Enhance Per Channel Contrast aimed at the issue's targets.
fn aimed_inputs(s: &Surface) -> [(f32, f32); 3] {
    let rows = analyze_clipped(s, AREA, Kind::Tone, [0.001; 2], &Interrupt::NONE).unwrap();
    [0, 1, 2].map(|c| {
        let [black, white, _] = rows[c];
        let (black, white) = aim_ends((black, white), targets(c));
        (black * 255., white * 255.)
    })
}

/// Levels with output 0 / 255 and gamma 1: a sample of `v` levels through the inputs `black` and `white`.
fn through((black, white): (f32, f32), v: f32) -> f32 {
    ((v - black) / (white - black) * 255.).clamp(0., 255.)
}

#[test]
fn the_measured_document_at_8_and_16_bit() {
    for sample in [SampleType::U8, SampleType::U16] {
        let [red, green, blue] = aimed_inputs(&document(sample));
        // Measured: Red 51 / 163. Calculated in the issue with the same line: Green 35 / 163, Blue 3 / 173.
        assert!((red.0 - 51.).abs() <= 1. && (red.1 - 163.).abs() <= 1., "{sample:?} red {red:?}");
        assert!((green.0 - 35.).abs() <= 1. && (green.1 - 163.).abs() <= 1., "{sample:?} green {green:?}");
        assert!((blue.0 - 3.).abs() <= 1. && (blue.1 - 173.).abs() <= 1., "{sample:?} blue {blue:?}");
        // Top strip 0 (60,50,30) becomes (20,30,41); the red of top strip 16 (156) becomes 239.
        let strip0 = [through(red, 60.), through(green, 50.), through(blue, 30.)];
        for (got, want) in strip0.iter().zip([20., 30., 41.]) {
            assert!((got - want).abs() <= 2., "{sample:?} strip 0 {strip0:?}");
        }
        let strip16 = through(red, 156.);
        assert!((strip16 - 239.).abs() <= 2., "{sample:?} strip 16 red {strip16}");
    }
}

/// Black and white as targets are no targets: the ends come back exactly, so Auto gives today's results.
#[test]
fn black_and_white_targets_change_nothing() {
    for ends in [(30. / 255., 150. / 255.), (0., 1.), (0.2, 0.2), (0.7, 0.3)] {
        assert_eq!(aim_ends(ends, NO_TARGETS), ends);
    }
}

/// Any pair of targets gives inputs inside 0..=1 with the white at least two levels above the black, also a shadow
/// target lighter than the highlight target, targets the line can't reach and values that are no number.
#[test]
fn any_targets_give_valid_inputs() {
    let probes = [0., 0.01, 0.2, 0.5, 0.8, 0.99, 1., -1., 2., f32::NAN, f32::INFINITY];
    let ends = [(30. / 255., 150. / 255.), (0., 1.), (0., 2. / 255.), (253. / 255., 1.), (100. / 255., 101. / 255.)];
    for (black, white) in ends {
        for shadow in probes {
            for highlight in probes {
                let (b, w) = aim_ends((black, white), [shadow, highlight]);
                assert!(b.is_finite() && w.is_finite(), "{black} {white} {shadow} {highlight}: {b} {w}");
                assert!((0. ..=1.).contains(&b) && (0. ..=1.).contains(&w), "{black} {white} {shadow} {highlight}: {b} {w}");
                // Without targets the ends come back as given, a one-level range included.
                let gap = if [shadow, highlight] == NO_TARGETS { 1. / 255. } else { 2. / 255. };
                assert!(w - b >= gap - 1e-6, "{black} {white} {shadow} {highlight}: {b} {w}");
            }
        }
    }
}

/// A highlight target at or below the shadow target leaves the channel alone (0 and 1): the limit of a line that
/// flattens, since input levels can't reverse it.
#[test]
fn a_reversed_or_flat_pair_leaves_the_channel_alone() {
    assert_eq!(aim_ends((0.2, 0.6), [0.8, 0.3]), (0., 1.));
    assert_eq!(aim_ends((0.2, 0.6), [0.5, 0.5]), (0., 1.));
}

/// Where the line leaves 0..=255 the input stops there: a light shadow target on a channel that starts at 2.
#[test]
fn an_input_past_the_range_stops_at_its_end() {
    let (black, white) = aim_ends((2. / 255., 200. / 255.), [100. / 255., 1.]);
    assert_eq!(black, 0.);
    assert!(white > 200. / 255. - 1e-6 && white <= 1., "{white}");
}

/// An empty image and a one-colour one give valid inputs with the targets, at 8 and 16 bit.
#[test]
fn empty_and_one_colour_images_give_valid_inputs() {
    for sample in [SampleType::U8, SampleType::U16] {
        let empty = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        let mut flat = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        flat.fill_rect(AREA, &[0.4, 0.5, 0.6, 1.]);
        for s in [&empty, &flat] {
            for (black, white) in aimed_inputs(s) {
                assert!(black.is_finite() && white.is_finite(), "{sample:?}: {black} {white}");
                assert!((0. ..=255.).contains(&black) && (0. ..=255.).contains(&white) && black < white, "{sample:?}: {black} {white}");
            }
        }
    }
}
