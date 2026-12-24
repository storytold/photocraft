//! Image › Adjustments › Match Color: Neutralize follows the reference application's results (#25762).
//!
//! The reference values are the issue's tables: an 8-bit RGB target of 17 gray strips and 17 colour
//! strips, Luminance 100, Color Intensity 100, Fade 0, with Source None and with a two-colour source
//! document. A result is compared as the 8-bit level a document stores, and has to be within
//! [`TOLERANCE`] levels in every channel.

use super::{MatchColor, lab_stats, match_color};

/// The issue's "Done when": every channel within 2 levels of the tables.
const TOLERANCE: i32 = 2;

/// The measured source document: left half (40,60,160), right half (90,140,220).
const SOURCE: [[u8; 3]; 2] = [[40, 60, 160], [90, 140, 220]];

/// Each strip of the measured target, with the reference's result for Source None and for [`SOURCE`].
const STRIPS: [([u8; 3], [u8; 3], [u8; 3]); 34] = [
    ([0, 0, 0], [0, 0, 0], [26, 26, 27]),
    ([16, 16, 16], [15, 15, 18], [73, 73, 75]),
    ([32, 32, 32], [31, 31, 35], [85, 85, 88]),
    ([48, 48, 48], [46, 46, 51], [94, 94, 97]),
    ([64, 64, 64], [62, 62, 68], [102, 102, 105]),
    ([80, 80, 80], [77, 78, 85], [108, 108, 113]),
    ([96, 96, 96], [93, 93, 102], [113, 114, 120]),
    ([112, 112, 112], [109, 109, 119], [117, 119, 126]),
    ([128, 128, 128], [124, 125, 135], [119, 124, 133]),
    ([144, 144, 144], [140, 140, 152], [120, 128, 141]),
    ([160, 160, 160], [156, 156, 168], [120, 131, 149]),
    ([176, 176, 176], [172, 172, 184], [117, 133, 159]),
    ([192, 192, 192], [188, 189, 200], [113, 135, 170]),
    ([208, 208, 208], [204, 205, 215], [106, 135, 184]),
    ([224, 224, 224], [221, 222, 229], [97, 134, 202]),
    ([240, 240, 240], [238, 239, 243], [86, 130, 223]),
    ([255, 255, 255], [255, 255, 255], [79, 123, 249]),
    ([255, 0, 0], [248, 10, 9], [163, 116, 79]),
    ([255, 255, 0], [247, 252, 35], [119, 155, 129]),
    ([0, 255, 0], [0, 251, 35], [102, 156, 120]),
    ([0, 255, 255], [11, 253, 255], [66, 133, 221]),
    ([0, 0, 255], [44, 0, 255], [52, 103, 170]),
    ([255, 0, 255], [252, 0, 255], [145, 108, 180]),
    ([200, 50, 50], [194, 50, 55], [148, 110, 98]),
    ([220, 200, 40], [213, 197, 53], [131, 146, 114]),
    ([50, 200, 50], [32, 197, 61], [109, 145, 112]),
    ([40, 190, 210], [40, 186, 219], [97, 134, 171]),
    ([50, 50, 200], [59, 37, 210], [88, 102, 156]),
    ([200, 60, 190], [197, 53, 199], [140, 109, 154]),
    ([255, 128, 0], [247, 126, 20], [151, 133, 94]),
    ([30, 60, 90], [31, 57, 95], [90, 99, 118]),
    ([128, 128, 128], [124, 125, 135], [119, 124, 133]),
    ([240, 230, 220], [237, 228, 225], [95, 134, 205]),
    ([40, 30, 20], [38, 29, 22], [89, 85, 78]),
];

fn pixel(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn levels(q: [f32; 4]) -> [u8; 3] {
    [q[0], q[1], q[2]].map(|v| (v * 255.0).round() as u8)
}

fn neutralize() -> MatchColor {
    MatchColor { neutralize: true, eight_bit_rgb: true, ..MatchColor::default() }
}

/// Neutralize on the 34 strips as one layer, with the measured source or with Source None.
fn neutralized(with_source: bool) -> Vec<[f32; 4]> {
    let mut px: Vec<[f32; 4]> = STRIPS.iter().map(|&(input, ..)| pixel(input)).collect();
    let target = lab_stats(&px, None).expect("the strips are opaque");
    let source = lab_stats(&SOURCE.map(pixel), None).expect("the source is opaque");
    match_color(&mut px, &target, with_source.then_some(&source), &neutralize());
    px
}

/// The strips whose result is more than [`TOLERANCE`] levels from the reference, as text.
fn strips_off(with_source: bool) -> Vec<String> {
    let got = neutralized(with_source);
    let mut off = Vec::new();
    for (&(input, none, source), got) in STRIPS.iter().zip(got) {
        let (want, got) = (if with_source { source } else { none }, levels(got));
        if (0..3).any(|i| (i32::from(got[i]) - i32::from(want[i])).abs() > TOLERANCE) {
            off.push(format!("{input:?} gives {got:?}, the reference {want:?}"));
        }
    }
    off
}

#[test]
fn neutralize_without_a_source_gives_the_reference_result_on_every_strip() {
    let off = strips_off(false);
    assert!(off.is_empty(), "Source None: {} strips are more than {TOLERANCE} levels off:\n{}", off.len(), off.join("\n"));
}

#[test]
fn neutralize_with_a_source_gives_the_reference_result_on_every_strip() {
    let off = strips_off(true);
    assert!(off.is_empty(), "with a source: {} strips are more than {TOLERANCE} levels off:\n{}", off.len(), off.join("\n"));
}

#[test]
fn black_and_white_keep_their_colour_without_a_source() {
    let got = neutralized(false);
    assert_eq!(levels(got[0]), [0, 0, 0], "black");
    assert_eq!(levels(got[16]), [255, 255, 255], "white");
}

/// A one-colour target has no spread to scale by, and transparent pixels are not part of the layer.
#[test]
fn a_flat_target_and_transparent_pixels_are_safe() {
    let source = lab_stats(&SOURCE.map(pixel), None).expect("the source is opaque");
    let hidden = [0.3, 0.6, 0.9, 0.0];
    let mut px = vec![pixel([200, 60, 190]); 4];
    px.push(hidden);
    let target = lab_stats(&px, None).expect("four opaque pixels");
    match_color(&mut px, &target, Some(&source), &neutralize());
    assert!(px.iter().flatten().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{px:?}");
    assert_eq!(px[4], hidden);
    assert_eq!(px[0][3], 1.0, "alpha is kept");
}
