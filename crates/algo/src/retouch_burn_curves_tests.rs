//! #12659: Burn with Protect Tones off follows the reference's measured one-dab results.

use super::{ToneRange, dodge_burn};

const RANGES: [ToneRange; 3] = [ToneRange::Shadows, ToneRange::Midtones, ToneRange::Highlights];

/// One Burn dab with Protect Tones off, in 8-bit levels.
fn burn(c: [u8; 3], exposure: u8, range: ToneRange) -> [f32; 3] {
    dodge_burn(c.map(|v| f32::from(v) / 255.0), f32::from(exposure) / 100.0, range, true, false).map(|v| v * 255.0)
}

#[test]
fn unprotected_burn_matches_the_measured_dabs() {
    // The grey bands and, as the last triple, the skin tone 220,170,140, measured with a 40 px hard tip.
    const INPUT: [[u8; 3]; 4] = [[0, 32, 64], [96, 128, 160], [192, 224, 255], [220, 170, 140]];
    let rows: [(ToneRange, u8, [[u8; 3]; 4]); 6] = [
        (ToneRange::Shadows, 50, [[0, 8, 44], [79, 115, 150], [186, 221, 255], [217, 161, 128]]),
        (ToneRange::Shadows, 100, [[0, 0, 18], [58, 98, 137], [177, 217, 255], [212, 150, 112]]),
        (ToneRange::Midtones, 50, [[0, 27, 55], [84, 115, 148], [183, 219, 255], [214, 159, 128]]),
        (ToneRange::Midtones, 100, [[0, 21, 45], [72, 103, 136], [174, 213, 255], [208, 148, 115]]),
        (ToneRange::Highlights, 50, [[0, 29, 58], [87, 115, 144], [173, 202, 230], [198, 153, 126]]),
        (ToneRange::Highlights, 100, [[0, 26, 51], [77, 103, 129], [154, 180, 205], [177, 137, 113]]),
    ];
    for (range, exposure, want) in rows {
        for (from, want) in INPUT.into_iter().zip(want) {
            let got = burn(from, exposure, range);
            assert!(got.iter().zip(want).all(|(g, w)| (g - f32::from(w)).abs() <= 2.0), "{range:?} {exposure} %, {from:?}: got {got:?}, expected {want:?}");
        }
    }
}

#[test]
fn unprotected_burn_keeps_tones_in_order_at_every_exposure() {
    for range in RANGES {
        for exposure in 1..=100 {
            let mut last = 0.0;
            for v in 0..=255 {
                let got = burn([v; 3], exposure, range)[0];
                assert!(got >= last && got <= f32::from(v) + 1e-3, "{range:?} {exposure} %: {v} gives {got} after {last}");
                last = got;
            }
        }
    }
}
