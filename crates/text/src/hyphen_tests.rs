//! Paragraph › Hyphenate (#8942): paragraph text breaks words at their hyphenation points, in
//! the text's language, and draws a hyphen where it does.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

/// The hyphenation data is embedded from craft-i18n (`CRAFT_I18N_DIR`), as CI and releases build;
/// without it there are no hyphenation points to test.
pub(crate) fn has_hyphenation_data() -> bool {
    let found = !craft::proof::hyphen::hyphen_points_in("hyphenation", &Default::default(), craft::proof::ProofLang::En).is_empty();
    if !found {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
    }
    found
}

fn layer(text: &str, language: Option<&str>, shape: TextShape, hyphenate: bool) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, language: language.map(str::to_string), ..Default::default() };
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style }],
        // Limits that let short words and small gaps hyphenate: these tests are about the hyphens.
        paragraphs: vec![ParagraphRun {
            len: text.len(),
            style: ParagraphStyle { hyphenate, hyphenate_word_size: 4, hyphenation_zone: 0.0, ..Default::default() },
        }],
        shape,
        ..Default::default()
    }
}

fn boxed(width: f32) -> TextShape {
    TextShape::Box { x: 0.0, y: 0.0, width, height: 1000.0 }
}

/// Width of `text` set as point text.
fn point_width(e: &mut TextEngine, text: &str) -> f32 {
    let l = e.layout(&layer(text, None, TextShape::Point, false), 72.0);
    l.lines.iter().map(|l| l.x1 - l.x0).fold(0.0, f32::max)
}

/// Whether line `i` ends between two letters of a word.
fn ends_inside_a_word(text: &str, l: &TextLayout, i: usize) -> bool {
    let end = l.lines[i].range.end;
    let (before, after) = (text[..end].chars().next_back(), text[end..].chars().next());
    before.is_some_and(char::is_alphabetic) && after.is_some_and(char::is_alphabetic)
}

/// The glyphs of line `i`, by their text ranges' line.
fn line_glyphs(l: &TextLayout, i: usize) -> impl Iterator<Item = (&crate::PlacedGlyph, &std::ops::Range<usize>)> {
    let r = l.lines[i].range.clone();
    l.glyphs.iter().zip(&l.glyph_ranges).filter(move |(_, gr)| gr.start >= r.start && gr.end <= r.end)
}

#[test]
fn hyphenate_breaks_words_with_a_hyphen_inside_the_box() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "The international communication of hyphenation";
    // Every word fits a line on its own, so only hyphenation breaks inside one.
    let widest = text.split(' ').map(|w| point_width(&mut e, w)).fold(0.0, f32::max);
    let width = widest + 2.0;
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;

    let off = e.layout(&layer(text, None, boxed(width), false), 72.0);
    assert!((0..off.lines.len()).all(|i| !ends_inside_a_word(text, &off, i)), "{:?}", off.lines);
    assert!(!off.glyphs.iter().any(|g| g.id == hyphen_id));

    let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
    let split: Vec<usize> = (0..on.lines.len()).filter(|&i| ends_inside_a_word(text, &on, i)).collect();
    assert!(!split.is_empty(), "no word hyphenated: {:?}", on.lines);
    for &i in &split {
        // The line's last glyph is a hyphen, belonging to the line's last letter.
        let (last, range) = line_glyphs(&on, i).max_by(|a, b| a.0.x.total_cmp(&b.0.x)).expect("glyphs on the line");
        assert_eq!(last.id, hyphen_id, "line {i} {:?}", on.lines[i]);
        assert_eq!(range.end, on.lines[i].range.end);
    }
    // Only the hyphens at line ends are drawn.
    assert_eq!(on.glyphs.iter().filter(|g| g.id == hyphen_id).count(), split.len());
    for line in &on.lines {
        assert!(line.x0 >= -1e-3 && line.x1 <= width + 1e-3, "{line:?} outside {width}");
    }
    // Hyphenation fills the lines: no more lines than without it.
    assert!(on.lines.len() <= off.lines.len());
}

