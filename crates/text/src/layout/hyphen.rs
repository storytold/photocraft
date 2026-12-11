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

    /// The plan for the next pass, given the points that end lines now (`ends`); `None` when the
    /// lines already end where this plan widened them.
    pub(super) fn next(&self, ends: Vec<(usize, f32)>) -> Option<Hyphens> {
        if ends.iter().map(|e| e.0).eq(self.ends.iter().map(|e| e.0)) {
            return None;
        }
        // A widened point that no longer ends its line had no room for its hyphen there.
        let lost: Vec<usize> = self.ends.iter().map(|e| e.0).filter(|p| ends.binary_search_by_key(p, |e| e.0).is_err()).collect();
        let points = self.points.iter().copied().filter(|p| !lost.contains(p)).collect();
        Some(Hyphens { points, ends })
    }
}

/// The hyphenation points of `content` (the paragraph's text from layer offset `start`) as layer
/// offsets, ascending; `language` gives the language tag at a layer offset.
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
        let word = &content[ws..i];
        let lang = ProofLang::from_tag(language(start + ws));
        let at: Vec<usize> = word.char_indices().map(|(b, _)| b).collect();
        out.extend(hyphen_points_in(word, &limits, lang).into_iter().filter_map(|c| at.get(c)).map(|b| start + ws + b));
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
