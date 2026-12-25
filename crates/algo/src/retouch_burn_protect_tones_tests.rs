//! Burn with Protect Tones on gives the results measured in the reference (#12663).

use super::{ToneRange, dodge_burn};

const GREYS: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
const COLOURS: [[u8; 3]; 9] =
    [[200, 40, 40], [40, 160, 60], [40, 60, 200], [220, 170, 140], [230, 200, 40], [90, 50, 30], [180, 200, 230], [128, 64, 192], [255, 0, 0]];

/// Range, exposure, and what one hard dab leaves of `GREYS` and `COLOURS` in an 8-bit RGB document.
type Row = (ToneRange, f32, [u8; 9], [[u8; 3]; 9]);
const MEASURED: [Row; 6] = [
    (
        ToneRange::Shadows,
        0.5,
        [0, 19, 45, 79, 117, 156, 191, 224, 255],
        [[199, 25, 25], [25, 156, 47], [25, 47, 199], [220, 165, 132], [230, 198, 25], [72, 36, 18], [178, 199, 230], [118, 45, 191], [255, 0, 0]],
    ),
    (
        ToneRange::Shadows,
        1.0,
        [0, 6, 27, 63, 107, 151, 190, 224, 255],
        [[199, 10, 10], [10, 151, 33], [10, 33, 199], [220, 160, 124], [230, 195, 10], [55, 22, 5], [176, 198, 230], [108, 27, 190], [255, 0, 0]],
    ),
    (
        ToneRange::Midtones,
        0.5,
        [0, 30, 57, 82, 111, 143, 180, 218, 255],
        [[190, 37, 37], [37, 143, 55], [37, 56, 190], [214, 157, 122], [225, 196, 37], [78, 45, 28], [166, 190, 225], [118, 57, 180], [255, 0, 0]],
    ),
    (
        ToneRange::Midtones,
        1.0,
        [0, 29, 50, 69, 93, 127, 168, 213, 255],
        [[179, 34, 34], [34, 127, 50], [34, 52, 179], [207, 143, 105], [221, 191, 34], [65, 40, 27], [152, 180, 221], [109, 50, 168], [255, 0, 0]],
    ),
    (
        ToneRange::Highlights,
        0.5,
        [0, 32, 63, 92, 118, 145, 173, 202, 229],
        [[180, 40, 40], [40, 145, 58], [40, 58, 180], [198, 154, 128], [207, 181, 40], [87, 49, 30], [163, 180, 207], [118, 63, 173], [229, 0, 0]],
    ),
    (
        ToneRange::Highlights,
        1.0,
        [0, 32, 63, 88, 108, 131, 155, 180, 204],
        [[161, 40, 40], [40, 131, 55], [40, 55, 161], [176, 139, 116], [184, 162, 40], [84, 48, 30], [146, 161, 184], [109, 63, 155], [204, 0, 0]],
    ),
];

#[test]
fn one_dab_matches_the_measured_greys_and_colours() {
    for (range, e, greys, colours) in MEASURED {
        let samples = GREYS.map(|v| [v; 3]).into_iter().zip(greys.map(|v| [v; 3])).chain(COLOURS.into_iter().zip(colours));
        for (from, want) in samples {
            let got = dodge_burn(from.map(|v| f32::from(v) / 255.0), e, range, true, true).map(|v| (v * 255.0).round());
            assert!(got.iter().zip(want).all(|(g, w)| (g - f32::from(w)).abs() <= 2.0), "{range:?} {e}: {from:?} gave {got:?}, measured {want:?}");
        }
    }
}

#[test]
fn tones_stay_in_order_and_black_stays_black_at_every_exposure() {
    for range in [ToneRange::Shadows, ToneRange::Midtones, ToneRange::Highlights] {
        for e in 1..=100 {
            let burn = |i: i32| dodge_burn([i as f32 / 255.0; 3], e as f32 / 100.0, range, true, true)[0];
            assert_eq!(burn(0), 0.0, "{range:?} {e} %");
            assert!((0..255).all(|i| burn(i) <= burn(i + 1)), "{range:?} {e} %: a lighter grey ended darker");
        }
    }
}
