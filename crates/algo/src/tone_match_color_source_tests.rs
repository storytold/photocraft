//! Image › Adjustments › Match Color: a picked source gives the reference application's results (#25763).
//!
//! The reference values are the issue's tables: an 8-bit RGB target of 17 gray strips and 17 colour
//! strips, matched to a source whose two halves are (40,60,160) and (90,140,220), at Color
//! Intensity 100 with Neutralize off. A result is compared as the 8-bit level a document stores.

use super::{MatchColor, lab_stats, match_color, match_color_to_source, match_stats};

/// The issue's "Done when": every channel within 3 levels of the tables.
const TOLERANCE: i32 = 3;

/// The two halves of the measured source; the source selection covers the first.
const SOURCE: [[u8; 3]; 2] = [[40, 60, 160], [90, 140, 220]];

/// The measured settings, in the order of the columns of [`STRIPS`].
fn columns() -> [(&'static str, MatchColor); 4] {
    let options = |luminance, fade| MatchColor { luminance, fade, ..MatchColor::default() };
    [("defaults", options(100.0, 0.0)), ("Luminance 50", options(50.0, 0.0)), ("Luminance 150", options(150.0, 0.0)), ("Fade 50", options(100.0, 50.0))]
}

/// Each strip's colour and its result at the settings of [`columns`], in that order.
const STRIPS: [([u8; 3], [[u8; 3]; 4]); 34] = [
    ([0, 0, 0], [[8, 19, 49], [5, 14, 39], [10, 22, 55], [1, 1, 2]]),
    ([16, 16, 16], [[34, 57, 122], [27, 46, 101], [39, 64, 136], [23, 34, 50]]),
    ([32, 32, 32], [[41, 67, 141], [32, 54, 117], [46, 75, 156], [35, 49, 71]]),
    ([48, 48, 48], [[46, 74, 155], [36, 61, 129], [52, 83, 172], [45, 62, 89]]),
    ([64, 64, 64], [[50, 80, 167], [40, 66, 139], [56, 90, 186], [55, 75, 106]]),
    ([80, 80, 80], [[54, 86, 178], [43, 70, 148], [61, 96, 197], [64, 86, 121]]),
    ([96, 96, 96], [[57, 91, 187], [46, 75, 156], [64, 101, 207], [72, 97, 136]]),
    ([112, 112, 112], [[60, 95, 195], [48, 78, 163], [67, 106, 217], [80, 107, 150]]),
    ([128, 128, 128], [[63, 99, 203], [51, 82, 170], [70, 111, 225], [88, 117, 163]]),
    ([144, 144, 144], [[65, 103, 210], [53, 85, 176], [73, 115, 233], [95, 126, 176]]),
    ([160, 160, 160], [[67, 106, 217], [55, 88, 181], [76, 118, 240], [102, 135, 188]]),
    ([176, 176, 176], [[70, 109, 223], [57, 90, 186], [78, 122, 247], [109, 144, 200]]),
    ([192, 192, 192], [[72, 112, 229], [58, 93, 191], [80, 125, 253], [116, 153, 211]]),
    ([208, 208, 208], [[74, 115, 234], [60, 95, 196], [82, 129, 255], [122, 161, 222]]),
    ([224, 224, 224], [[75, 118, 239], [62, 98, 200], [85, 132, 255], [129, 169, 233]]),
    ([240, 240, 240], [[77, 121, 244], [63, 100, 205], [90, 134, 255], [135, 177, 244]]),
    ([255, 255, 255], [[79, 123, 249], [64, 102, 208], [99, 137, 255], [141, 184, 254]]),
    ([255, 0, 0], [[89, 106, 135], [74, 87, 112], [100, 118, 151], [175, 91, 63]]),
    ([255, 255, 0], [[17, 140, 182], [12, 116, 152], [20, 156, 202], [120, 196, 124]]),
    ([0, 255, 0], [[0, 138, 179], [0, 115, 150], [0, 154, 199], [0, 194, 119]]),
    ([0, 255, 255], [[53, 120, 249], [43, 99, 209], [76, 133, 255], [0, 182, 254]]),
    ([0, 0, 255], [[67, 40, 255], [54, 31, 214], [94, 43, 255], [36, 28, 255]]),
    ([255, 0, 255], [[116, 73, 250], [96, 60, 209], [136, 81, 255], [181, 66, 252]]),
    ([200, 50, 50], [[85, 96, 158], [69, 79, 132], [95, 107, 176], [145, 85, 94]]),
    ([220, 200, 40], [[35, 129, 175], [28, 107, 146], [40, 144, 195], [116, 167, 115]]),
    ([50, 200, 50], [[0, 126, 176], [0, 104, 147], [0, 140, 196], [0, 164, 117]]),
    ([40, 190, 210], [[55, 107, 235], [45, 89, 197], [62, 120, 255], [33, 148, 223]]),
    ([50, 50, 200], [[73, 54, 235], [60, 44, 197], [82, 61, 255], [61, 52, 217]]),
    ([200, 60, 190], [[102, 77, 228], [84, 63, 191], [114, 86, 253], [149, 75, 208]]),
    ([255, 128, 0], [[68, 119, 155], [55, 99, 129], [76, 133, 172], [157, 133, 86]]),
    ([30, 60, 90], [[51, 72, 184], [41, 58, 154], [57, 80, 205], [35, 68, 130]]),
    ([128, 128, 128], [[63, 99, 203], [51, 82, 170], [70, 111, 225], [88, 117, 163]]),
    ([240, 230, 220], [[76, 120, 238], [62, 100, 199], [85, 134, 255], [135, 173, 231]]),
    ([40, 30, 20], [[39, 70, 128], [31, 57, 106], [45, 78, 142], [42, 49, 57]]),
];

/// Each colour strip and its result with Use Selection in Target, and with both Use Selection boxes.
const SELECTED: [([u8; 3], [[u8; 3]; 2]); 17] = [
    ([255, 0, 0], [[65, 86, 127], [0, 85, 44]]),
    ([255, 255, 0], [[43, 142, 210], [0, 161, 135]]),
    ([0, 255, 0], [[0, 134, 199], [0, 139, 129]]),
    ([0, 255, 255], [[100, 136, 255], [200, 0, 255]]),
    ([0, 0, 255], [[51, 54, 211], [199, 0, 255]]),
    ([255, 0, 255], [[112, 88, 255], [195, 0, 255]]),
    ([200, 50, 50], [[64, 79, 143], [0, 66, 81]]),
    ([220, 200, 40], [[46, 123, 189], [0, 127, 119]]),
    ([50, 200, 50], [[0, 116, 182], [0, 106, 120]]),
    ([40, 190, 210], [[65, 114, 248], [131, 0, 255]]),
    ([50, 50, 200], [[59, 58, 197], [118, 0, 255]]),
    ([200, 60, 190], [[92, 82, 220], [104, 0, 255]]),
    ([255, 128, 0], [[58, 106, 157], [0, 108, 76]]),
    ([30, 60, 90], [[38, 56, 142], [47, 0, 125]]),
    ([128, 128, 128], [[60, 93, 195], [58, 44, 181]]),
    ([240, 230, 220], [[97, 136, 255], [143, 92, 255]]),
    ([40, 30, 20], [[21, 40, 82], [1, 12, 35]]),
];

fn pixel(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn levels(q: [f32; 4]) -> [u8; 3] {
    [q[0], q[1], q[2]].map(|v| (v * 255.0).round() as u8)
}

fn target() -> Vec<[f32; 4]> {
    STRIPS.iter().map(|&(input, _)| pixel(input)).collect()
}

/// The 34 strips matched to the source, read back as 8-bit levels. A mask stands for a Use
/// Selection box: the statistics then come from the pixels it covers.
fn matched(target_mask: Option<&[f32]>, source_mask: Option<&[f32]>, options: &MatchColor) -> Vec<[u8; 3]> {
    let mut px = target();
    let source = match_stats(&SOURCE.map(pixel), source_mask).expect("the source is opaque");
    let stats = match_stats(&px, target_mask).expect("the strips are opaque");
    match_color_to_source(&mut px, &stats, &source, options);
    px.into_iter().map(levels).collect()
}

/// One line per result that is more than [`TOLERANCE`] levels from the reference.
fn off(case: &str, got: &[[u8; 3]], want: impl Iterator<Item = ([u8; 3], [u8; 3])>) -> Vec<String> {
    let far = |a: [u8; 3], b: [u8; 3]| (0..3).any(|i| (i32::from(a[i]) - i32::from(b[i])).abs() > TOLERANCE);
    got.iter()
        .zip(want)
        .filter(|&(&got, (_, want))| far(got, want))
        .map(|(got, (input, want))| format!("{case}: {input:?} gives {got:?}, the reference {want:?}"))
        .collect()
}

#[test]
fn a_source_gives_the_reference_result_on_every_measured_strip() {
    let mut wrong = Vec::new();
    for (column, (name, options)) in columns().iter().enumerate() {
        let got = matched(None, None, options);
        wrong.extend(off(name, &got, STRIPS.iter().map(|&(input, results)| (input, results[column]))));
    }
    assert!(wrong.is_empty(), "{} results are more than {TOLERANCE} levels off:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn use_selection_statistics_give_the_reference_result_on_the_colour_strips() {
    // The target selection is the colour half; the source selection is the flat first half.
    let colour_half: Vec<f32> = (0..STRIPS.len()).map(|i| if i < 17 { 0.0 } else { 1.0 }).collect();
    let flat_half = [1.0, 0.0];
    let cases = [("Use Selection in Target", None), ("Use Selection in Source and Target", Some(&flat_half[..]))];
    let mut wrong = Vec::new();
    for (column, (name, source_mask)) in cases.into_iter().enumerate() {
        let got = matched(Some(&colour_half), source_mask, &MatchColor::default());
        wrong.extend(off(name, &got[17..], SELECTED.iter().map(|&(input, results)| (input, results[column]))));
    }
    assert!(wrong.is_empty(), "{} results are more than {TOLERANCE} levels off:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn full_fade_and_the_layer_as_its_own_source_change_nothing() {
    let original = target();
    let stats = match_stats(&original, None).expect("the strips are opaque");
    let source = match_stats(&SOURCE.map(pixel), None).expect("the source is opaque");

    let mut faded = original.clone();
    match_color_to_source(&mut faded, &stats, &source, &MatchColor { fade: 100.0, ..MatchColor::default() });
    assert_eq!(faded, original, "Fade 100 gives back the original pixels");

    let mut own = original.clone();
    match_color_to_source(&mut own, &stats, &stats, &MatchColor::default());
    assert_eq!(own, original, "the layer as its own source changes nothing");
}

#[test]
fn another_intensity_or_neutralize_with_a_source_keeps_the_lab_transfer() {
    let stats = match_stats(&target(), None).expect("the strips are opaque");
    let source = match_stats(&SOURCE.map(pixel), None).expect("the source is opaque");
    let source_lab = lab_stats(&SOURCE.map(pixel), None).expect("the source is opaque");
    for options in [MatchColor { intensity: 150.0, ..MatchColor::default() }, MatchColor { neutralize: true, ..MatchColor::default() }] {
        let (mut got, mut lab) = (target(), target());
        match_color_to_source(&mut got, &stats, &source, &options);
        match_color(&mut lab, &stats.lab, Some(&source_lab), &options);
        assert_eq!(got, lab, "{options:?} is not measured with a source and stays as it was");
    }
}

/// Another source measured on the same target.
struct OtherSource {
    name: &'static str,
    /// Its colours, in equal parts.
    colours: &'static [[u8; 3]],
    /// The result on the 17 colour strips.
    want: [[u8; 3]; 17],
}

const OTHER_SOURCES: [OtherSource; 2] = [
    OtherSource {
        name: "a gray source",
        colours: &[[60, 60, 60], [180, 180, 180]],
        want: [
            [96, 96, 96],
            [147, 147, 147],
            [138, 138, 138],
            [168, 168, 168],
            [104, 104, 104],
            [142, 142, 142],
            [97, 97, 97],
            [132, 132, 132],
            [124, 124, 124],
            [145, 145, 145],
            [102, 102, 102],
            [125, 125, 125],
            [114, 114, 114],
            [82, 82, 82],
            [119, 119, 119],
            [166, 166, 166],
            [53, 53, 53],
        ],
    },
    OtherSource {
        name: "a source of four colours",
        colours: &[[200, 40, 40], [40, 180, 60], [30, 60, 200], [240, 230, 200]],
        want: [
            [255, 103, 0],
            [240, 236, 0],
            [0, 255, 0],
            [0, 198, 187],
            [212, 0, 255],
            [244, 0, 245],
            [255, 0, 55],
            [237, 204, 0],
            [0, 228, 0],
            [0, 171, 184],
            [107, 0, 255],
            [217, 0, 203],
            [255, 122, 0],
            [0, 98, 152],
            [132, 138, 132],
            [179, 174, 157],
            [115, 84, 54],
        ],
    },
];

#[test]
fn other_sources_give_the_reference_result_and_a_gray_one_makes_the_layer_gray() {
    let mut wrong = Vec::new();
    for OtherSource { name, colours, want } in OTHER_SOURCES {
        let pixels: Vec<[f32; 4]> = colours.iter().map(|&c| pixel(c)).collect();
        let source = match_stats(&pixels, None).expect("the source is opaque");
        let mut px = target();
        let stats = match_stats(&px, None).expect("the strips are opaque");
        match_color_to_source(&mut px, &stats, &source, &MatchColor::default());
        let got: Vec<[u8; 3]> = px[17..].iter().map(|&q| levels(q)).collect();
        wrong.extend(off(name, &got, STRIPS[17..].iter().zip(want).map(|(&(input, _), want)| (input, want))));
    }
    assert!(wrong.is_empty(), "{} results are more than {TOLERANCE} levels off:\n{}", wrong.len(), wrong.join("\n"));
}
