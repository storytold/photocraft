//! Image › Adjustments › Match Color: Luminance follows the reference application's results (#25758).
//!
//! The reference values are the issue's tables: an 8-bit RGB target of 17 gray strips and 17 colour
//! strips, Source None, Color Intensity 100, Fade 0, Neutralize off, at Luminance 1, 50, 150 and 200.
//! A result is compared as the 8-bit level a document stores, and has to be within [`TOLERANCE`]
//! levels in every channel.

use super::{LabStats, MatchColor, lab_stats, match_color, match_color_unmeasured};

/// The issue's "Done when": every channel within 2 levels of the tables.
const TOLERANCE: i32 = 2;

/// The gray strips of the measured target.
const GRAY_LEVELS: [u8; 17] = [0, 16, 32, 48, 64, 80, 96, 112, 128, 144, 160, 176, 192, 208, 224, 240, 255];

/// The measured Luminance values, in the order of the columns of [`COLOURS`].
const LUMINANCES: [f32; 4] = [1.0, 50.0, 150.0, 200.0];

fn pixel(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn levels(q: [f32; 4]) -> [u8; 3] {
    [q[0], q[1], q[2]].map(|v| (v * 255.0).round() as u8)
}

fn within(got: [u8; 3], want: [u8; 3], tolerance: i32) -> bool {
    (0..3).all(|i| (i32::from(got[i]) - i32::from(want[i])).abs() <= tolerance)
}

/// The colour of each of the 34 strips, with the result the reference gives it at Luminance
/// `LUMINANCES[column]`.
fn reference(column: usize) -> Vec<([u8; 3], [u8; 3])> {
    let grays = GRAY_LEVELS.iter().zip(GRAYS[column]).map(|(&g, r)| ([g; 3], [r; 3]));
    grays.chain(COLOURS.iter().map(|&(input, results)| (input, results[column]))).collect()
}

/// Match Color with nothing but `options` on `colours` as one layer, read back as 8-bit levels.
fn match_colours(colours: &[[u8; 3]], source_is_the_layer: bool, options: &MatchColor) -> Vec<[u8; 3]> {
    let mut px: Vec<[f32; 4]> = colours.iter().map(|&c| pixel(c)).collect();
    let stats = lab_stats(&px, None).expect("the strips are opaque");
    match_color(&mut px, &stats, source_is_the_layer.then_some(&stats), options);
    px.into_iter().map(levels).collect()
}

/// The options of an 8-bit RGB document, the format the tables were measured on.
fn eight_bit() -> MatchColor {
    MatchColor { eight_bit_rgb: true, ..MatchColor::default() }
}

fn luminance(value: f32) -> MatchColor {
    MatchColor { luminance: value, ..eight_bit() }
}

#[test]
fn luminance_gives_the_reference_result_on_every_measured_strip() {
    let mut off = Vec::new();
    for (column, &value) in LUMINANCES.iter().enumerate() {
        let cells = reference(column);
        let inputs: Vec<[u8; 3]> = cells.iter().map(|&(input, _)| input).collect();
        let got = match_colours(&inputs, false, &luminance(value));
        for (&(input, want), got) in cells.iter().zip(got) {
            if !within(got, want, TOLERANCE) {
                off.push(format!("Luminance {value}: {input:?} gives {got:?}, the reference {want:?}"));
            }
        }
    }
    assert!(off.is_empty(), "{} results are more than {TOLERANCE} levels off:\n{}", off.len(), off.join("\n"));
}

#[test]
fn a_pure_primary_keeps_its_hue() {
    for primary in [[255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        let darker = match_colours(&[primary], false, &luminance(50.0))[0];
        let want = primary.map(|v| if v == 255 { 214 } else { 0 });
        let others_stay_0 = (0..3).all(|i| primary[i] == 255 || darker[i] == 0);
        assert!(within(darker, want, TOLERANCE) && others_stay_0, "{primary:?} at Luminance 50: {darker:?}");
    }
    assert_eq!(match_colours(&[[255, 0, 0]], false, &luminance(150.0))[0], [255, 0, 0], "red at Luminance 150");
}

#[test]
fn a_pixels_result_does_not_depend_on_the_other_pixels() {
    let red = pixel([200, 50, 50]);
    let strips: Vec<[f32; 4]> = reference(0).into_iter().map(|(input, _)| pixel(input)).collect();
    let at = strips.iter().position(|&q| q == red).expect("(200,50,50) is one of the strips");
    for &value in &LUMINANCES {
        let options = luminance(value);
        // The issue's case: a layer that is red on one half and empty on the other.
        let mut half = vec![red, red, [0.0; 4], [0.0; 4]];
        let stats = lab_stats(&half, None).unwrap();
        match_color(&mut half, &stats, None, &options);

        let mut all = strips.clone();
        let stats = lab_stats(&all, None).unwrap();
        match_color(&mut all, &stats, None, &options);

        assert_eq!(levels(half[0]), levels(all[at]), "Luminance {value}");
    }
}

#[test]
fn luminance_100_changes_nothing() {
    let inputs: Vec<[u8; 3]> = reference(0).into_iter().map(|(input, _)| input).collect();
    assert_eq!(match_colours(&inputs, false, &luminance(100.0)), inputs);
}

/// Only Luminance 1, 50, 150 and 200 are measured. In between, a higher Luminance never gives a
/// darker gray, and one step either side of 100 stays within a level of the input.
#[test]
fn luminance_rises_steadily_between_the_measured_values() {
    let gray = GRAY_LEVELS.map(|g| [g; 3]);
    let steps = [1.0, 25.0, 50.0, 75.0, 99.0, 100.0, 101.0, 125.0, 150.0, 175.0, 200.0];
    let results: Vec<Vec<[u8; 3]>> = steps.iter().map(|&value| match_colours(&gray, false, &luminance(value))).collect();
    for (pair, values) in results.windows(2).zip(steps.windows(2)) {
        for (i, (lower, higher)) in pair[0].iter().zip(&pair[1]).enumerate() {
            assert!(lower[0] <= higher[0], "gray {}: Luminance {} gives {lower:?}, {} gives {higher:?}", GRAY_LEVELS[i], values[0], values[1]);
        }
        assert!(pair[0][8][0] < pair[1][8][0] || values.contains(&100.0), "gray 128 does not get brighter from Luminance {} to {}", values[0], values[1]);
    }
    for near in [99.0, 101.0] {
        for (got, input) in match_colours(&gray, false, &luminance(near)).into_iter().zip(gray) {
            assert!(within(got, input, 1), "Luminance {near}: {input:?} gives {got:?}");
        }
    }
}

#[test]
fn transparent_pixels_stay_as_they_are() {
    let clear = [0.5, 0.5, 0.5, 0.0];
    let mut px = vec![clear, [0.5, 0.5, 0.5, 1.0]];
    let stats = lab_stats(&px, None).unwrap();
    match_color(&mut px, &stats, None, &luminance(150.0));
    assert_eq!(px[0], clear);
    assert!(px[1][0] > 0.5 && px[1][3] == 1.0, "{:?}", px[1]);
}

/// Without a source Fade has nothing to fade (#25757), and the rule works on one pixel at a time, so
/// it is the same on the path the command takes with a selection ([`match_color_unmeasured`]): each
/// gives the result of Luminance alone.
#[test]
fn fade_and_the_path_of_a_selection_do_not_change_the_result() {
    type Transfer = fn(&mut [[f32; 4]], &LabStats, Option<&LabStats>, &MatchColor);
    let inputs: Vec<[u8; 3]> = reference(0).into_iter().map(|(input, _)| input).collect();
    for &value in &LUMINANCES {
        let alone = match_colours(&inputs, false, &luminance(value));
        let cases: [(&str, Transfer, MatchColor); 3] = [
            ("Fade 50", match_color, MatchColor { fade: 50.0, ..luminance(value) }),
            ("Fade 100", match_color, MatchColor { fade: 100.0, ..luminance(value) }),
            ("the path of a selection", match_color_unmeasured, luminance(value)),
        ];
        for (name, transfer, options) in cases {
            let mut px: Vec<[f32; 4]> = inputs.iter().map(|&c| pixel(c)).collect();
            let stats = lab_stats(&px, None).expect("the strips are opaque");
            transfer(&mut px, &stats, None, &options);
            assert_eq!(px.into_iter().map(levels).collect::<Vec<_>>(), alone, "Luminance {value}, {name}");
        }
    }
}

/// The rule is for Luminance alone in an 8-bit RGB document. Another Color Intensity, Neutralize and
/// a document that is not 8-bit RGB are not measured (#25758) and keep the multiply of L*, which is
/// much stronger: gray 128 ends up well below the rule's result at Luminance 50 and well above it at
/// 150. So does a source handed to this function; a picked source has its own measured transfer.
#[test]
fn the_cases_that_are_not_measured_keep_the_stronger_multiply() {
    let cases = [
        ("the layer as its own source", true, eight_bit()),
        ("Color Intensity 50", false, MatchColor { intensity: 50.0, ..eight_bit() }),
        ("Color Intensity 101", false, MatchColor { intensity: 101.0, ..eight_bit() }),
        ("Neutralize", false, MatchColor { neutralize: true, ..eight_bit() }),
        ("a document that is not 8-bit RGB", false, MatchColor::default()),
    ];
    let gray = GRAY_LEVELS.map(|g| [g; 3]);
    let rule = |value: f32| match_colours(&gray, false, &luminance(value))[8][0];
    for (name, source_is_the_layer, options) in cases {
        let at = |value: f32| match_colours(&gray, source_is_the_layer, &MatchColor { luminance: value, ..options.clone() })[8][0];
        assert!(at(50.0) + 20 < rule(50.0), "{name}: gray 128 gives {} at Luminance 50, the rule {}", at(50.0), rule(50.0));
        assert!(at(150.0) > rule(150.0) + 20, "{name}: gray 128 gives {} at Luminance 150, the rule {}", at(150.0), rule(150.0));
    }
}

/// Grays 0, 16, 32, … 240, 255 at each Luminance (the issue's first table).
const GRAYS: [[u8; 17]; 4] = [
    [0, 1, 3, 7, 12, 17, 22, 28, 33, 38, 43, 49, 54, 59, 65, 70, 75],
    [0, 11, 25, 38, 52, 66, 79, 93, 106, 120, 133, 147, 160, 174, 187, 201, 214],
    [0, 19, 37, 54, 72, 90, 107, 125, 143, 160, 178, 195, 213, 231, 248, 255, 255],
    [0, 21, 40, 59, 78, 97, 116, 135, 154, 173, 192, 210, 229, 248, 255, 255, 255],
];

/// The colour strips: input, then the result at Luminance 1, 50, 150 and 200 (the issue's second table).
const COLOURS: [([u8; 3], [[u8; 3]; 4]); 17] = [
    ([255, 0, 0], [[75, 0, 0], [214, 0, 0], [255, 0, 0], [255, 0, 0]]),
    ([255, 255, 0], [[75, 75, 0], [214, 214, 0], [255, 252, 54], [255, 253, 76]]),
    ([0, 255, 0], [[0, 75, 0], [0, 214, 0], [0, 255, 0], [94, 255, 34]]),
    ([0, 255, 255], [[0, 75, 75], [0, 214, 214], [88, 255, 253], [178, 255, 254]]),
    ([0, 0, 255], [[0, 0, 75], [0, 0, 214], [55, 0, 255], [96, 0, 255]]),
    ([255, 0, 255], [[75, 0, 75], [214, 0, 214], [255, 0, 255], [255, 0, 255]]),
    ([200, 50, 50], [[57, 7, 7], [167, 40, 40], [222, 57, 57], [239, 62, 62]]),
    ([220, 200, 40], [[63, 57, 5], [184, 167, 32], [244, 222, 46], [255, 239, 50]]),
    ([50, 200, 50], [[7, 57, 7], [40, 167, 40], [57, 222, 57], [62, 239, 62]]),
    ([40, 190, 210], [[5, 53, 60], [32, 159, 176], [46, 211, 233], [50, 227, 251]]),
    ([50, 50, 200], [[7, 7, 57], [40, 40, 167], [57, 57, 222], [62, 62, 239]]),
    ([200, 60, 190], [[57, 10, 53], [167, 49, 159], [222, 68, 211], [239, 73, 227]]),
    ([255, 128, 0], [[75, 33, 0], [214, 106, 0], [255, 143, 0], [255, 154, 0]]),
    ([30, 60, 90], [[3, 10, 20], [23, 49, 74], [34, 68, 101], [38, 73, 109]]),
    ([128, 128, 128], [[33, 33, 33], [106, 106, 106], [143, 143, 143], [154, 154, 154]]),
    ([240, 230, 220], [[70, 67, 63], [201, 193, 184], [255, 255, 244], [255, 255, 255]]),
    ([40, 30, 20], [[5, 3, 2], [32, 23, 15], [45, 35, 23], [50, 38, 26]]),
];
