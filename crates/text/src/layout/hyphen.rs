//! Paragraph › Hyphenate (#8942): each word's hyphenation points, from craft-proof in the word's
//! language (its run's `language`, else English), become soft hyphens (U+00AD) in the shaped
//! text, where the line breaker may break. A soft hyphen that ends a line is as wide as a hyphen
//! and draws one; the others take no space and draw nothing.

use craft::proof::ProofLang;
use craft::proof::hyphen::{Limits, hyphen_opportunities_including_all_caps};
use photocraft_doc::text::ParagraphStyle;

use super::FORCED_LINE_BREAK;

/// The soft hyphen standing in for a hyphenation point in the shaped text.
pub(super) const SOFT_HYPHEN: &str = "\u{AD}";

/// Most times a paragraph is shaped again to settle the hyphens that end its lines. Past it, the
/// lines that settled keep their hyphens and the rest of the paragraph is laid out without
/// hyphenation.
pub(super) const MAX_HYPHEN_PASSES: usize = 6;

/// Most times a paragraph's lines are broken again, over all its shaping passes, to give a line
/// room for the hyphen that ends it (once for each such line). Past it, a point with no room for
/// its hyphen is dropped by a shaping pass instead.
pub(super) const MAX_HYPHEN_REBREAKS: usize = 64;

/// Most lines of a paragraph one break of it moves a word off for the paragraph's limits (hyphens
/// in a row, zone). Past it, the rest of the lines hyphenate without them.
pub(super) const MAX_REFUSED_LINES: usize = 256;

/// Most words that fill a line of their own kept whole for the limit of hyphens in a row, each by
/// shaping the paragraph again. Past it, such words hyphenate.
pub(super) const MAX_REFUSED_WORDS: usize = 16;

/// A line that ends at a hyphenation point.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineEnd {
    /// The point: a layer text offset.
    pub(super) at: usize,
    /// The advance of its hyphen (shaped px); `None` when the font has no hyphen to draw or the
    /// line holds only the soft hyphen.
    pub(super) width: Option<f32>,
    /// Whether the line has room for the hyphen.
    pub(super) fits: bool,
}

/// Where a paragraph may hyphenate, and which of those points end a line.
#[derive(Clone, Debug, Default)]
pub(super) struct Hyphens {
    /// Layer text offsets a soft hyphen goes before, ascending.
    pub(super) points: Vec<usize>,
    /// The points that end a line, ascending, each with its hyphen's advance (shaped px).
    pub(super) ends: Vec<(usize, f32)>,
}

impl Hyphens {
    /// The hyphen's advance at point `at`, when it ends a line.
    pub(super) fn end_width(&self, at: usize) -> Option<f32> {
        self.ends.binary_search_by_key(&at, |e| e.0).ok().and_then(|i| self.ends.get(i)).map(|e| e.1)
    }

    /// The plan for the next pass, given the lines that end at a point now (`ends`, in line
    /// order); `None` when the lines already end where this plan widened them.
    ///
    /// Lines settle from the top: a line's break depends only on the lines before it. So the
    /// first point that can't show its break (no hyphen to draw, no room for it on its line, or
    /// widened and no longer at a line's end) is dropped, and the lines after it, which break
    /// again, keep their points and start unwidened.
    pub(super) fn next(&self, ends: &[LineEnd]) -> Option<Hyphens> {
        let mut widened = self.ends.iter().peekable();
        let mut kept: Vec<(usize, f32)> = Vec::with_capacity(ends.len());
        for e in ends {
            // A widened point that no longer ends its line had no room for its hyphen there.
            if let Some(lost) = widened.next_if(|w| w.0 < e.at) {
                return Some(self.without(lost.0, kept));
            }
            let was_widened = widened.next_if(|w| w.0 == e.at).is_some();
            match e.width {
                Some(width) if was_widened || e.fits => kept.push((e.at, width)),
                _ => return Some(self.without(e.at, kept)),
            }
        }
        if let Some(lost) = widened.next() {
            return Some(self.without(lost.0, kept));
        }
        (kept.len() != self.ends.len()).then(|| Hyphens { points: self.points.clone(), ends: kept })
    }

    /// This plan without point `at`, widened at `ends` (the line ends before it).
    fn without(&self, at: usize, ends: Vec<(usize, f32)>) -> Hyphens {
        Hyphens { points: self.points.iter().copied().filter(|&p| p != at).collect(), ends }
    }

    /// This plan without the points inside `word`, widened at the line ends before it. The point at
    /// its start is the hyphen of the line before.
    pub(super) fn without_word(&self, word: &std::ops::Range<usize>) -> Hyphens {
        Hyphens {
            points: self.points.iter().copied().filter(|&p| p <= word.start || p >= word.end).collect(),
            ends: self.ends.iter().copied().filter(|e| e.0 <= word.start).collect(),
        }
    }

