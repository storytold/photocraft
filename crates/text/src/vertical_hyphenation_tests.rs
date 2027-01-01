//! Paragraph › Hyphenate in vertical type (#29154): a word breaks at the end of a column, with a
//! turned hyphen under its last letter.

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextRun, TextShape};

use crate::layout::GlyphOrient;
use crate::render::Rendered;
use crate::{TextEngine, TextLayout};

const TEXT: &str = "Extraordinary international communication representatives demonstrated considerable understanding.";
const HEIGHT: f32 = 380.0;

fn column_text(rotate_roman: bool, hyphenate: bool) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 16.0, rotate_roman, ..Default::default() };
    TextLayer {
        text: TEXT.into(),
        runs: vec![TextRun { len: TEXT.len(), style }],
        paragraphs: vec![ParagraphRun { len: TEXT.len(), style: ParagraphStyle { hyphenate, ..Default::default() } }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 150.0, height: HEIGHT },
        orientation: Orientation::Vertical,
        ..Default::default()
    }
}

/// The left, top, right and bottom of the ink in the column centred on `middle`, between `y0` and `y1`.
fn ink(r: &Rendered, middle: f32, y0: f32, y1: f32) -> [i32; 4] {
    let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for y in y0 as i32..y1.ceil() as i32 {
        for x in (middle - 8.0) as i32..(middle + 8.0) as i32 {
            if r.rect.contains(x, y) && r.surface.rgba(x, y)[3] > 0.3 {
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            }
        }
    }
    b
}

fn cluster_starts(l: &TextLayout) -> Vec<usize> {
    let mut starts: Vec<usize> = l.clusters.iter().map(|c| c.range.start).collect();
    starts.sort_unstable();
    starts
}

