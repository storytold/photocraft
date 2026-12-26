//! #31473: where lines stand with Top-to-Top and Bottom-to-Bottom leading, against positions
//! measured in the reference application, and that a saved PSD keeps the choice.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, LeadingReference, Orientation, ParagraphRun, ParagraphStyle, TextRun, TextShape};

use crate::TextEngine;

use LeadingReference::{BottomToBottom as B, TopToTop as T};

/// One paragraph "H" per (size, leading, choice), in a face with the capital height of the measured one.
fn layer(paragraphs: &[(f32, f32, LeadingReference)]) -> TextLayer {
    let last = paragraphs.len() - 1;
    let len = |i: usize| if i == last { 1 } else { 2 };
    TextLayer {
        text: vec!["H"; paragraphs.len()].join("\n"),
        runs: paragraphs
            .iter()
            .enumerate()
            .map(|(i, &(size_pt, leading, _))| TextRun {
                len: len(i),
                style: CharStyle { font_family: "Cap".into(), size_pt, leading_pt: Some(leading), ..Default::default() },
            })
            .collect(),
        paragraphs: paragraphs
            .iter()
            .enumerate()
            .map(|(i, &(_, _, leading_reference))| ParagraphRun { len: len(i), style: ParagraphStyle { leading_reference, ..Default::default() } })
            .collect(),
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 900.0, height: 900.0 },
        ..Default::default()
    }
}

/// The distances between the lines.
fn steps(layer: &TextLayer) -> Vec<f32> {
    let mut e = TextEngine::new();
    e.register_font_data_as(crate::first_baseline_tests::face_without_d(0.716), "Cap");
    let l = e.layout(layer, 72.0);
    l.lines.windows(2).map(|w| w[1].baseline - w[0].baseline).collect()
}

#[track_caller]
fn measured(layer: &TextLayer, expected: &[f32]) {
    let got = steps(layer);
    assert!(got.len() == expected.len() && got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.3), "{got:?}, measured {expected:?}");
}

#[test]
fn lines_stand_where_the_reference_puts_them() {
    // The upper line's leading, from top to top.
    measured(&layer(&[(18.0, 20.0, T), (18.0, 30.0, T), (18.0, 50.0, T), (18.0, 25.0, T)]), &[20.0, 30.0, 50.0]);
    measured(&layer(&[(18.0, 40.0, T), (36.0, 40.0, T), (18.0, 40.0, T)]), &[55.25, 24.75]);
    // The lower line's leading, from baseline to baseline.
    measured(&layer(&[(18.0, 20.0, B), (18.0, 30.0, B), (18.0, 50.0, B), (18.0, 25.0, B)]), &[30.0, 50.0, 25.0]);
    // Where the choice changes, the lower line's paragraph decides.
    measured(&layer(&[(18.0, 30.0, T), (36.0, 50.0, B), (18.0, 25.0, T), (36.0, 60.0, B)]), &[50.0, 34.5, 60.0]);
    // Vertical columns: from right edge to right edge.
    let columns = TextLayer { orientation: Orientation::Vertical, ..layer(&[(100.0, 150.0, T), (50.0, 150.0, T)]) };
    let columns = TextLayer { shape: TextShape::Box { x: -900.0, y: 0.0, width: 900.0, height: 900.0 }, ..columns };
    measured(&columns, &[125.0]);
}

#[test]
fn a_saved_psd_keeps_the_choice() {
    let saved = crate::psd::build_tysh(&layer(&[(18.0, 20.0, T), (18.0, 30.0, B)]), 72.0, None).unwrap();
    let opened = crate::psd::text_layer_from_tysh(&saved, 72.0).unwrap();
    assert_eq!(opened.paragraph_runs().iter().map(|p| p.style.leading_reference).collect::<Vec<_>>(), [T, B]);
}
