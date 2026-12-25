//! Color Range › Highlights, Midtones and Shadows against the reference measurement (#26931):
//! selection levels 0..255 on an RGB 8-bit document. Outside the range the selection fades
//! along an S-curve over Fuzziness percent of the room beside the limit, not in a straight line
//! over a fixed number of levels.

use super::tone_range;

/// Default range and the Fuzziness of the measurement: (low, high, Fuzziness %).
const HIGHLIGHTS: (f32, f32, f32) = (190.0, 255.0, 20.0);
const SHADOWS: (f32, f32, f32) = (0.0, 65.0, 20.0);
const MIDTONES: (f32, f32, f32) = (105.0, 150.0, 40.0);

fn rgb(r: u8, g: u8, b: u8) -> [f32; 4] {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
}

fn gray(v: u8) -> [f32; 4] {
    rgb(v, v, v)
}

/// The selection level, 0..255, of one pixel.
fn level(px: [f32; 4], (lo, hi, fuzziness): (f32, f32, f32)) -> f32 {
    tone_range(&[px], lo, hi, fuzziness)[0] * 255.0
}

#[track_caller]
fn assert_grays(entry: (f32, f32, f32), measured: &[(u8, f32)], within: f32) {
    for &(v, want) in measured {
        let got = level(gray(v), entry);
        assert!((got - want).abs() <= within, "gray {v}: {got} vs reference {want}");
    }
}

#[test]
fn the_gray_ramp_fades_as_measured() {
    assert_grays(HIGHLIGHTS, &[(0, 0.0), (152, 0.0), (160, 22.0), (168, 90.0), (176, 186.0), (184, 243.0), (192, 255.0), (255, 255.0)], 2.0);
    assert_grays(SHADOWS, &[(0, 255.0), (64, 255.0), (72, 238.0), (80, 176.0), (88, 79.0), (96, 17.0), (104, 0.0), (255, 0.0)], 2.0);
    let below = [(0, 0.0), (48, 0.0), (64, 0.0), (72, 23.0), (80, 83.0), (88, 172.0), (96, 232.0), (104, 255.0)];
    let above = [(144, 255.0), (152, 254.0), (160, 226.0), (168, 161.0), (176, 73.0), (184, 18.0), (192, 0.0), (200, 0.0), (255, 0.0)];
    assert_grays(MIDTONES, &below, 2.0);
    assert_grays(MIDTONES, &above, 2.0);
}

#[test]
fn highlights_from_255_at_fuzziness_100_fade_over_the_whole_ramp() {
    let measured = [0.0, 1.0, 7.0, 17.0, 31.0, 49.0, 71.0, 97.0, 127.0, 158.0, 184.0, 206.0, 224.0, 238.0, 248.0, 254.0];
    let ramp: Vec<(u8, f32)> = (0u8..16).zip(measured).map(|(i, want)| (i * 16, want)).collect();
    assert_grays((255.0, 255.0, 100.0), &ramp, 2.0);
}

#[test]
fn colours_are_selected_by_their_tone_as_measured() {
    // (colour, Highlights, Midtones, Shadows)
    let measured = [
        (rgb(255, 0, 0), 0.0, 48.0, 213.0),
        (rgb(0, 255, 255), 213.0, 48.0, 0.0),
        (rgb(0, 128, 0), 0.0, 48.0, 213.0),
        (rgb(224, 172, 140), 243.0, 18.0, 0.0),
        (rgb(141, 85, 54), 0.0, 241.0, 8.0),
        (rgb(200, 50, 50), 0.0, 226.0, 22.0),
        (rgb(0, 255, 64), 8.0, 241.0, 0.0),
    ];
    for (px, highlights, midtones, shadows) in measured {
        for (name, entry, want) in [("Highlights", HIGHLIGHTS, highlights), ("Midtones", MIDTONES, midtones), ("Shadows", SHADOWS, shadows)] {
            let got = level(px, entry);
            assert!((got - want).abs() <= 5.0, "{name} of {px:?}: {got} vs reference {want}");
        }
    }
}

#[test]
fn fuzziness_0_keeps_hard_inclusive_limits() {
    // Every gray as the limit: the gray on the limit is in, its neighbour outside is out.
    for v in 1..=254u8 {
        let limit = f32::from(v);
        let highlights = (limit, 255.0, 0.0);
        assert_eq!((level(gray(v), highlights), level(gray(v - 1), highlights)), (255.0, 0.0), "Highlights from {v}");
        let shadows = (0.0, limit, 0.0);
        assert_eq!((level(gray(v), shadows), level(gray(v + 1), shadows)), (255.0, 0.0), "Shadows up to {v}");
    }
    let midtones = (64.0, 192.0, 0.0);
    assert_eq!([63, 64, 128, 192, 193].map(|v| level(gray(v), midtones)), [0.0, 255.0, 255.0, 255.0, 0.0]);
}

#[test]
fn the_range_itself_stays_fully_selected_at_any_fuzziness() {
    for fuzziness in [0.0, 1.0, 20.0, 40.0, 100.0] {
        for (lo, hi) in [(190.0, 255.0), (0.0, 65.0), (105.0, 150.0)] {
            for v in [lo, (lo + hi) / 2.0, hi] {
                assert_eq!(level(gray(v as u8), (lo, hi, fuzziness)), 255.0, "gray {v} in {lo}..={hi} at {fuzziness} %");
            }
        }
    }
}

#[test]
fn a_limit_with_no_room_beside_it_selects_everything() {
    let ramp: Vec<[f32; 4]> = (0..=255).map(gray).collect();
    for fuzziness in [0.0, 20.0, 100.0] {
        // Highlights from 0, Shadows up to 255, Midtones 0 to 255.
        let got = tone_range(&ramp, 0.0, 255.0, fuzziness);
        assert!(got.iter().all(|&c| c == 1.0), "at {fuzziness} %: {got:?}");
    }
    // No room on one side only: that end is in the range, and the other side still fades.
    for (lo, hi, end, fading) in [(0.0, 100.0, 0, 150), (100.0, 255.0, 255, 75)] {
        let got = tone_range(&ramp, lo, hi, 50.0);
        assert_eq!(got[end], 1.0, "gray {end} in {lo}..={hi}");
        assert!(got[fading] > 0.0 && got[fading] < 1.0, "gray {fading} beside {lo}..={hi}: {}", got[fading]);
    }
}

#[test]
fn more_fuzziness_never_selects_less_and_a_farther_tone_never_more() {
    let ramp: Vec<[f32; 4]> = (0..=255).map(gray).collect();
    for (lo, hi) in [(190.0, 255.0), (0.0, 65.0), (105.0, 150.0), (10.0, 250.0)] {
        let mut narrower = tone_range(&ramp, lo, hi, 0.0);
        for fuzziness in [5.0, 20.0, 40.0, 75.0, 100.0] {
            let wider = tone_range(&ramp, lo, hi, fuzziness);
            assert!(wider.iter().zip(&narrower).all(|(w, n)| w >= n), "{lo}..={hi} at {fuzziness} %");
            let low = lo as usize;
            let high = hi as usize;
            assert!(wider[..=low].windows(2).all(|p| p[0] <= p[1]), "below {lo} at {fuzziness} %");
            assert!(wider[high..].windows(2).all(|p| p[0] >= p[1]), "above {hi} at {fuzziness} %");
            narrower = wider;
        }
    }
}