/// The soft hyphens the layout inserts don't move layer offsets: lines cover the text without
/// gaps, carets stop at the same characters, and every glyph belongs to a caret cluster.
#[test]
fn hyphenation_keeps_text_offsets() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Extraordinary hyphenation everywhere, internationally";
    let off = e.layout(&layer(text, None, boxed(150.0), false), 72.0);
    let on = e.layout(&layer(text, None, boxed(150.0), true), 72.0);
    assert_ne!(on.lines, off.lines, "hyphenation changed no line");
    assert_eq!(on.lines.first().map(|l| l.range.start), Some(0));
    assert_eq!(on.lines.last().map(|l| l.range.end), Some(text.len()));
    for w in on.lines.windows(2) {
        assert_eq!(w[0].range.end, w[1].range.start);
    }
    let starts = |l: &TextLayout| {
        let mut s: Vec<usize> = l.clusters.iter().map(|c| c.range.start).collect();
        s.sort_unstable();
        s
    };
    assert_eq!(starts(&on), starts(&off));
    assert_eq!(on.glyphs.len(), on.glyph_ranges.len());
    for range in &on.glyph_ranges {
        assert!(on.clusters.iter().any(|c| c.range == *range), "no cluster for {range:?}");
    }
}

/// Words hyphenate by their own language's rules (the run's language).
#[test]
fn hyphenation_follows_the_text_language() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Diese Rechtschreibung";
    let word = text.find('R').unwrap_or(0);
    let width = point_width(&mut e, "Rechtschreibung") + 2.0;
    let german = e.layout(&layer(text, Some("de-DE"), boxed(width), true), 72.0);
    // Recht·schrei·bung: the first line ends at one of the German word's syllable breaks.
    let end = german.lines[0].range.end;
    assert!([word + 5, word + 11].contains(&end), "{:?}", german.lines);
    // The English patterns don't hyphenate it: the word goes to the next line whole.
    let english = e.layout(&layer(text, Some("en-US"), boxed(width), true), 72.0);
    assert_eq!(english.lines[1].range.start, word, "{:?}", english.lines);
}

/// A word hyphenates by the language of its letters, not of punctuation before them in another
/// run.
#[test]
fn hyphenation_language_comes_from_the_letters_not_leading_punctuation() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Diese (Rechtschreibung)";
    let paren = text.find('(').unwrap_or(0);
    let word = paren + 1;
    let mut t = layer(text, Some("de-DE"), boxed(point_width(&mut e, "Diese (Rechtschrei-") + 2.0), true);
    let de = t.runs[0].style.clone();
    let en = CharStyle { language: Some("en-US".into()), ..de.clone() };
    t.runs = vec![TextRun { len: paren, style: de.clone() }, TextRun { len: 1, style: en }, TextRun { len: text.len() - word, style: de }];
    let l = e.layout(&t, 72.0);
    // Recht·schrei·bung: the German word breaks at one of its syllables.
    let end = l.lines[0].range.end;
    assert!([word + 5, word + 11].contains(&end), "{:?}", l.lines);
}

/// The hyphen drawn at a line's end is part of its letter's extent, as a selection paints it.
#[test]
fn line_end_hyphen_is_inside_its_letters_extent() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "The international communication of hyphenation";
    let width = text.split(' ').map(|w| point_width(&mut e, w)).fold(0.0, f32::max) + 2.0;
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;
    let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
    let split: Vec<usize> = (0..on.lines.len()).filter(|&i| ends_inside_a_word(text, &on, i)).collect();
    assert!(!split.is_empty(), "no word hyphenated: {:?}", on.lines);
    let hyphen_x = point_width(&mut e, "-");
    for i in split {
        let end = on.lines[i].range.end;
        let (hyphen, _) = line_glyphs(&on, i).find(|(g, _)| g.id == hyphen_id).expect("a hyphen ends the line");
        let owner = on.clusters.iter().find(|c| c.line == i && c.range.end == end).expect("the line's last letter");
        assert!(owner.x < hyphen.x && owner.x + owner.advance >= hyphen.x + hyphen_x * 0.5, "{owner:?} vs hyphen at {}", hyphen.x);
    }
}

