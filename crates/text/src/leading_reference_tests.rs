//! #31473: where lines stand with Top-to-Top and Bottom-to-Bottom leading, against positions
//! measured in the reference application, and that a saved PSD keeps the choice.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, FontBaseline, LeadingReference, Orientation, ParagraphRun, ParagraphStyle, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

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

/// `layer` laid out with `face` as its font.
fn laid(layer: &TextLayer, face: Vec<u8>) -> TextLayout {
    let mut e = TextEngine::new();
    e.register_font_data_as(face, "Cap");
    e.layout(layer, 72.0)
}

/// The baselines of the lines (for vertical type, the columns' centres).
fn baselines(layer: &TextLayer) -> Vec<f32> {
    laid(layer, crate::first_baseline_tests::face_without_d(0.716)).lines.iter().map(|l| l.baseline).collect()
}

#[track_caller]
fn measured(layer: &TextLayer, expected: &[f32]) {
    let got: Vec<f32> = baselines(layer).windows(2).map(|w| w[1] - w[0]).collect();
    assert!(got.len() == expected.len() && got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.3), "{got:?}, measured {expected:?}");
}

#[test]
fn lines_stand_where_the_reference_puts_them() {
    // The upper line's leading, from top to top.
    measured(&layer(&[(18.0, 20.0, T), (18.0, 30.0, T), (18.0, 50.0, T), (18.0, 25.0, T)]), &[20.0, 30.0, 50.0]);
    measured(&layer(&[(18.0, 40.0, T), (36.0, 40.0, T), (18.0, 40.0, T)]), &[55.25, 24.75]);
    // Superscript does not lower a line's top, and the largest type of a line counts.
    let mut mixed = layer(&[(18.0, 40.0, T), (36.0, 40.0, T), (18.0, 40.0, T)]);
    mixed.runs[1].style.baseline = FontBaseline::Superscript;
    measured(&mixed, &[55.25, 24.75]);
    mixed.text.insert(3, 'H');
    mixed.runs[2].len += 1;
    mixed.paragraphs[1].len += 1;
    mixed.runs.swap(1, 2);
    mixed.runs[1].len = 1;
    mixed.runs[2].len = 2;
    let small = mixed.runs[1].style.clone();
    mixed.runs.push(TextRun { len: 1, style: small });
    measured(&mixed, &[55.25, 24.75]);
    // A small line steps back up under a large one, but not above the box; the first line stays. In
    // a face with a 'd', whose height places the first line, as in the measured one.
    let tight = |choice| laid(&layer(&[(100.0, 10.0, choice), (10.0, 10.0, choice), (10.0, 20.0, choice)]), crate::fonts::INTER_REGULAR.to_vec());
    let lines = |l: &TextLayout| l.lines.iter().map(|l| l.baseline).collect::<Vec<_>>();
    let small_up = tight(T);
    let (top, bottom) = (lines(&small_up), lines(&tight(B)));
    assert_eq!(top[0], bottom[0]);
    assert!((top[1] - 8.5).abs() < 0.3 && (top[2] - 18.5).abs() < 0.3, "{top:?}, measured 8.5 and 18.5");
    // The caret goes to the small line that is clicked, not the large one around it.
    assert!((2..4).contains(&small_up.hit_test_line(1.0, top[1] - 4.0)), "the second line");
    let middle = laid(&layer(&[(100.0, 45.0, T), (10.0, 10.0, T)]), crate::fonts::INTER_REGULAR.to_vec());
    for up in [1.0, 7.0] {
        assert!(middle.hit_test_line(1.0, middle.lines[1].baseline - up) >= 2, "the small line in the middle of the large one");
    }
    // Auto leading of a superscript line counts from its type size.
    let mut auto = layer(&[(50.0, 0.0, T), (50.0, 0.0, T)]);
    auto.runs.iter_mut().for_each(|r| r.style.leading_pt = None);
    auto.runs[0].style.baseline = FontBaseline::Superscript;
    measured(&auto, &[60.0]);
    // Bottom-to-Bottom paragraphs stand as they do without a Top-to-Top one in the layer, also
    // superscript with auto leading and an empty last line.
    let below_a = |choice| {
        let mut l = layer(&[(18.0, 20.0, choice), (50.0, 0.0, B), (50.0, 0.0, B), (30.0, 0.0, B)]);
        l.runs[1..].iter_mut().for_each(|r| r.style.leading_pt = None);
        l.runs[2].style.baseline = FontBaseline::Superscript;
        l.text.pop();
        (l.runs[3].len, l.paragraphs[3].len) = (0, 0);
        baselines(&l)
    };
    assert_eq!(below_a(T), below_a(B));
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

/// The reference application takes paragraph settings from the document's text block: a choice set
/// on a file that has one is written there too, for its own paragraph only.
#[test]
fn an_edited_choice_reaches_the_files_text_block() {
    use crate::engine_data::Value as E;
    let settings = "/0 << /0 << /0 () /5 << /0 2 /8 0 >> >> >>";
    let block = format!(
        "/1 << /1 [ << /0 << /0 (H\rH\r) /5 << /0 [ << {settings} /1 4 >> ] >> /6 << /0 [ << /0 << >> /1 4 >> ] >> >> /1 << /0 [ << /0 0 >> ] >> >> ] >>"
    );
    let choice = |second| layer(&[(18.0, 20.0, B), (18.0, 30.0, second)]);
    let written = |second: TextLayer| {
        let out = crate::psd::build_txt2(&[(0, &second)], Some(block.as_bytes()));
        let object = crate::psd::parse_txt2(&out).unwrap().path(&["1", "1"]).and_then(E::as_array).unwrap()[0].clone();
        let number = |r: &E, path: &[&str]| r.path(path).and_then(E::as_i64).unwrap();
        let runs = object.path(&["0", "5", "0"]).and_then(E::as_array).unwrap().to_vec();
        runs.iter().map(|r| (number(r, &["1"]), number(r, &["0", "0", "5", "8"]), number(r, &["0", "0", "5", "0"]))).collect::<Vec<_>>()
    };
    assert_eq!(written(choice(B)), [(4, 0, 2)], "nothing to change");
    assert_eq!(written(choice(T)), [(2, 0, 2), (2, 1, 2)], "(length, choice, alignment kept)");
    // Opening goes by the block too, and an untouched layer whose record differs changes nothing.
    let record = crate::psd::set_text_index(&crate::psd::build_tysh(&choice(T), 72.0, None).unwrap(), 0).unwrap();
    let mut opened = crate::psd::text_layer_from_tysh(&record, 72.0).unwrap();
    crate::psd::apply_txt2(&mut opened, &record, &crate::psd::parse_txt2(block.as_bytes()).unwrap());
    assert_eq!(opened.paragraph_runs().iter().map(|p| p.style.leading_reference).collect::<Vec<_>>(), [B, B]);
    let untouched = TextLayer { psd_raw: Some(std::sync::Arc::new(crate::psd::build_tysh(&choice(B), 72.0, None).unwrap())), ..choice(T) };
    assert_eq!(written(untouched), [(4, 0, 2)], "not edited since its record was made");
    // A block whose runs hold no settings takes the leading and the hyphenation, in one save or one
    // after the other, and so does one that is only kept because a style can't be written.
    let bare = block.replace(settings, "/0 << >>");
    let mut both = choice(T);
    both.paragraphs[1].style.hyphenate_word_size = 10;
    let last = |out: &[u8]| {
        let runs = crate::psd::parse_txt2(out).unwrap().path(&["1", "1"]).and_then(E::as_array).unwrap()[0].path(&["0", "5", "0"]).cloned().unwrap();
        let last = runs.as_array().unwrap().last().unwrap().path(&["0", "0", "5"]).cloned().unwrap();
        ["8", "10"].map(|key| last.get(key).and_then(E::as_i64))
    };
    let first = crate::psd::build_txt2(&[(0, &choice(T))], Some(bare.as_bytes()));
    for previous in [bare.as_bytes(), &first] {
        assert_eq!(last(&crate::psd::build_txt2(&[(0, &both)], Some(previous))), [Some(1), Some(10)]);
        assert_eq!(last(&crate::psd::keep_txt2(&[(0, &both)], Some(previous))), [Some(1), Some(10)]);
    }
    // Every other paragraph of very many: each choice is written.
    let many: Vec<_> = (0..2000).map(|i| (18.0, 20.0, if i % 2 == 0 { B } else { T })).collect();
    let text = "H\r".repeat(many.len());
    let long = block.replace("H\rH\r", &text).replace("/1 4", "/1 4000").replace("/8 0", &(20..60).map(|k| format!("/{k} 0 ")).collect::<String>());
    let written = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer(&many))], Some(long.as_bytes()))).unwrap();
    let runs = written.path(&["1", "1"]).and_then(E::as_array).unwrap()[0].path(&["0", "5", "0"]).cloned().unwrap();
    assert_eq!(runs.as_array().unwrap().iter().filter(|r| r.path(&["0", "0", "5", "8"]).and_then(E::as_i64) == Some(1)).count(), 1000);
}
