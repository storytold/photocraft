//! #14741: a colour range's Saturation multiplies the Master Saturation's factor instead of
//! adding to it.

use super::*;

fn hue_sat(master: f32, reds: f32) -> Adjustment {
    let mut ranges = HueRange::defaults();
    ranges[0].saturation = reds;
    Adjustment::HueSaturation { hue: 0.0, saturation: master, lightness: 0.0, colorize: false, ranges, inactive: None }
}

fn run(adj: &Adjustment, c: [f32; 3], depth: SampleType) -> [f32; 3] {
    let mut b = Buffer::filled(crate::Rect::new(0, 0, 1, 1), [c[0], c[1], c[2], 1.0]);
    apply_depth(adj, &mut b, Transfer::Gamma(1.0), Some(depth));
    [b.px[0][0], b.px[0][1], b.px[0][2]]
}

fn levels(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| (v * 255.0).round())
}

fn within(got: [f32; 3], want: [f32; 3], tolerance: f32) -> bool {
    levels(got).iter().zip(levels(want)).all(|(g, w)| (g - w).abs() <= tolerance)
}

/// The reference application, measured: Master -50 with Reds -50 turns (255, 0, 0) into
/// (159, 95, 95), a quarter of red's saturation. Adding the two made -100 and grey.
#[test]
fn master_and_reds_minus_fifty_keep_a_quarter_of_red() {
    let got = run(&hue_sat(-50.0, -50.0), [1.0, 0.0, 0.0], SampleType::U8);
    let want = [159.0, 95.0, 95.0].map(|v| v / 255.0);
    assert!(within(got, want, 1.0), "{:?}", levels(got));
}

/// The 72-hue ramp of the measurement at HSL saturation 100 % and 50 %: no Reds cell turns grey,
/// and away from the range's fades every cell has master × range of its saturation.
#[test]
fn ramp_cells_take_the_product_of_both_factors() {
    let adj = hue_sat(-50.0, -50.0);
    for s in [1.0, 0.5] {
        for step in 0..72 {
            let deg = step as f32 * 5.0;
            let c = hsl_to_rgb(deg / 360.0, s, 0.5);
            let got = run(&adj, c, SampleType::U8);
            let from_red = deg.min(360.0 - deg);
            if from_red < 45.0 {
                let chroma = got[0].max(got[1]).max(got[2]) - got[0].min(got[1]).min(got[2]);
                assert!(chroma * 255.0 >= 8.0, "hue {deg} at {s}: {:?} is grey", levels(got));
            }
            let factor = match from_red {
                d if d <= 15.0 => 0.25,
                d if d >= 45.0 => 0.5,
                _ => continue,
            };
            let want = hsl_to_rgb(deg / 360.0, s * factor, 0.5);
            assert!(within(got, want, 2.0), "hue {deg} at {s}: {:?}, want {:?}", levels(got), levels(want));
        }
    }
}

/// Raised and mixed settings combine as the same factors applied in turn: +50 doubles the
/// saturation, -50 halves it, +25 multiplies it by 4/3.
#[test]
fn raised_and_mixed_settings_multiply_their_factors() {
    let red = |s: f32| hsl_to_rgb(0.0, s, 0.5);
    for (master, reds, s, want) in
        [(50.0, -50.0, 0.4, 0.4), (-50.0, 50.0, 0.4, 0.4), (25.0, 25.0, 0.3, 0.3 * 16.0 / 9.0), (50.0, 50.0, 0.4, 1.0), (-100.0, 50.0, 0.4, 0.0)]
    {
        let got = run(&hue_sat(master, reds), red(s), SampleType::U8);
        assert!(within(got, red(want), 1.0), "master {master}, reds {reds}: {:?}, want {:?}", levels(got), levels(red(want)));
    }
}

/// 32 bits scale the chroma by the product of their own factors: a quarter of red's chroma for
/// -50 twice, and Reds -50 halves what Master +50 (510/256) or +100 (32767/256) alone gives.
#[test]
fn thirty_two_bits_multiply_too() {
    let chroma = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    for (master, reds, want) in [(-50.0, -50.0, 0.25), (50.0, -50.0, 255.0 / 256.0), (100.0, -50.0, 32767.0 / 512.0)] {
        let got = run(&hue_sat(master, reds), [1.0, 0.0, 0.0], SampleType::F32);
        assert!((chroma(got) - want).abs() < 1e-3 * want, "master {master}, reds {reds}: {got:?}, chroma {want}");
        assert!(got[1..].iter().all(|v| (v - (1.0 - want) / 2.0).abs() < 1e-3 * want.max(1.0)), "{got:?}");
    }
}