/// Hyphenation's extra breaks don't use up an area paragraph's passes: text that lays out without
/// hyphenation lays out with it.
#[test]
fn area_hyphenation_hides_no_text_that_fits_without_it() {
    if !has_hyphenation_data() {
        return;
    }
    use photocraft_doc::vector::{Path, Subpath};
    let mut e = TextEngine::new();
    let text = "international communication hyphenation ".repeat(6);
    let text = text.trim_end();
    // Each row: a span too narrow for any word, then a wide one. Every line is planned in the
    // narrow span first and costs a pass to move.
    let path = Path::new(vec![
        Subpath::polygon(&[(0.0, 0.0), (30.0, 0.0), (30.0, 2000.0), (0.0, 2000.0)]),
        Subpath::polygon(&[(60.0, 0.0), (260.0, 0.0), (260.0, 2000.0), (60.0, 2000.0)]),
    ]);
    let off = e.layout(&layer(text, None, TextShape::Area { path: path.clone() }, false), 72.0);
    assert_eq!(off.lines.last().map(|l| l.range.end), Some(text.len()), "{:?}", off.lines);
    let on = e.layout(&layer(text, None, TextShape::Area { path }, true), 72.0);
    assert!((0..on.lines.len()).any(|i| ends_inside_a_word(text, &on, i)), "no word hyphenated: {:?}", on.lines);
    assert_eq!(on.lines.last().map(|l| l.range.end), Some(text.len()), "{:?}", on.lines);
}

/// A box too narrow for a letter and a hyphen leaves no line holding only a soft hyphen: every
/// line has text.
#[test]
fn a_narrow_box_leaves_no_empty_lines() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "international communication hyphenation";
    for width in [10.0, 30.0] {
        let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
        assert!(on.lines.iter().all(|l| l.range.start < l.range.end), "at {width}: {:?}", on.lines);
    }
}

/// A long paragraph in a narrow box keeps hyphenating to its end: settling the hyphens of its
/// lines doesn't run out of passes and drop them all.
#[test]
fn a_long_paragraph_hyphenates_to_its_end() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let words = ["international", "communication", "hyphenation", "extraordinary", "representation", "understanding", "of", "a"];
    let text: Vec<&str> = (0..160).map(|i| words[(i * 5 + i / 7) % words.len()]).collect();
    let text = text.join(" ");
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;
    let widest = words.iter().map(|w| point_width(&mut e, w)).fold(0.0, f32::max);
    for step in 0..12 {
        let width = widest + 2.0 + step as f32 * 7.0;
        let on = e.layout(&layer(&text, None, boxed(width), true), 72.0);
        let split: Vec<usize> = (0..on.lines.len()).filter(|&i| ends_inside_a_word(&text, &on, i)).collect();
        // The last quarter of the lines still has hyphenated ones.
        assert!(split.iter().any(|&i| i >= on.lines.len() * 3 / 4), "at {width}: lines {split:?} of {} hyphenated", on.lines.len());
        for &i in &split {
            let (last, _) = line_glyphs(&on, i).max_by(|a, b| a.0.x.total_cmp(&b.0.x)).expect("glyphs on the line");
            assert_eq!(last.id, hyphen_id, "at {width}: line {i} {:?}", on.lines[i]);
        }
        for line in &on.lines {
            assert!(line.x0 >= -1e-3 && line.x1 <= width + 1e-3, "at {width}: {line:?} outside the box");
        }
    }
}

/// Hyphenate doesn't move the letters of tracked words that aren't broken: the font's kerning
/// still applies across their hyphenation points.
#[test]
fn hyphenate_leaves_unbroken_tracked_words_alone() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Waterway Tolerate advocacy Yesterday keyboard";
    let tracked = |hyphenate: bool, shape: TextShape| {
        let mut t = layer(text, None, shape, hyphenate);
        t.runs[0].style.tracking = 60.0;
        t
    };
    let width = e.layout(&tracked(false, TextShape::Point), 72.0).lines[0].x1 + 20.0;
    let off = e.layout(&tracked(false, boxed(width)), 72.0);
    let on = e.layout(&tracked(true, boxed(width)), 72.0);
    assert_eq!(on.lines.len(), 1, "{:?}", on.lines);
    let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<f32>>();
    assert_eq!(xs(&on), xs(&off));
}

/// Faux bold widens every letter as tracking does, so its unbroken words keep the font's kerning
/// too.
#[test]
fn hyphenate_leaves_unbroken_faux_bold_words_alone() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Waterway Tolerate advocacy Yesterday keyboard";
    let bold = |hyphenate: bool, shape: TextShape| {
        let mut t = layer(text, None, shape, hyphenate);
        t.runs[0].style.faux_bold = true;
        t
    };
    let width = e.layout(&bold(false, TextShape::Point), 72.0).lines[0].x1 + 20.0;
    let off = e.layout(&bold(false, boxed(width)), 72.0);
    let on = e.layout(&bold(true, boxed(width)), 72.0);
    assert_eq!(on.lines.len(), 1, "{:?}", on.lines);
    let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<f32>>();
    assert_eq!(xs(&on), xs(&off));
}