    /// The part of this plan that has settled, given the lines that end at a point now: the
    /// leading lines that end where the plan widened them keep their points, and the text after
    /// them hyphenates nowhere.
    pub(super) fn settled(&self, ends: &[LineEnd]) -> Hyphens {
        let kept: Vec<(usize, f32)> = self.ends.iter().zip(ends).take_while(|(w, e)| w.0 == e.at && e.width.is_some()).map(|(w, _)| *w).collect();
        let last = kept.last().map(|e| e.0);
        Hyphens { points: self.points.iter().copied().filter(|&p| last.is_some_and(|l| p <= l)).collect(), ends: kept }
    }

    /// This plan with soft hyphens only at the points that end a line; `None` when it has no
    /// others.
    pub(super) fn line_ends_only(&self) -> Option<Hyphens> {
        (self.points.len() != self.ends.len()).then(|| Hyphens { points: self.ends.iter().map(|e| e.0).collect(), ends: self.ends.clone() })
    }
}

/// Whether craft-proof hyphenates `lang` by rules or patterns of its own (English included). For
/// any other language it falls back to the English patterns, which would break its words wrongly,
/// so those words don't hyphenate.
fn has_rules(lang: ProofLang) -> bool {
    use craft::proof::indic::Script;
    let pack_primary = lang.pack_locale().map(|l| l.primary().to_string());
    lang.is_english()
        || matches!(lang, ProofLang::Pl | ProofLang::Bg | ProofLang::Pt | ProofLang::It | ProofLang::De | ProofLang::Tr | ProofLang::Ru)
        || Script::of(lang).is_some()
        // Swiss German and European Portuguese share German's and Portuguese's patterns.
        || matches!(pack_primary.as_deref(), Some("de" | "pt"))
}

/// The hyphenation points of `content` (the paragraph's text from layer offset `start`) as layer
/// offsets, ascending; `language` gives the language tag at a layer offset. Words in a language
/// craft-proof has no hyphenation rules for get none. The paragraph style `ps` limits the words
/// (#29151): only letters count, and a word in capitals is a capitalized one.
pub(super) fn points<'a>(content: &str, start: usize, ps: &ParagraphStyle, language: impl Fn(usize) -> Option<&'a str>) -> Vec<usize> {
    let limits = Limits {
        min_word: (ps.hyphenate_word_size as usize).saturating_add(1),
        after_first: ps.hyphenate_after_first as usize,
        before_last: ps.hyphenate_before_last as usize,
        capitalized: ps.hyphenate_capitalized,
    };
    let mut out = Vec::new();
    let mut word_start = None;
    for (i, ch) in content.char_indices().chain(std::iter::once((content.len(), ' '))) {
        if !(ch.is_whitespace() || ch == FORCED_LINE_BREAK) {
            word_start.get_or_insert(i);
            continue;
        }
        let Some(ws) = word_start.take() else { continue };
        // Each part of the word in one language hyphenates in that language, so punctuation in
        // another run (an opening parenthesis) doesn't decide the language of the letters.
        // Tags that name the same language (none and `en-US`) don't split the word.
        let mut part = ws;
        // Whether the letters just before `part` (the alphabetic run it continues) start in capitals,
        // followed along the word so no fragment looks back over the letters before it.
        let mut run_capital: Option<bool> = None;
        for b in content[ws..i].char_indices().skip(1).map(|(b, _)| ws + b).chain(std::iter::once(i)) {
            let lang = ProofLang::from_tag(language(start + part));
            if b < i && ProofLang::from_tag(language(start + b)) == lang {
                continue;
            }
            if has_rules(lang) {
                let at: Vec<usize> = content[part..b].char_indices().map(|(c, _)| c).collect();
                // A fragment that continues a capitalized word's letters (a run in another
                // language ends just before it) gets no point inside that word either: the fragment
                // alone starts in lower case, so its own check would let them through.
                let capital_run = !ps.hyphenate_capitalized && run_capital == Some(true);
                let capital_end = if capital_run { content[part..b].find(|c: char| !c.is_alphabetic()).unwrap_or(b - part) } else { 0 };
                // A point that would add letters before its hyphen can't be drawn.
                let breaks = hyphen_opportunities_including_all_caps(&content[part..b], &limits, lang).into_iter().filter(|o| o.suffix.is_empty());
                out.extend(breaks.filter_map(|o| at.get(o.at).copied()).filter(|c| *c >= capital_end).map(|c| start + part + c));
            }
            for c in content[part..b].chars() {
                run_capital = if c.is_alphabetic() { run_capital.or(Some(c.is_uppercase())) } else { None };
            }
            part = b;
        }
    }
    out
}

/// A hyphen's glyph in `font` and its advance (px) at `size`.
pub(super) fn hyphen_glyph(font: &parley::FontData, coords: &[i16], size: f32) -> Option<(u32, f32)> {
    use skrifa::MetadataProvider;
    let f = skrifa::FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    let gid = f.charmap().map('-').or_else(|| f.charmap().map('\u{2010}'))?;
    let coords: Vec<skrifa::instance::NormalizedCoord> = coords.iter().map(|&c| skrifa::instance::NormalizedCoord::from_bits(c)).collect();
    let advance = f.glyph_metrics(skrifa::instance::Size::new(size), skrifa::instance::LocationRef::new(&coords)).advance_width(gid)?;
    Some((gid.to_u32(), advance))
}

