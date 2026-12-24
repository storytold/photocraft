//! #25759: Match Color's Color Intensity follows the results measured on the reference application.

use super::{LabStats, MatchColor, lab_stats, match_color, match_color_unmeasured};
use photocraft_color::convert::{lab_to_srgb, srgb_to_lab};

/// The measured target: 17 gray strips and 17 colour strips of equal area. Each row is the input
/// and its Source None result at Color Intensity 1, 50, 150 and 200 (8-bit levels, from the issue).
#[rustfmt::skip]
const SOURCE_NONE: [[[u8; 3]; 5]; 34] = [
    [[0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0]],
    [[16, 16, 16], [17, 17, 14], [17, 17, 15], [16, 16, 17], [15, 16, 17]],
    [[32, 32, 32], [34, 33, 29], [33, 33, 30], [31, 31, 33], [31, 31, 34]],
    [[48, 48, 48], [50, 49, 45], [49, 49, 46], [47, 47, 49], [47, 47, 50]],
    [[64, 64, 64], [66, 66, 60], [66, 65, 61], [63, 63, 66], [62, 63, 67]],
    [[80, 80, 80], [83, 82, 75], [82, 82, 76], [79, 79, 82], [78, 78, 84]],
    [[96, 96, 96], [99, 99, 90], [98, 98, 92], [95, 95, 98], [94, 94, 100]],
    [[112, 112, 112], [116, 115, 105], [115, 114, 107], [110, 111, 115], [109, 110, 117]],
    [[128, 128, 128], [132, 131, 120], [131, 130, 123], [126, 127, 131], [125, 125, 133]],
    [[144, 144, 144], [149, 148, 135], [147, 147, 138], [142, 142, 148], [141, 141, 150]],
    [[160, 160, 160], [165, 164, 151], [164, 163, 153], [158, 158, 164], [157, 157, 167]],
    [[176, 176, 176], [182, 181, 166], [180, 179, 169], [174, 174, 180], [172, 173, 183]],
    [[192, 192, 192], [198, 197, 181], [196, 196, 184], [190, 190, 197], [188, 188, 200]],
    [[208, 208, 208], [215, 213, 196], [213, 212, 200], [205, 206, 213], [204, 204, 216]],
    [[224, 224, 224], [231, 230, 211], [229, 228, 215], [221, 222, 229], [219, 220, 233]],
    [[240, 240, 240], [248, 246, 226], [245, 244, 230], [237, 237, 246], [235, 235, 250]],
    [[255, 255, 255], [255, 255, 242], [255, 255, 246], [254, 252, 255], [253, 250, 255]],
    [[255, 0, 0], [91, 90, 82], [139, 86, 58], [255, 0, 0], [255, 0, 0]],
    [[255, 255, 0], [193, 191, 176], [207, 211, 138], [255, 252, 0], [255, 252, 0]],
    [[0, 255, 0], [173, 171, 157], [155, 196, 125], [0, 255, 0], [0, 255, 0]],
    [[0, 255, 255], [242, 240, 220], [201, 246, 231], [0, 255, 255], [0, 255, 255]],
    [[0, 0, 255], [104, 103, 94], [0, 100, 132], [204, 0, 255], [255, 0, 255]],
    [[255, 0, 255], [180, 179, 164], [213, 146, 190], [255, 0, 255], [255, 0, 255]],
    [[200, 50, 50], [93, 92, 84], [128, 86, 72], [243, 0, 39], [255, 0, 33]],
    [[220, 200, 40], [159, 158, 144], [174, 171, 116], [253, 217, 0], [255, 229, 0]],
    [[50, 200, 50], [143, 142, 130], [129, 159, 108], [0, 225, 0], [0, 244, 0]],
    [[40, 190, 210], [187, 186, 170], [155, 188, 182], [0, 189, 228], [0, 188, 241]],
    [[50, 50, 200], [102, 101, 92], [69, 94, 120], [90, 0, 255], [166, 0, 255]],
    [[200, 60, 190], [145, 144, 132], [168, 123, 149], [212, 0, 216], [220, 0, 237]],
    [[255, 128, 0], [124, 123, 112], [160, 128, 85], [255, 116, 0], [255, 128, 0]],
    [[30, 60, 90], [68, 67, 61], [56, 66, 69], [17, 55, 104], [12, 50, 114]],
    [[128, 128, 128], [132, 131, 120], [131, 130, 123], [126, 127, 131], [125, 125, 133]],
    [[240, 230, 220], [236, 234, 215], [237, 233, 217], [242, 228, 222], [243, 227, 223]],
    [[40, 30, 20], [30, 29, 26], [33, 30, 24], [44, 30, 17], [47, 30, 16]],
];

const INTENSITIES: [f32; 4] = [1.0, 50.0, 150.0, 200.0];