/// Small caps drawn as scaled capitals (the font has none of its own): a hyphenation point
/// changes nothing in a word that is not broken, and a line-end hyphen has its letters' size.
#[test]
fn synthetic_small_caps_hyphenate_at_their_own_size() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let small_caps = |text: &str, hyphenate: bool, shape: TextShape| {
        let mut t = layer(text, None, shape, hyphenate);
        t.runs[0].style.caps = photocraft_doc::text::Caps::SmallCaps;
        t
    };
    let text = "Waterway Tolerate advocacy Yesterday keyboard";
    let width = e.layout(&small_caps(text, false, TextShape::Point), 72.0).lines[0].x1 + 20.0;
    let off = e.layout(&small_caps(text, false, boxed(width)), 72.0);
    let on = e.layout(&small_caps(text, true, boxed(width)), 72.0);
    assert_eq!(on.lines.len(), 1, "{:?}", on.lines);
    let size = |l: &TextLayout, g: &crate::PlacedGlyph| l.faces[g.face as usize].size_px;
    assert!(size(&on, &on.glyphs[1]) < size(&on, &on.glyphs[0]), "the font has small caps of its own");
    let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<f32>>();
    assert_eq!(xs(&on), xs(&off));

    let text = "The international communication of hyphenation";
    let widest = text.split(' ').map(|w| e.layout(&small_caps(w, false, TextShape::Point), 72.0).lines[0].x1).fold(0.0, f32::max);
    let l = e.layout(&small_caps(text, true, boxed(widest + 2.0)), 72.0);
    let split: Vec<usize> = (0..l.lines.len()).filter(|&i| ends_inside_a_word(text, &l, i)).collect();
    assert!(!split.is_empty(), "no word hyphenated: {:?}", l.lines);
    for &i in &split {
        let mut glyphs: Vec<&crate::PlacedGlyph> = line_glyphs(&l, i).map(|(g, _)| g).collect();
        glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
        let [.., letter, hyphen] = glyphs[..] else { panic!("line {i} has no letter and hyphen: {:?}", l.lines[i]) };
        assert_eq!(size(&l, hyphen), size(&l, letter), "line {i} {:?}", l.lines[i]);
    }

    // A combining mark is part of its letter: after a decomposed `ü` the hyphen still has the
    // small letter's size.
    let german = |text: &str, hyphenate: bool, shape: TextShape| {
        let mut t = small_caps(text, hyphenate, shape);
        t.runs[0].style.language = Some("de-DE".into());
        t
    };
    let text = "Bu\u{308}cher Bu\u{308}cher";
    let width = e.layout(&german("Bu\u{308}cher Bu\u{308}-", false, TextShape::Point), 72.0).lines[0].x1 + 2.0;
    let l = e.layout(&german(text, true, boxed(width)), 72.0);
    assert_eq!(l.lines[0].range.end, text.len() - "cher".len(), "{:?}", l.lines);
    let hyphen = line_glyphs(&l, 0).map(|(g, _)| g).max_by(|a, b| a.x.total_cmp(&b.x)).expect("glyphs on the line");
    assert_eq!(size(&l, hyphen), size(&l, &l.glyphs[1]), "{:?}", l.lines);
}

/// A long paragraph in which giving one line room for its hyphen moves the next keeps all its
/// hyphens. Each line's `typog` fits the box but its hyphen doesn't, which only shows once the
/// lines above have settled.
#[test]
fn a_long_paragraph_keeps_its_hyphens() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let mono = |text: &str, shape: TextShape| {
        let mut t = layer(text, None, shape, true);
        t.runs[0].style.font_family = "JetBrains Mono".into();
        t
    };
    let column = e.layout(&mono("0000000000", TextShape::Point), 72.0).lines[0].x1 / 10.0;
    // 30 characters and a half: "24 digits, a space, typog" fills it.
    let width = column * 30.5;
    let groups = 20;
    let text = format!("{} typography{}", "1".repeat(24), format!(" {} typography", "1".repeat(15)).repeat(groups));
    let l = e.layout(&mono(&text, boxed(width)), 72.0);
    let split = (0..l.lines.len()).filter(|&i| ends_inside_a_word(&text, &l, i)).count();
    assert!(split >= groups, "{split} hyphenated lines of {}: {:?}", l.lines.len(), l.lines);
    let hyphen_id = e.layout(&mono("-", TextShape::Point), 72.0).glyphs[0].id;
    assert_eq!(l.glyphs.iter().filter(|g| g.id == hyphen_id).count(), split);
    for line in &l.lines {
        assert!(line.x1 <= width + 1e-3, "{line:?} outside {width}");
    }
}