#[cfg(test)]
mod tests {
    use super::{Hyphens, LineEnd};

    fn points<'a>(content: &str, start: usize, language: impl Fn(usize) -> Option<&'a str>) -> Vec<usize> {
        super::points(content, start, &Default::default(), language)
    }

    /// Runs whose tags name the same language hyphenate the word as one, not as fragments too
    /// short to hyphenate.
    #[test]
    fn equivalent_language_tags_keep_a_word_whole() {
        let whole = points("hyphenation", 0, |_| None);
        if whole.is_empty() {
            eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
            return;
        }
        let mixed = points("hyphenation", 0, |at| [None, Some("en-US")][at / 3 % 2]);
        assert_eq!(mixed, whole);
    }

    /// With capitalized words off, a capitalized word gets no points even where a run in another
    /// language splits it: the lower-case part is checked with the word's first letter, not its own.
    #[test]
    fn a_capitalized_word_split_by_language_gets_no_points() {
        let off = photocraft_doc::text::ParagraphStyle { hyphenate_capitalized: false, ..Default::default() };
        let on = photocraft_doc::text::ParagraphStyle::default();
        let german_first = |at: usize| Some(if at == 0 { "de-DE" } else { "en-US" });
        if super::points("ainternational", 0, &off, german_first).is_empty() {
            eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
            return;
        }
        assert!(!super::points("Ainternational", 0, &on, german_first).is_empty());
        assert!(super::points("Ainternational", 0, &off, german_first).is_empty());
        // A word after it in the same box is not held back.
        assert!(!super::points("Ainternational international", 0, &off, german_first).is_empty());
    }

    /// Words in a language craft-proof has no hyphenation rules for (it would use the English
    /// patterns) get no points; English, an untagged run and languages with rules do.
    #[test]
    fn languages_without_hyphenation_rules_get_no_points() {
        let english = points("international", 0, |_| None);
        if english.is_empty() {
            eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
            return;
        }
        for tag in ["fr-FR", "es-ES", "nl-NL", "cs-CZ", "x-none"] {
            assert!(points("international", 0, |_| Some(tag)).is_empty(), "{tag}");
        }
        for tag in ["en-GB", "en-US"] {
            assert_eq!(points("international", 0, |_| Some(tag)), english, "{tag}");
        }
        assert!(!points("Rechtschreibung", 0, |_| Some("de-DE")).is_empty());
    }

    fn end(at: usize, width: Option<f32>, fits: bool) -> LineEnd {
        LineEnd { at, width, fits }
    }

    /// A point that ends a line in a font with no hyphen glyph would split the word with nothing
    /// drawn: the next pass drops it.
    #[test]
    fn a_point_without_a_hyphen_glyph_is_dropped() {
        let plan = Hyphens { points: vec![3, 9], ends: Vec::new() };
        let next = plan.next(&[end(3, None, true), end(9, Some(5.0), true)]).expect("the lines changed");
        assert!(!next.points.contains(&3) && next.end_width(3).is_none(), "{next:?}");
        assert!(next.points.contains(&9), "{next:?}");
    }

    /// The first point with no room for its hyphen is dropped; the lines before it keep their
    /// hyphens and the points after it stay, to be tried where the lines break next.
    #[test]
    fn only_the_first_point_without_room_is_dropped() {
        let plan = Hyphens { points: vec![3, 9, 15, 21], ends: vec![(3, 5.0)] };
        let next = plan.next(&[end(3, Some(5.0), true), end(9, Some(5.0), false), end(21, Some(5.0), false)]).expect("the lines changed");
        assert_eq!(next.points, [3, 15, 21]);
        assert!(next.end_width(3).is_some() && next.end_width(21).is_none(), "{next:?}");
        // A widened point that ends no line any more goes the same way.
        let lost = plan.next(&[end(9, Some(5.0), true)]).expect("the lines changed");
        assert_eq!(lost.points, [9, 15, 21]);
        assert!(lost.ends.is_empty(), "{lost:?}");
        assert!(plan.next(&[end(3, Some(5.0), true)]).is_none());
    }

    /// Stopping at the pass limit keeps the hyphens of the lines that settled and hyphenates
    /// nothing after them.
    #[test]
    fn the_settled_lines_keep_their_hyphens() {
        let plan = Hyphens { points: vec![3, 9, 15, 21], ends: vec![(3, 5.0), (15, 5.0)] };
        let settled = plan.settled(&[end(3, Some(5.0), true), end(9, Some(5.0), true)]);
        assert_eq!(settled.points, [3]);
        assert!(settled.end_width(3).is_some() && settled.end_width(15).is_none(), "{settled:?}");
    }
}