/// A range alone reaches the saturation step as a master of the same value does, bit for bit, on
/// a colour inside the range: one setting alone is untouched by the change.
#[test]
fn one_setting_alone_passes_through_unchanged() {
    let c = hsl_to_rgb(2.0 / 360.0, 0.6, 0.45);
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for v in (-20..=20).map(|k| k as f32 * 5.0).chain([99.5, 99.9, -99.9]) {
            let range = run(&hue_sat(0.0, v), c, depth).map(f32::to_bits);
            let master = run(&hue_sat(v, 0.0), c, depth).map(f32::to_bits);
            assert_eq!(range, master, "{depth:?}, {v}");
        }
    }
}

/// Ranges that overlap add the changes their saturations make to the saturation's factor, not
/// their amounts: Cyans +89 and Blues -92 over the same hues scale a dull blue's saturation about
/// 8 times, where adding the amounts gave -3 and left it almost as it was. The colours are
/// Photoshop's merged image of psd-tools' adjustments/huesaturation_saturation_rgb.psd.
#[test]
fn overlapping_ranges_add_their_saturation_factors() {
    let mut ranges = HueRange::defaults();
    for (range, saturation) in ranges[3..5].iter_mut().zip([89.0, -92.0]) {
        *range = HueRange { hue: 0.0, saturation, lightness: 0.0, bounds: [188.0, 195.0, 286.0, 294.0] };
    }
    let adj = Adjustment::HueSaturation { hue: 0.0, saturation: 0.0, lightness: 0.0, colorize: false, ranges, inactive: None };
    for (input, want) in [([117.0, 132.0, 155.0], [17.0, 111.0, 255.0]), ([72.0, 76.0, 94.0], [0.0, 30.0, 166.0])] {
        let got = run(&adj, input.map(|v| v / 255.0), SampleType::U8);
        assert!(within(got, want.map(|v| v / 255.0), 1.0), "{input:?}: {:?}, want {want:?}", levels(got));
    }
}

/// A +100 range counts as a large but limited factor where it adds to others: fading in over a
/// -61 range under a -97 master, it raises pale greens only slightly. The settings and colours
/// are "Hue/Saturation 3" of psd-tools' adjustments/huesaturation_rgb.psd and Photoshop's merged
/// image there.
#[test]
fn a_full_range_adds_a_limited_factor_over_others() {
    let mut ranges = HueRange::defaults();
    for (i, saturation, bounds) in [(3, -61.0, [-81.0, 46.0, 107.0, 147.0]), (5, 100.0, [82.0, 133.0, 151.0, 171.0])] {
        ranges[i] = HueRange { hue: 0.0, saturation, lightness: 0.0, bounds };
    }
    let adj = Adjustment::HueSaturation { hue: 0.0, saturation: -97.0, lightness: 0.0, colorize: false, ranges, inactive: None };
    for (input, want) in [([224.0, 232.0, 222.0], [221.0, 237.0, 217.0]), ([218.0, 229.0, 219.0], [205.0, 242.0, 208.0])] {
        let got = run(&adj, input.map(|v| v / 255.0), SampleType::U8);
        assert!(within(got, want.map(|v| v / 255.0), 1.5), "{input:?}: {:?}, want {want:?}", levels(got));
    }
}

/// The saturation factor a hue-range table row stores, as the compositor reads it back.
fn table_factor(s: f32) -> f32 {
    if s > 0.0 { 1.0 / (1.0 - s).max(1.0 / 512.0) } else { 1.0 + s }
}

/// The table row nearest `deg`.
fn row(deg: f32) -> usize {
    (deg / 360.0 * (LUT_SIZE - 1) as f32).round() as usize
}

/// A range near +100 has a lower limit in its fade than where it covers fully. The factor rises
/// from one to the other, with no step at the range's full edge.
#[test]
fn a_full_range_fades_into_its_factor_without_a_step() {
    let mut ranges = HueRange::defaults();
    ranges[0].saturation = 100.0;
    let table = hue_range_tables(&ranges, Some(SampleType::U8))[1].clone();
    for (k, pair) in table.windows(2).enumerate() {
        let (a, b) = (table_factor(pair[0]), table_factor(pair[1]));
        assert!((a - b).abs() < 32.0, "row {k}: {a} then {b}");
    }
}

