//! #20136: the text box of one line of point type, against boxes measured in the reference
//! application. The measured fonts can't ship here, so the bundled face stands in with their cap
//! height and bounding-box depth, the only two font values the box's height depends on.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, FontBaseline, TextRun};

use crate::TextEngine;

/// The bundled face with another font's cap height and bounding-box bottom (2048 units per em).
pub(crate) fn face(cap_height: i16, y_min: i16) -> Vec<u8> {
    let mut bytes = crate::fonts::INTER_REGULAR.to_vec();
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let mut put = |tag: &[u8; 4], at: usize, v: i16| {
        let record = (0..count).map(|i| 12 + i * 16).find(|&r| &bytes[r..r + 4] == tag).unwrap();
        let table = u32::from_be_bytes(bytes[record + 8..record + 12].try_into().unwrap()) as usize;
        bytes[table + at..table + at + 2].copy_from_slice(&v.to_be_bytes());
    };
    put(b"head", 18, 2048);
    put(b"head", 38, y_min);
    put(b"OS/2", 88, cap_height);
    bytes
}

/// How far the box of "Hello", set in `runs` of (byte length, style), reaches above and below the
/// baseline. "Sans" and "Mono" carry the values of two measured fonts.
fn reach(runs: &[(usize, CharStyle)]) -> (f32, f32) {
    let mut e = TextEngine::new();
    e.register_font_data_as(face(1467, -665), "Sans");
    e.register_font_data_as(face(1170, -1392), "Mono");
    let runs = runs.iter().map(|(len, style)| TextRun { len: *len, style: style.clone() }).collect();
    let layout = e.layout(&TextLayer { text: "Hello".into(), runs, ..Default::default() }, 72.0);
    let [x0, y0, x1, y1] = layout.type_box().unwrap();
    let line = &layout.lines[0];
    assert_eq!((x0, x1), (line.x0, line.x1), "the box spans the advance");
    (line.baseline - y0, y1 - line.baseline)
}

fn style(family: &str, size_pt: f32) -> CharStyle {
    CharStyle { font_family: family.into(), size_pt, ..Default::default() }
}

#[track_caller]
fn measured(runs: &[(usize, CharStyle)], up: f32, down: f32) {
    let r = reach(runs);
    assert!((r.0 - up).abs() < 0.05 && (r.1 - down).abs() < 0.05, "{r:?}, measured ({up}, {down})");
}

#[test]
fn one_run_reaches_as_measured() {
    measured(&[(5, style("Sans", 48.0))], 41.19, 15.59);
    measured(&[(5, style("Sans", 100.0))], 85.82, 32.47);
    measured(&[(5, style("Mono", 100.0))], 78.56, 67.97);
    // Leading doesn't count.
    measured(&[(5, CharStyle { leading_pt: Some(300.0), ..style("Sans", 100.0) })], 85.82, 32.47);
    measured(&[(5, CharStyle { vertical_scale: 2.0, ..style("Sans", 100.0) })], 171.63, 64.94);
    measured(&[(5, CharStyle { baseline_shift_pt: 20.0, ..style("Sans", 100.0) })], 105.82, 12.47);
    measured(&[(5, CharStyle { caps: photocraft_doc::text::Caps::SmallCaps, ..style("Sans", 100.0) })], 85.82, 32.47);
}

#[test]
fn the_furthest_run_counts_on_each_side() {
    let sans = || style("Sans", 100.0);
    measured(&[(2, style("Sans", 50.0)), (3, sans())], 85.82, 32.47);
    measured(&[(2, sans()), (3, style("Mono", 100.0))], 85.82, 67.97);
    measured(&[(2, style("Mono", 100.0)), (3, style("Sans", 60.0))], 78.56, 67.97);
    measured(&[(2, sans()), (3, CharStyle { baseline_shift_pt: -30.0, ..sans() })], 85.82, 62.47);
    measured(&[(2, sans()), (3, CharStyle { baseline: FontBaseline::Superscript, ..sans() })], 119.12, 32.47);
    measured(&[(2, sans()), (3, CharStyle { baseline: FontBaseline::Subscript, ..sans() })], 85.82, 65.77);
}
