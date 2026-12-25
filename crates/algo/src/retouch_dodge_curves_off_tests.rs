//! #12679: Dodge with Protect Tones off follows the reference's measured one-dab results (8-bit RGB).

use super::{ToneRange, dodge_curve, tone_curve};

/// One Dodge dab with Protect Tones off, in 8-bit levels.
fn dodge(c: [u8; 3], exposure: u8, range: ToneRange) -> [f32; 3] {
    c.map(|v| dodge_curve(f32::from(v) / 255.0, f32::from(exposure) / 100.0, range) * 255.0)
}

#[test]
fn unprotected_dodge_matches_the_measured_dabs() {
    // The grey bands and, as the last triple, the skin tone 220,170,140, measured with a 40 px hard tip.
    const INPUT: [[u8; 3]; 4] = [[0, 32, 64], [96, 128, 160], [192, 224, 255], [220, 170, 140]];
    let rows: [(ToneRange, u8, [[u8; 3]; 4]); 6] = [
        (ToneRange::Shadows, 50, [[25, 54, 83], [112, 141, 169], [198, 227, 255], [224, 178, 151]]),
        (ToneRange::Shadows, 100, [[50, 76, 102], [127, 153, 179], [205, 230, 255], [227, 187, 163]]),
        (ToneRange::Midtones, 50, [[0, 43, 77], [108, 138, 168], [198, 227, 255], [223, 177, 150]]),
        (ToneRange::Midtones, 100, [[0, 54, 89], [120, 149, 176], [203, 230, 255], [227, 185, 159]]),
        (ToneRange::Highlights, 50, [[0, 35, 70], [106, 141, 177], [212, 248, 255], [243, 188, 155]]),
        (ToneRange::Highlights, 100, [[0, 39, 79], [119, 159, 199], [238, 255, 255], [255, 211, 174]]),
    ];
    for (range, exposure, want) in rows {
        for (from, want) in INPUT.into_iter().zip(want) {
            let got = dodge(from, exposure, range);
            assert!(got.iter().zip(want).all(|(g, w)| (g - f32::from(w)).abs() <= 2.0), "{range:?} {exposure} %, {from:?}: got {got:?}, expected {want:?}");
        }
    }
}

#[test]
fn unprotected_dodge_keeps_tones_in_order_and_grows_with_exposure() {
    for range in [ToneRange::Shadows, ToneRange::Midtones, ToneRange::Highlights] {
        let mut last_mid = 128.0;
        for exposure in 1..=100 {
            let mut last = 0.0;
            for v in 0..=255 {
                let got = dodge([v; 3], exposure, range)[0];
                assert!(got >= last && got >= f32::from(v) - 1e-3, "{range:?} {exposure} %: {v} gives {got} after {last}");
                last = got;
            }
            assert_eq!(last, 255.0, "{range:?} {exposure} %: white stays white");
            let mid = dodge([128; 3], exposure, range)[0];
            assert!(mid > last_mid, "{range:?} {exposure} %: mid grey gives {mid} after {last_mid}");
            last_mid = mid;
        }
    }
}

/// The other formats weren't measured: `dodge_burn` keeps the tool's own curve there, so the
/// measured curve differs from it, and the 8-bit Dodge alone is the one that switches.
#[test]
fn dodge_burn_keeps_the_tools_own_curve() {
    use super::dodge_burn;
    for range in [ToneRange::Shadows, ToneRange::Midtones, ToneRange::Highlights] {
        for burn in [false, true] {
            for exposure in [0.01, 0.25, 0.5, 1.0] {
                for v in [0.0, 0.2, 0.5, 0.8, 1.0, 1.5] {
                    let got = dodge_burn([v; 3], exposure, range, burn, false);
                    assert_eq!(got, [tone_curve(v, exposure, range, burn); 3], "{range:?} burn={burn} {exposure}: {v}");
                }
            }
        }
    }
    assert!((dodge_curve(0.0, 1.0, ToneRange::Shadows) - tone_curve(0.0, 1.0, ToneRange::Shadows, false)).abs() > 0.1);
}
