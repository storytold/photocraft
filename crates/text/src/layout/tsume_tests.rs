//! Tsume (#32330) in laid-out text: the blank beside each character, in the line and before it is broken.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, SpacingRange, TextRun, TextShape};
use skrifa::MetadataProvider;

use crate::TextEngine;
use crate::layout::TextLayout;

fn layer(text: &str, tsume: f32) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 100.0, tsume, ..Default::default() };
    TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }
}

/// The left and right ends of the ink of glyph `i`.
fn ink(layout: &TextLayout, i: usize) -> (f32, f32) {
    let (glyph, face) = (layout.glyphs[i], &layout.faces[0]);
    let font = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index).unwrap();
    let coords: Vec<_> = face.coords.iter().map(|&c| skrifa::instance::NormalizedCoord::from_bits(c)).collect();
    let upem = f32::from(font.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::new(&coords)).units_per_em);
    let [left, _, right, _] = crate::optical::ink_bounds(&font, &coords, glyph.id, 0.0).unwrap().map(|v| v * face.size_px / upem);
    (glyph.x + left, glyph.x + right)
}

/// Each side of a character loses the share the setting names, down to its ink at 100 %; a space keeps its width.
/// Lines are broken at the tightened widths.
#[test]
fn tsume_takes_its_share_of_the_blank_beside_each_character() {
    let mut e = TextEngine::new();
    let [none, half, full] = [0.0, 0.5, 1.0].map(|tsume| e.layout(&layer("HH H", tsume), 72.0));
    let gap = |l: &TextLayout| ink(l, 1).0 - ink(l, 0).1;
    assert!(gap(&none) > 1.0, "the letters have blank between them");
    assert!((gap(&half) - gap(&none) / 2.0).abs() < 0.05, "{} is half of {}", gap(&half), gap(&none));
    assert!(gap(&full).abs() < 0.05, "the ink touches: {}", gap(&full));
    assert!((ink(&full, 0).0 - full.clusters[0].x).abs() < 0.05, "the ink starts where the line does");
    assert!((full.clusters[2].advance - none.clusters[2].advance).abs() < 0.05, "a space keeps its width");

    // Faux bold's heavier ink leaves less blank to take from.
    let mut bold = |tsume| {
        let mut l = layer("H", tsume);
        l.runs[0].style.faux_bold = true;
        e.layout(&l, 72.0).clusters[0].advance
    };
    let (plain_cut, bold_cut) = (none.clusters[0].advance - full.clusters[0].advance, bold(0.0) - bold(1.0));
    assert!(bold_cut > 0.0 && bold_cut < plain_cut, "{bold_cut} is less than {plain_cut}");

    let width = none.clusters[0].advance * 4.5;
    let mut lines = |tsume| {
        let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 900.0 };
        let layout = e.layout(&TextLayer { shape, ..layer("HHHHHHHHHH", tsume) }, 72.0);
        assert!(layout.lines.iter().all(|l| l.x1 - l.x0 <= width + 0.5), "every line stays inside the box");
        layout.lines[0].range.len()
    };
    assert!(lines(1.0) > lines(0.0), "a tightened line holds more characters");
}

/// Tsume keeps the font's own kerning and ligatures, and the paragraph's word and letter spacing: a trace of it leaves
/// every glyph where it was.
#[test]
fn a_trace_of_tsume_leaves_the_shaping_alone() {
    let mut e = TextEngine::new();
    let text = "AVATAR To office";
    let share = |desired| SpacingRange { minimum: desired, desired, maximum: desired };
    let spaced = ParagraphStyle { word_spacing: share(3.0), letter_spacing: share(0.5), ..Default::default() };
    for style in [ParagraphStyle::default(), spaced] {
        let [none, trace] = [0.0, 0.001].map(|tsume| {
            let paragraphs = vec![ParagraphRun { len: text.len(), style: style.clone() }];
            e.layout(&TextLayer { paragraphs, ..layer(text, tsume) }, 72.0)
        });
        let ids = |l: &TextLayout| l.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids(&none), ids(&trace));
        for (a, b) in none.glyphs.iter().zip(&trace.glyphs) {
            assert!((a.x - b.x).abs() < 0.5, "{} moved to {}", a.x, b.x);
        }
    }
}