/// Ranges that add past the +100 limit keep their sum: two +99 ranges over the same hues are
/// 100 times each, 199 together, not the compositor's full 512. Not measured; the sum's own
/// value, so it doesn't jump where the sum crosses the limit.
#[test]
fn overlapping_ranges_past_the_limit_keep_their_summed_factor() {
    let mut ranges = HueRange::defaults();
    for range in &mut ranges[3..5] {
        *range = HueRange { hue: 0.0, saturation: 99.0, lightness: 0.0, bounds: [188.0, 195.0, 286.0, 294.0] };
    }
    let factor = table_factor(hue_range_tables(&ranges, Some(SampleType::U8))[1][row(240.0)]);
    assert!((factor - 199.0).abs() < 0.5, "{factor}");
}

/// A 32-bit document scales a range's saturation in its own steps, and nothing shows how ranges
/// combine there, so they still add as amounts: two +99 ranges over the same hues store 1.98.
#[test]
fn thirty_two_bit_ranges_still_add_their_amounts() {
    let mut ranges = HueRange::defaults();
    for range in &mut ranges[3..5] {
        *range = HueRange { hue: 0.0, saturation: 99.0, lightness: 0.0, bounds: [188.0, 195.0, 286.0, 294.0] };
    }
    let stored = hue_range_tables(&ranges, Some(SampleType::F32))[1][row(240.0)];
    assert!((stored - 1.98).abs() < 1e-5, "{stored}");
}

/// Raising another range's saturation never lowers the saturation where the two overlap:
/// Magentas +10 over the fade of Reds +100 only adds to it.
#[test]
fn raising_an_overlapping_range_never_lowers_saturation() {
    let mut ranges = HueRange::defaults();
    ranges[0].saturation = 100.0;
    let alone = hue_range_tables(&ranges, Some(SampleType::U8))[1].clone();
    ranges[5].saturation = 10.0;
    let both = hue_range_tables(&ranges, Some(SampleType::U8))[1].clone();
    for (k, (a, b)) in alone.iter().zip(&both).enumerate() {
        assert!(table_factor(*b) >= table_factor(*a) * (1.0 - 1e-6), "row {k}: {} then {}", table_factor(*a), table_factor(*b));
    }
}

/// A range that starts changing saturation never lowers another's: with Magentas widened over
/// a hue Reds +100 covers fully, raising Magentas from 0 to +1 keeps Reds' full factor.
#[test]
fn a_second_range_starting_to_saturate_keeps_a_full_ranges_factor() {
    let mut ranges = HueRange::defaults();
    ranges[0].saturation = 100.0;
    ranges[5].bounds = [255.0, 285.0, 315.0, 375.0];
    let before = table_factor(hue_range_tables(&ranges, Some(SampleType::U8))[1][row(5.0)]);
    ranges[5].saturation = 1.0;
    let after = table_factor(hue_range_tables(&ranges, Some(SampleType::U8))[1][row(5.0)]);
    assert!(after >= before, "{before} then {after}");
}

/// A range that changes only hue or lightness leaves saturation alone, also where it overlaps
/// a range that changes saturation.
#[test]
fn hue_and_lightness_edits_leave_another_ranges_saturation_alone() {
    let mut ranges = HueRange::defaults();
    ranges[0].saturation = 100.0;
    let alone = hue_range_tables(&ranges, Some(SampleType::U8))[1].clone();
    ranges[1].hue = 1.0;
    ranges[2].lightness = 10.0;
    assert_eq!(hue_range_tables(&ranges, Some(SampleType::U8))[1], alone);
}

#[test]
fn hostile_values_stay_finite() {
    for depth in [SampleType::U8, SampleType::F32] {
        for (m, r) in [(f32::INFINITY, -50.0), (f32::NEG_INFINITY, 50.0), (100.0, 100.0), (-100.0, -100.0), (100.0, -100.0), (500.0, 500.0), (-500.0, 1e9)] {
            let got = run(&hue_sat(m, r), [0.8, 0.1, 0.2], depth);
            assert!(got.iter().all(|v| v.is_finite()), "{depth:?}, {m}, {r}: {got:?}");
        }
        let _ = run(&hue_sat(f32::NAN, f32::NAN), [0.8, 0.1, 0.2], depth);
    }
}