/// Hyphenate leaves the letters of a line justified by the engine's own stretch where they are
/// without it: the stretch pairs each glyph with its character, and the hidden soft hyphens at the
/// hyphenation points draw no glyph. The last line of a Justify All paragraph is stretched this
/// way, and so is a justified line a forced break ends.
#[test]
fn justified_lines_with_hyphenation_points_stretch_as_without_hyphenate() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<f32>>();
    // The sample needs hyphenation points in its words.
    assert!(craft::proof::hyphen::hyphen_points_in("international", &Default::default(), craft::proof::ProofLang::En).len() > 1);
    for (text, align) in [("international", TextAlign::JustifyAll), ("international communication\u{3}end", TextAlign::JustifyLeft)] {
        for fractional_widths in [true, false] {
            let lay = |hyphenate: bool, align: TextAlign| {
                let mut t = layer(text, None, boxed(500.0), hyphenate);
                t.paragraphs[0].style.align = align;
                t.fractional_widths = fractional_widths;
                t
            };
            let (off, on) = (e.layout(&lay(false, align), 72.0), e.layout(&lay(true, align), 72.0));
            let left = e.layout(&lay(false, TextAlign::Left), 72.0);
            assert_eq!(on.glyphs.len(), off.glyphs.len(), "{text:?}");
            assert_ne!(xs(&off), xs(&left), "{text:?}: the line is stretched");
            for (i, (a, b)) in xs(&on).iter().zip(xs(&off)).enumerate() {
                assert!((a - b).abs() < 0.01, "{text:?} (fractional widths {fractional_widths}): glyph {i} at {a} with Hyphenate on, {b} off");
            }
        }
    }
}

/// A hyphen drawn at the end of a line the engine stretches itself moves with its letter. In
/// area text that does not fit the shape the last line that fits counts as the paragraph's last,
/// and Justify All spreads its letters over the width, though it ends at a hyphenation point.
#[test]
fn a_stretched_line_end_hyphen_stays_with_its_letter() {
    if !has_hyphenation_data() {
        return;
    }
    use photocraft_doc::vector::{Path, Subpath};
    let mut e = TextEngine::new();
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;
    let text = "international communication hyphenation ".repeat(6);
    let text = text.trim_end();
    let mut checked = 0;
    // Shapes of several heights, so the rows run out at different places in the text.
    for height in (60..=240).step_by(6) {
        let h = f64::from(height);
        let path = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (130.0, 0.0), (130.0, h), (0.0, h)])]);
        let mut t = layer(text, None, TextShape::Area { path }, true);
        t.paragraphs[0].style.align = TextAlign::JustifyAll;
        let l = e.layout(&t, 72.0);
        let Some(last) = l.lines.len().checked_sub(1) else { continue };
        let Some((hyphen, _)) = line_glyphs(&l, last).find(|(g, _)| g.id == hyphen_id) else { continue };
        let end = l.lines[last].range.end;
        let owner = l.clusters.iter().find(|c| c.line == last && c.range.end == end).expect("the line's last letter");
        assert!(owner.x < hyphen.x && owner.x + owner.advance >= hyphen.x, "height {h}: {owner:?} vs hyphen at {}", hyphen.x);
        checked += 1;
    }
    assert!(checked > 0, "no shape ended on a hyphen");
}