/// Roman text turned along a column tightens as in a row. Faux bold leaves less blank there too, and still less beside
/// a character standing upright.
#[test]
fn faux_bold_leaves_less_blank_in_a_column() {
    let mut e = TextEngine::new();
    // How much less of a bold H tsume takes away than of a plain one.
    let mut kept = |orientation, rotate_roman| {
        let [plain, bold] = [false, true].map(|faux_bold| {
            let [none, full] = [0.0, 1.0].map(|tsume| {
                let mut l = TextLayer { orientation, ..layer("H", tsume) };
                l.runs[0].style = CharStyle { faux_bold, rotate_roman, ..l.runs[0].style.clone() };
                e.layout(&l, 72.0).clusters[0].advance
            });
            none - full
        });
        plain - bold
    };
    let row = kept(Orientation::Horizontal, false);
    let (turned, upright) = (kept(Orientation::Vertical, true), kept(Orientation::Vertical, false));
    assert!(row > 0.1, "{row}");
    assert!((turned - row).abs() < 0.05, "{turned} is {row}");
    assert!((upright - 2.0 * row).abs() < 0.05, "{upright} is twice {row}");
}

/// A ligature stays one, and the letters after it stand at their carets.
#[test]
fn a_ligature_stays_joined_with_tsume() {
    let mut e = TextEngine::new();
    e.fonts.register_font_data_as(crate::hyphen_tests::ligature_font('f', 'f'), "Ligature Test");
    let mut l = layer("off H", 1.0);
    l.runs[0].style.font_family = "Ligature Test".into();
    let full = e.layout(&l, 72.0);
    assert_eq!(full.glyphs.len(), 4, "the font joins the two letters");
    let mut l = layer("ffH", 1.0);
    l.runs[0].style.font_family = "Ligature Test".into();
    let full = e.layout(&l, 72.0);
    assert!((ink(&full, 1).0 - full.clusters[2].x).abs() < 0.05, "{} is at {}", ink(&full, 1).0, full.clusters[2].x);
    assert!((ink(&full, 0).1 - ink(&full, 1).0).abs() < 0.05, "the ink touches");
    // Also where another colour starts a glyph run of its own after it.
    let mut red = l.runs[0].style.clone();
    red.color = photocraft_color::Color::rgb(1.0, 0.0, 0.0);
    l.runs = vec![TextRun { len: 2, style: l.runs[0].style.clone() }, TextRun { len: 1, style: red }];
    let two = e.layout(&l, 72.0);
    assert!((two.glyphs[1].x - full.glyphs[1].x).abs() < 0.05, "{} is at {}", two.glyphs[1].x, full.glyphs[1].x);
    // And where the setting changes inside it.
    let part = CharStyle { tsume: 0.5, ..l.runs[0].style.clone() };
    l.runs = vec![TextRun { len: 1, style: l.runs[0].style.clone() }, TextRun { len: 2, style: part }];
    let part = e.layout(&l, 72.0);
    assert_eq!(part.glyphs.len(), 2, "the letters stay joined");
    assert!((0.0..part.clusters[2].advance).contains(&(ink(&part, 1).0 - part.clusters[2].x)), "the H stands at its caret");
}

/// A character without tsume keeps its kerning with a tightened one, also when the line is broken.
#[test]
fn a_plain_character_keeps_its_kerning_before_a_tightened_one() {
    let mut e = TextEngine::new();
    let mut second = |tsume| {
        let mut l = layer("To", 0.0);
        l.runs = vec![TextRun { len: 1, style: l.runs[0].style.clone() }, TextRun { len: 1, style: CharStyle { tsume, ..l.runs[0].style.clone() } }];
        e.layout(&l, 72.0).clusters[1].x
    };
    assert!((second(0.0) - second(1.0)).abs() < 0.05);

    let mut l = layer("HTo", 0.0);
    l.runs = vec![TextRun { len: 2, style: l.runs[0].style.clone() }, TextRun { len: 1, style: CharStyle { tsume: 1.0, ..l.runs[0].style.clone() } }];
    let line = e.layout(&l, 72.0).lines[0].clone();
    l.shape = TextShape::Box { x: 0.0, y: 0.0, width: line.x1 - line.x0 + 0.5, height: 900.0 };
    assert_eq!(e.layout(&l, 72.0).lines.len(), 1, "a box as wide as the text holds it");

    // Letters that lose the same kerning are shaped together again, and count it once.
    let l = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 400.0, height: 900.0 }, ..layer("TyTyTyTyTyTyTyTyTyTy", 0.1) };
    let l = e.layout(&l, 72.0);
    assert!(l.lines.len() > 1 && l.lines.iter().all(|l| l.x1 - l.x0 <= 400.5), "{:?}", l.lines);
}

