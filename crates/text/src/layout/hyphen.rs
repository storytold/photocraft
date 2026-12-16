//! Paragraph › Hyphenate (#8942): each word's hyphenation points, from craft-proof in the word's
//! language (its run's `language`, else English), become soft hyphens (U+00AD) in the shaped
//! text, where the line breaker may break. A soft hyphen that ends a line is as wide as a hyphen
//! and draws one; the others take no space and draw nothing.

use craft::proof::ProofLang;
use craft::proof::hyphen::{Limits, hyphen_points_in};

use super::FORCED_LINE_BREAK;

/// The soft hyphen standing in for a hyphenation point in the shaped text.
pub(super) const SOFT_HYPHEN: &str = "\u{AD}";

/// Most times a paragraph is broken again to make room for the hyphens that end its lines. Past
/// it, the paragraph is laid out without hyphenation.
pub(super) const MAX_HYPHEN_PASSES: usize = 6;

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

    /// The plan for the next pass, given the points that end lines now (`ends`, `None` where the
    /// font has no hyphen to draw or the line holds only the soft hyphen); `None` when the lines already end where this plan widened them.
    pub(super) fn next(&self, ends: Vec<(usize, Option<f32>)>) -> Option<Hyphens> {
        // A point whose font has no hyphen, or whose line holds nothing else, can't show its
        // break: it isn't a hyphenation point.
        let bare: Vec<usize> = ends.iter().filter(|e| e.1.is_none()).map(|e| e.0).collect();
        let ends: Vec<(usize, f32)> = ends.into_iter().filter_map(|(p, w)| Some((p, w?))).collect();
        if bare.is_empty() && ends.iter().map(|e| e.0).eq(self.ends.iter().map(|e| e.0)) {
            return None;
        }
        // A widened point that no longer ends its line had no room for its hyphen there.
        let lost: Vec<usize> = self.ends.iter().map(|e| e.0).filter(|p| ends.binary_search_by_key(p, |e| e.0).is_err()).collect();
        let points = self.points.iter().copied().filter(|p| !lost.contains(p) && !bare.contains(p)).collect();
        Some(Hyphens { points, ends })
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
/// craft-proof has no hyphenation rules for get none.
pub(super) fn points<'a>(content: &str, start: usize, language: impl Fn(usize) -> Option<&'a str>) -> Vec<usize> {
    let limits = Limits::default();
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
        for b in content[ws..i].char_indices().skip(1).map(|(b, _)| ws + b).chain(std::iter::once(i)) {
            let lang = ProofLang::from_tag(language(start + part));
            if b < i && ProofLang::from_tag(language(start + b)) == lang {
                continue;
            }
            if has_rules(lang) {
                let at: Vec<usize> = content[part..b].char_indices().map(|(c, _)| c).collect();
                out.extend(hyphen_points_in(&content[part..b], &limits, lang).into_iter().filter_map(|c| at.get(c)).map(|c| start + part + c));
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
    use super::{Hyphens, points};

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

    /// A point that ends a line in a font with no hyphen glyph would split the word with nothing
    /// drawn: the next pass drops it.
    #[test]
    fn a_point_without_a_hyphen_glyph_is_dropped() {
        let plan = Hyphens { points: vec![3, 9], ends: Vec::new() };
        let next = plan.next(vec![(3, None), (9, Some(5.0))]).expect("the lines changed");
        assert!(!next.points.contains(&3) && next.end_width(3).is_none(), "{next:?}");
        assert!(next.points.contains(&9) && next.end_width(9).is_some(), "{next:?}");
    }
}
