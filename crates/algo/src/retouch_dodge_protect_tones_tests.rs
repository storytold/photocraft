//! Dodge with Protect Tones on gives the results measured in the reference (#12680).

use super::{ToneRange, dodge_burn};

const GREYS: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
const COLOURS: [[u8; 3]; 9] =
    [[200, 40, 40], [40, 160, 60], [40, 60, 200], [220, 170, 140], [230, 200, 40], [90, 50, 30], [180, 200, 230], [128, 64, 192], [255, 0, 0]];

/// Range, exposure, and what one hard dab makes of `GREYS` and `COLOURS` in an 8-bit RGB document.
type Row = (ToneRange, f32, [u8; 9], [[u8; 3]; 9]);
const MEASURED: [Row; 6] = [
    (
        ToneRange::Shadows,
        0.5,
        [0, 38, 73, 104, 133, 162, 193, 224, 255],
        [[200, 48, 48], [48, 162, 67], [48, 67, 200], [220, 173, 144], [230, 201, 48], [99, 57, 36], [181, 201, 230], [133, 73, 193], [255, 0, 0]],
    ),
    (
        ToneRange::Shadows,
        1.0,
        [0, 45, 83, 113, 139, 164, 193, 224, 255],
        [[201, 55, 55], [55, 164, 73], [55, 73, 201], [220, 175, 148], [230, 202, 55], [108, 64, 42], [182, 201, 230], [138, 83, 193], [255, 0, 0]],
    ),
    (
        ToneRange::Midtones,
        0.5,
        [0, 34, 71, 110, 145, 177, 204, 230, 255],
        [[210, 43, 43], [43, 177, 65], [43, 64, 210], [226, 183, 158], [235, 204, 43], [102, 55, 32], [194, 210, 235], [138, 71, 204], [255, 0, 0]],
    ),
    (
        ToneRange::Midtones,
        1.0,
        [0, 35, 78, 123, 163, 193, 216, 235, 255],
        [[221, 46, 46], [46, 193, 70], [46, 68, 221], [233, 197, 175], [239, 209, 46], [115, 60, 33], [208, 220, 239], [147, 78, 216], [255, 0, 0]],
    ),
    (
        ToneRange::Highlights,
        0.5,
        [0, 32, 65, 106, 153, 197, 239, 255, 255],
        [[249, 40, 40], [40, 197, 66], [40, 66, 249], [255, 193, 157], [255, 220, 35], [98, 53, 30], [198, 221, 255], [152, 65, 239], [255, 0, 0]],
    ),
    (
        ToneRange::Highlights,
        1.0,
        [0, 32, 67, 117, 177, 233, 255, 255, 254],
        [[255, 34, 34], [40, 233, 72], [34, 61, 255], [255, 192, 154], [255, 219, 29], [106, 55, 30], [197, 220, 255], [157, 59, 255], [254, 0, 0]],
    ),
];

#[test]
fn one_dab_matches_the_measured_greys_and_colours() {
    for (range, e, greys, colours) in MEASURED {
        let samples = GREYS.map(|v| [v; 3]).into_iter().zip(greys.map(|v| [v; 3])).chain(COLOURS.into_iter().zip(colours));
        for (from, want) in samples {
            let got = dodge_burn(from.map(|v| f32::from(v) / 255.0), e, range, false, true).map(|v| (v * 255.0).round());
            assert!(got.iter().zip(want).all(|(g, w)| (g - f32::from(w)).abs() <= 2.0), "{range:?} {e}: {from:?} gave {got:?}, measured {want:?}");
        }
    }
    let light = dodge_burn([128.0 / 255.0; 3], 0.1, ToneRange::Midtones, false, true)[0] * 255.0;
    assert!((light - 132.0).abs() <= 1.0, "10 % on grey 128 gave {light}, measured 132");
}

#[test]
fn tones_stay_in_order_and_black_and_white_stay_at_every_exposure() {
    for range in [ToneRange::Shadows, ToneRange::Midtones, ToneRange::Highlights] {
        for e in 1..=100 {
            let dodge = |i: i32| dodge_burn([i as f32 / 255.0; 3], e as f32 / 100.0, range, false, true)[0];
            assert_eq!((dodge(0), dodge(255)), (0.0, 1.0), "{range:?} {e} %");
            assert!((0..255).all(|i| dodge(i) <= dodge(i + 1)), "{range:?} {e} %: a lighter grey ended darker");
        }
    }
}