/// A line that ends inside a long word stays inside the box, whatever the blank of its letters.
#[test]
fn a_long_word_of_uneven_letters_stays_inside_the_box() {
    let mut e = TextEngine::new();
    for (text, width, scale) in [("vvvvvvvvvvHHHHHHHHHH", 400.0, 1.0), ("vvvvvvvvvvHHHHHHHHHH", 1200.0, 3.0)] {
        let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 2000.0 };
        let mut t = TextLayer { shape, ..layer(text, 1.0) };
        t.runs[0].style.horizontal_scale = scale;
        let l = e.layout(&t, 72.0);
        assert!(l.lines.len() > 1 && l.lines.iter().all(|l| l.x1 - l.x0 <= width + 0.5), "{text} at {scale}: {:?}", l.lines);
    }
}

/// In a column the blank goes along it; across it the characters stay where they are.
#[test]
fn tsume_tightens_a_column_along_its_length_only() {
    let mut e = TextEngine::new();
    let [none, full] = [0.0, 1.0].map(|tsume| {
        let l = TextLayer { orientation: Orientation::Vertical, ..layer("HH", tsume) };
        e.layout(&l, 72.0)
    });
    let step = |l: &TextLayout| l.glyphs[1].y - l.glyphs[0].y;
    assert!(step(&full) > 0.0 && step(&full) < step(&none), "{} is less than {}", step(&full), step(&none));
    assert!(full.glyphs[0].y < none.glyphs[0].y, "the ink starts where the column does");
    assert!((none.glyphs[0].x - full.glyphs[0].x).abs() < 0.05, "{} moved to {}", none.glyphs[0].x, full.glyphs[0].x);
}

/// Tsume takes only the blank beside the ink as it is drawn, slanted by faux italic or by the renderer for a family
/// without an italic: at 100 % a side with blank left has none, and a side the slant reaches past keeps its overhang.
#[test]
fn tsume_leaves_a_slanted_character_its_ink() {
    let mut e = TextEngine::new();
    // The blank before and after the drawn ink of `text` along the line, and its advance.
    let mut blank = |text: &str, orientation, style: &CharStyle, tsume| {
        let mut l = TextLayer { orientation, ..layer(text, tsume) };
        l.runs[0].style = CharStyle { tsume, ..style.clone() };
        let layout = e.layout(&l, 72.0);
        let ink = crate::render::ink_bounds(&layout).unwrap().map(|v| v as f32);
        let (start, end) = if orientation == Orientation::Vertical { (ink[1], ink[3]) } else { (ink[0], ink[2]) };
        let cell = &layout.clusters[0];
        (start - cell.x, cell.x + cell.advance - end, cell.advance)
    };
    let plain = CharStyle { rotate_roman: true, ..layer("H", 0.0).runs[0].style.clone() };
    let faux = CharStyle { faux_italic: true, ..plain.clone() };
    let styles = [
        faux.clone(),
        CharStyle { italic: true, ..plain.clone() },
        CharStyle { italic: true, ..faux.clone() },
        CharStyle { horizontal_scale: 2.0, ..faux.clone() },
        CharStyle { vertical_scale: 2.0, ..faux.clone() },
    ];
    for orientation in [Orientation::Horizontal, Orientation::Vertical] {
        for style in &styles {
            // The slant fills part of the blank after a full stop, all of it after an H, and reaches out before a p.
            for text in [".", "H", "p"] {
                let (none, full) = (blank(text, orientation, style, 0.0), blank(text, orientation, style, 1.0));
                let about = format!("{text} {orientation:?} {style:?}: {none:?} became {full:?}");
                assert!((full.0 - none.0.min(0.0)).abs() < 0.05, "before {about}");
                assert!((full.1 - none.1.min(0.0)).abs() < 0.05, "after {about}");
            }
        }
        let overhang = blank("H", orientation, &faux, 0.0).1;
        assert!(overhang < 0.0, "the slant fills the blank after an H: {overhang}");
    }

    // Upright in a column the slant goes across it and changes nothing.
    let [straight, slanted] = [&plain, &faux].map(|style| {
        let style = CharStyle { rotate_roman: false, ..style.clone() };
        blank("H", Orientation::Vertical, &style, 0.0).2 - blank("H", Orientation::Vertical, &style, 1.0).2
    });
    assert!(straight > 0.0 && (straight - slanted).abs() < 0.05, "{slanted} is {straight}");

    // The same character straight and slanted in one word.
    let part = |style: &CharStyle| TextRun { len: 1, style: CharStyle { tsume: 1.0, ..style.clone() } };
    let alone = [&plain, &faux].map(|style| blank(".", Orientation::Horizontal, style, 1.0).2);
    let both = e.layout(&TextLayer { runs: vec![part(&plain), part(&faux)], ..layer("..", 1.0) }, 72.0);
    for (cluster, alone) in both.clusters.iter().zip(alone) {
        assert!((cluster.advance - alone).abs() < 0.05, "{} is {alone}", cluster.advance);
    }
}