/// A font that joins the letters `a` and `b` into one glyph, as Inter would with an "ff" ligature
/// of its own: Inter with its substitutions replaced by one `liga` lookup.
pub(crate) fn ligature_font(a: char, b: char) -> Vec<u8> {
    use skrifa::MetadataProvider;
    let mut bytes = crate::fonts::INTER_REGULAR.to_vec();
    // The joined glyph is the one of "m": wider than either letter.
    let [a, b, joined] = {
        let font = skrifa::FontRef::new(&bytes).expect("Inter parses");
        [a, b, 'm'].map(|c| u16::try_from(font.charmap().map(c).expect("Inter has the letter").to_u32()).expect("a 16-bit glyph id"))
    };
    let words = |w: &[u16]| w.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>();
    let gsub = [
        // Header: the script, feature and lookup lists follow at 10, 30 and 44.
        words(&[1, 0, 10, 30, 44]),
        // Script list: the default script, whose default language system has the feature.
        words(&[1]),
        b"DFLT".to_vec(),
        words(&[8, 4, 0, 0, 0xFFFF, 1, 0]),
        // Feature list: `liga`, with the lookup.
        words(&[1]),
        b"liga".to_vec(),
        words(&[8, 0, 1, 0]),
        // Lookup list: one ligature lookup, its substitution with the first letter's coverage, and
        // the ligature set with the second letter and the joined glyph.
        words(&[1, 4, 4, 0, 1, 8, 1, 8, 1, 14, 1, 1, a, 1, 4, joined, 2, b]),
    ]
    .concat();
    let count = u16::from_be_bytes(bytes[4..6].try_into().expect("a table count")) as usize;
    let record = (0..count).map(|i| 12 + i * 16).find(|&r| &bytes[r..r + 4] == b"GSUB").expect("Inter has a GSUB table");
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    let offset = bytes.len() as u32;
    bytes[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[record + 12..record + 16].copy_from_slice(&(gsub.len() as u32).to_be_bytes());
    bytes.extend(gsub);
    bytes
}

/// A word with a hyphenation point inside a ligature (the "ff" of "of-fice" in a font that joins
/// it), and the hyphenation point's letters.
fn ligature_word() -> (&'static str, usize, (char, char)) {
    for word in ["office", "different", "effort", "international", "communication", "hyphenation"] {
        let points = craft::proof::hyphen::hyphen_points_in(word, &Default::default(), craft::proof::ProofLang::En);
        if let Some(&p) = points.first() {
            let at = word.char_indices().nth(p).map_or(word.len(), |(i, _)| i);
            let (before, after) = (word[..at].chars().next_back().unwrap(), word[at..].chars().next().unwrap());
            return (word, at, (before, after));
        }
    }
    panic!("no word has a hyphenation point");
}

fn ligature_layer(text: &str, shape: TextShape, hyphenate: bool) -> TextLayer {
    let mut t = layer(text, None, shape, hyphenate);
    t.runs[0].style.font_family = "Ligature Test".into();
    t
}

/// Hyphenation points inside a ligature (the letters of "of-fice" join in a font with an "ff"
/// ligature, the soft hyphen between them or not): an unbroken word keeps its ligature and its
/// carets, and a line can still end at the point.
#[test]
fn hyphenation_points_inside_a_ligature_break_lines_and_leave_unbroken_words_alone() {
    if !has_hyphenation_data() {
        return;
    }
    let (word, at, (x, y)) = ligature_word();
    let mut e = TextEngine::new();
    assert_eq!(e.fonts.register_font_data_as(ligature_font(x, y), "Ligature Test"), ["Ligature Test"]);
    let joined = e.layout(&ligature_layer(word, TextShape::Point, false), 72.0);
    assert_eq!(joined.glyphs.len(), word.chars().count() - 1, "the font joins {x}{y}: {:?}", joined.clusters);
    // An unbroken word: the same glyphs and carets as with Hyphenate off.
    let off = e.layout(&ligature_layer(word, boxed(400.0), false), 72.0);
    let on = e.layout(&ligature_layer(word, boxed(400.0), true), 72.0);
    assert_eq!(on.lines.len(), 1, "{:?}", on.lines);
    let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<f32>>();
    let carets = |l: &TextLayout| l.clusters.iter().map(|c| (c.range.clone(), c.x, c.advance)).collect::<Vec<_>>();
    assert_eq!(xs(&on), xs(&off));
    assert_eq!(carets(&on), carets(&off));
    // After "ab ", the word fits up to its first point and a hyphen, not whole: the line ends
    // there.
    let text = format!("ab {word}");
    let upto = format!("ab {}-", &word[..at]);
    let width = |e: &mut TextEngine, t: &str| e.layout(&ligature_layer(t, TextShape::Point, false), 72.0).lines[0].x1;
    let (room, whole) = (width(&mut e, &upto) + 1.0, width(&mut e, &text));
    assert!(room < whole - 1.0, "the word does not fit whole: {room} of {whole}");
    let lines = e.layout(&ligature_layer(&text, boxed(room), true), 72.0);
    assert!(lines.lines.len() > 1 && ends_inside_a_word(&text, &lines, 0), "no line ends inside the word: {:?}", lines.lines);
    assert!(lines.lines.iter().all(|l| l.x1 <= room + 0.5), "{:?} in {room}", lines.lines);
}
