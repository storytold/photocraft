//! #26045: Replace Color weighs one sample through the document's profile, by the matcher that
//! several samples use, so a second click on the same colour leaves the result as it was.

use photocraft_doc::{Color, ColorMode, Document, Rect, SampleType, Size};
use serde_json::json;

use crate::Session;

const CMD: &str = "image.adjustments.replaceColor";
const WIDTH: i32 = 32;

/// A document of one opaque layer whose columns step away from the colour of column 0, a saturated
/// green (which Display P3 and sRGB read as clearly different colours), so the weight falls off
/// along a row.
fn falloff(depth: SampleType, profile: Option<std::sync::Arc<Vec<u8>>>) -> Session {
    let mut doc = Document::with_background("one sample", Size::new(WIDTH as u32, 4), ColorMode::Rgb, depth, Color::WHITE);
    doc.icc_profile = profile;
    let layer = doc.layers[0].surface_mut().unwrap();
    for x in 0..WIDTH {
        let t = x as f32 / (WIDTH - 1) as f32;
        layer.fill_rect(Rect::new(x, 0, x + 1, 4), &[0.2 + 0.5 * t, 0.7 - 0.4 * t, 0.3 + 0.2 * t, 1.0]);
    }
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn row(s: &Session) -> Vec<Vec<f32>> {
    let layer = s.active().unwrap().doc.layers[0].surface().unwrap();
    (0..WIDTH).map(|x| layer.pixel(x, 1)).collect()
}

fn change(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn a_second_click_on_the_same_colour_changes_nothing() {
    // An RGB 32-bit document refuses Replace Color (#26054).
    for depth in [SampleType::U8, SampleType::U16] {
        for (name, profile) in [("untagged", None), ("Display P3", Some(craft_cms::Builtin::DisplayP3.profile().to_bytes()))] {
            let what = format!("{depth:?}, {name}");
            let mut one = falloff(depth, profile.clone());
            let mut two = falloff(depth, profile);
            let before = row(&one);
            // The colour as the layer stores it, which is what a click on this one-layer document samples.
            let colour = &before[0][..3];
            one.execute(CMD, json!({"color": colour, "fuzziness": 60, "lightness": -80})).unwrap();
            two.execute(CMD, json!({"points": [[0, 0], [0, 3]], "fuzziness": 60, "lightness": -80})).unwrap();
            let (one, two) = (row(&one), row(&two));

            // The edit falls off along the row, so the comparison below is one of partial weights.
            let changes: Vec<f32> = before.iter().zip(&one).map(|(b, a)| change(b, a)).collect();
            assert!(changes[0] > 0.1, "{what}: the sampled colour is replaced");
            assert_eq!(changes[WIDTH as usize - 1], 0.0, "{what}: a distant colour stays");
            assert!(changes.iter().any(|c| *c > 0.0 && *c < changes[0]), "{what}: some colours are partly replaced: {changes:?}");

            assert_eq!(one, two, "{what}: one sample and the same sample twice");
        }
    }
}