fn pixel(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn levels(q: [f32; 4]) -> [i32; 3] {
    [0, 1, 2].map(|k| (q[k] * 255.0).round() as i32)
}

fn strips() -> Vec<[f32; 4]> {
    SOURCE_NONE.iter().map(|row| pixel(row[0])).collect()
}

fn apply(px: &[[f32; 4]], source: Option<&[[f32; 4]]>, intensity: f32) -> Vec<[f32; 4]> {
    let target = lab_stats(px, None).unwrap();
    let source = source.map(|s| lab_stats(s, None).unwrap());
    let mut out = px.to_vec();
    match_color(&mut out, &target, source.as_ref(), &MatchColor { intensity, ..MatchColor::default() });
    out
}

/// The measured source document: half (40,60,160), half (90,140,220).
fn blue_source() -> [[f32; 4]; 2] {
    [pixel([40, 60, 160]), pixel([90, 140, 220])]
}

#[test]
fn intensity_gives_the_reference_result_on_every_measured_strip() {
    for (column, intensity) in INTENSITIES.into_iter().enumerate() {
        let out = apply(&strips(), None, intensity);
        for (row, q) in SOURCE_NONE.iter().zip(out) {
            let (got, want) = (levels(q), row[column + 1]);
            for k in 0..3 {
                assert!((got[k] - i32::from(want[k])).abs() <= 2, "Intensity {intensity}, input {:?}: got {got:?}, reference {want:?}", row[0]);
            }
        }
    }
}

#[test]
fn intensity_100_without_a_source_changes_nothing() {
    let px = strips();
    for (before, after) in px.iter().zip(apply(&px, None, 100.0)) {
        assert_eq!(levels(*before), levels(after));
    }
}

#[test]
fn intensity_1_and_50_are_identical_with_the_measured_source() {
    let px = strips();
    let source = blue_source();
    let low = apply(&px, Some(&source), 1.0);
    assert_eq!(low, apply(&px, Some(&source), 50.0));
    // Both collapse to the source's blue: every strip, gray or not, ends up bluer than it is red.
    assert!(low.iter().all(|q| q[2] > q[0]), "{low:?}");
    assert_ne!(low, apply(&px, Some(&source), 100.0));
}

#[test]
fn a_higher_intensity_with_a_source_spreads_the_colours_further() {
    let px = strips();
    let source = blue_source();
    // Red and green strips: rows 17 and 19.
    let apart = |intensity| {
        let out = apply(&px, Some(&source), intensity);
        (0..3).map(|k| (out[17][k] - out[19][k]).abs()).sum::<f32>()
    };
    assert!(apart(200.0) > apart(100.0) && apart(100.0) > apart(50.0));
}

#[test]
fn transparent_pixels_neither_change_nor_tint_the_others() {
    let mut px = strips();
    let alone = apply(&px, None, 50.0);
    px.push([1.0, 0.0, 0.0, 0.0]);
    let with_hidden = apply(&px, None, 50.0);
    assert_eq!(with_hidden[34], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(&with_hidden[..34], &alone[..]);
}

/// Today's Color Intensity, written out: the Lab transfer with a* and b* multiplied by
/// Intensity / 100, for the cases the reference application was not measured in.
fn lab_multiply(px: &[[f32; 4]], target: &LabStats, source: Option<&LabStats>, o: &MatchColor) -> Vec<[f32; 4]> {
    let src = source.copied().unwrap_or(*target);
    let fade = if source.is_some() { o.fade / 100.0 } else { 0.0 };
    let dst = if o.neutralize { [src.mean[0], 0.0, 0.0] } else { src.mean };
    px.iter()
        .map(|q| {
            let c = [q[0], q[1], q[2]];
            let lab = srgb_to_lab(c);
            let ch = |k: usize| (lab[k] - target.mean[k]) * src.std[k] / target.std[k] + dst[k];
            let l = ch(0) * o.luminance / 100.0;
            let out = lab_to_srgb([l.clamp(0.0, 100.0), ch(1) * o.intensity / 100.0, ch(2) * o.intensity / 100.0]);
            let mix = |k: usize| (out[k] + (c[k] - out[k]) * fade).clamp(0.0, 1.0);
            [mix(0), mix(1), mix(2), q[3]]
        })
        .collect()
}

fn assert_close(got: &[[f32; 4]], want: &[[f32; 4]], case: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!((0..3).all(|k| (g[k] - w[k]).abs() < 1e-4), "{case}: got {g:?}, plain multiply {w:?}");
    }
}

#[test]
fn unmeasured_options_with_a_source_keep_the_plain_multiply() {
    let px = strips();
    let target = lab_stats(&px, None).unwrap();
    let source = lab_stats(&blue_source(), None).unwrap();
    let base = MatchColor { intensity: 50.0, ..MatchColor::default() };
    for (case, o) in [
        ("Neutralize", MatchColor { neutralize: true, ..base.clone() }),
        ("Luminance 120", MatchColor { luminance: 120.0, ..base.clone() }),
        ("Fade 30", MatchColor { fade: 30.0, ..base.clone() }),
    ] {
        let mut out = px.clone();
        match_color(&mut out, &target, Some(&source), &o);
        assert_close(&out, &lab_multiply(&px, &target, Some(&source), &o), case);
    }
}

#[test]
fn selections_and_other_depths_keep_the_plain_multiply() {
    let px = strips();
    let target = lab_stats(&px, None).unwrap();
    let source = lab_stats(&blue_source(), None).unwrap();
    for (case, source) in [("no source", None), ("a source", Some(&source))] {
        let o = MatchColor { intensity: 50.0, ..MatchColor::default() };
        let mut out = px.clone();
        match_color_unmeasured(&mut out, &target, source, &o);
        assert_close(&out, &lab_multiply(&px, &target, source, &o), case);
    }
}