#[test]
fn columns_end_in_a_turned_hyphen_centred_under_the_last_letter() {
    // Built without craft-i18n's hyphenation data (CRAFT_I18N_DIR) there are no points to test.
    if craft::proof::hyphen::hyphen_points_in("international", &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let mut e = TextEngine::new();
    for rotate_roman in [false, true] {
        let off = e.layout(&column_text(rotate_roman, false), 72.0);
        let (on, drawn) = e.render(&column_text(rotate_roman, true), 72.0, PixelFormat::RGBA8);
        assert_eq!(cluster_starts(&on), cluster_starts(&off), "the hyphen is not part of the text");
        assert!(on.lines.iter().all(|l| l.x1 <= HEIGHT + 1e-3), "outside the box: {:?}", on.lines);

        let mut hyphens = 0;
        for line in &on.lines {
            let glyphs: Vec<_> = on.glyphs.iter().zip(&on.glyph_ranges).filter(|(_, r)| r.end == line.range.end).map(|(g, _)| g).collect();
            let [letter, hyphen] = glyphs[..] else { continue };
            hyphens += 1;
            assert_eq!(hyphen.orient, GlyphOrient::Rotated);
            if rotate_roman {
                assert!((hyphen.x - letter.x).abs() < 1e-3, "on the letters' baseline: {letter:?} {hyphen:?}");
                continue;
            }
            assert_eq!(letter.orient, GlyphOrient::Upright);
            let [x0, y0, x1, y1] = ink(&drawn, -line.baseline, hyphen.y, line.x1);
            assert!(y1 - y0 > x1 - x0, "a vertical stroke: {:?}", [x0, y0, x1, y1]);
            let above = ink(&drawn, -line.baseline, hyphen.y - 16.0, hyphen.y);
            assert!((x0 + x1 - above[0] - above[2]).abs() <= 3, "centred under {above:?}: {:?}", [x0, y0, x1, y1]);
        }
        assert!(hyphens > 0, "no word hyphenated: {:?}", on.lines);
        if !rotate_roman {
            // As measured in the reference application, "interna-" ends the first column.
            assert!(TEXT[..on.lines[0].range.end].ends_with(" interna"), "{:?}", on.lines);
        }
    }
}

/// The hyphen of a word with Roman letters set upright follows the letter it ends the column
/// after: a halfwidth katakana letter stays turned (it keeps the turned class), so the hyphen is
/// turned on its baseline too, not centred under the upright "A" before it.
#[test]
fn a_hyphen_after_a_turned_halfwidth_letter_turns_with_it() {
    const WORD: &str = "Aｶｷｸternationalcommunication";
    // Built without craft-i18n's hyphenation data (CRAFT_I18N_DIR) there are no points to test.
    if craft::proof::hyphen::hyphen_points_in(WORD, &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let style = CharStyle { font_family: "Inter".into(), size_pt: 16.0, rotate_roman: false, ..Default::default() };
    let mut e = TextEngine::new();
    // The first column ends after the third halfwidth letter ("Aｶｷｸ" is 10 bytes) at some height.
    let mut checked = 0;
    for height in (30..=80).map(|h| h as f32) {
        let layer = TextLayer {
            text: WORD.into(),
            runs: vec![TextRun { len: WORD.len(), style: style.clone() }],
            paragraphs: vec![ParagraphRun { len: WORD.len(), style: ParagraphStyle { hyphenate: true, ..Default::default() } }],
            shape: TextShape::Box { x: 0.0, y: 0.0, width: 150.0, height },
            orientation: Orientation::Vertical,
            ..Default::default()
        };
        let l = e.layout(&layer, 72.0);
        let Some(line) = l.lines.iter().find(|line| line.range.end == "Aｶｷｸ".len()) else { continue };
        let glyphs: Vec<_> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.end == line.range.end).map(|(g, _)| g).collect();
        let [letter, hyphen] = glyphs[..] else { continue };
        checked += 1;
        assert_eq!(letter.orient, GlyphOrient::Rotated, "the halfwidth letter is turned at {height}");
        assert_eq!(hyphen.orient, GlyphOrient::Rotated, "the hyphen turns with its letter at {height}");
        // On the turned letters' baseline, not moved by where the "A" before them is centred.
        assert!((hyphen.x - letter.x).abs() < 2.0, "{letter:?} {hyphen:?} at {height}");
    }
    assert!(checked > 0, "no column ends in a hyphen after the halfwidth letters");
}

/// Tsume (#32330) shortens a letter's place in the column, not the letter: the hyphen stays centred under it.
#[test]
fn a_hyphen_stays_centred_under_a_letter_tightened_by_tsume() {
    const WORD: &str = "internationalcommunication";
    // Built without craft-i18n's hyphenation data (CRAFT_I18N_DIR) there are no points to test.
    if craft::proof::hyphen::hyphen_points_in(WORD, &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let mut e = TextEngine::new();
    // How far across the column the hyphen is from the letter above it, by that letter's glyph.
    let mut offsets = |tsume: f32| {
        let mut found = std::collections::HashMap::new();
        for height in (60..=200).step_by(10) {
            let style = CharStyle { font_family: "Inter".into(), size_pt: 16.0, rotate_roman: false, tsume, ..Default::default() };
            let layer = TextLayer {
                text: WORD.into(),
                runs: vec![TextRun { len: WORD.len(), style }],
                paragraphs: vec![ParagraphRun { len: WORD.len(), style: ParagraphStyle { hyphenate: true, ..Default::default() } }],
                shape: TextShape::Box { x: 0.0, y: 0.0, width: 400.0, height: height as f32 },
                orientation: Orientation::Vertical,
                ..Default::default()
            };
            let l = e.layout(&layer, 72.0);
            for line in &l.lines {
                let glyphs: Vec<_> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.end == line.range.end).map(|(g, _)| g).collect();
                if let [letter, hyphen] = glyphs[..] {
                    found.insert(letter.id, hyphen.x - letter.x);
                }
            }
        }
        found
    };
    let (none, full) = (offsets(0.0), offsets(1.0));
    let both: Vec<_> = none.iter().filter_map(|(id, a)| full.get(id).map(|b| (*a, *b))).collect();
    assert!(!both.is_empty(), "no letter ends a column in both: {none:?} {full:?}");
    assert!(both.iter().all(|(a, b)| (a - b).abs() < 0.05), "the hyphen moved: {both:?}");
}
