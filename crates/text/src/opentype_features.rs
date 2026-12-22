//! Which OpenType features a face offers to a run of text (#18314).
//!
//! A shaper applies a face's features through the language system of the text's script and language: the script
//! the run's characters are written in picks a script table of the face's `GSUB` and `GPOS` (else `DFLT`, `dflt` or
//! `latn`, as a shaper falls back), and the run's language picks one of that script's language systems. A language
//! the face has no entry for uses the script's default language system. So the same face can offer a different set
//! of features for each language. A run with no language set gets every feature the face lists (the font-only
//! result).

use photocraft_doc::TextLayer;
use photocraft_doc::text::CharStyle;
use skrifa::raw::tables::layout::{FeatureList, ScriptList, ScriptTags};
use skrifa::raw::types::Tag;
use skrifa::raw::{ReadError, TableProvider};
use skrifa::{FontRef, MetadataProvider};

/// The feature tags a face offers to one run, from [`crate::FontDb::opentype_features_at`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvailableFeatures {
    /// Sorted, without repeats.
    tags: Vec<Tag>,
    /// The run has a language, so `tags` come from one language system rather than the whole face.
    by_language: bool,
}

impl AvailableFeatures {
    /// Whether the face offers the feature `tag` (`"liga"`, `"ss01"`, ...) to the run. A tag that is not four
    /// bytes is never offered.
    pub fn contains(&self, tag: &str) -> bool {
        <[u8; 4]>::try_from(tag.as_bytes()).is_ok_and(|bytes| self.tags.binary_search(&Tag::new(&bytes)).is_ok())
    }

    /// Whether the run has a language: the tags are that language's (or the script's default language system),
    /// not every feature of the face.
    pub fn by_language(&self) -> bool {
        self.by_language
    }

    /// Adds the features `other` offers: what a selection that spans both runs can apply. It has a language only when
    /// both have.
    pub fn merge(&mut self, other: &AvailableFeatures) {
        self.tags.extend_from_slice(&other.tags);
        self.tags.sort_unstable();
        self.tags.dedup();
        self.by_language &= other.by_language;
    }

    /// The feature tags, sorted, as strings (`"frac"`).
    pub fn tags(&self) -> Vec<String> {
        self.tags.iter().map(Tag::to_string).collect()
    }
}

/// [`features_for`] for text drawn with `font`, or `None` when `font` does not draw the character that decides the
/// script: the shaper then takes a fallback face for it, which this does not read, so what `font` offers does not
/// describe that text. A run with no language is not checked (it keeps the font-only result).
pub(crate) fn features_if_covered(font: &FontRef<'_>, text: &str, at: usize, language: Option<&str>) -> Option<AvailableFeatures> {
    if language.is_some_and(|l| !l.trim().is_empty())
        && let Some((c, _)) = script_char_at(text, at)
        && font.charmap().map(c).is_none()
    {
        return None;
    }
    Some(features_for(font, text, at, language))
}

/// The features `font` offers to the character at byte `at` of `text`, set in the BCP-47 `language` (`None`: no
/// language set). The script of that character picks the script table ([`script_at`]).
pub(crate) fn features_for(font: &FontRef<'_>, text: &str, at: usize, language: Option<&str>) -> AvailableFeatures {
    let language = language.map(str::trim).filter(|l| !l.is_empty());
    // A run with no language gets every feature the face lists, whatever the script: the text is not scanned.
    let script = language.and_then(|_| script_at(text, at)).map(ScriptTags::from_unicode);
    let scripts: &[Tag] = script.as_deref().unwrap_or(&[]);
    let lookup = language.map(crate::opentype_language_tags::language_system_tags);
    let mut tags = Vec::new();
    if let Ok(gsub) = font.gsub() {
        collect(gsub.script_list(), gsub.feature_list(), scripts, lookup.as_deref(), &mut tags);
    }
    if let Ok(gpos) = font.gpos() {
        collect(gpos.script_list(), gpos.feature_list(), scripts, lookup.as_deref(), &mut tags);
    }
    tags.sort_unstable();
    tags.dedup();
    AvailableFeatures { tags, by_language: language.is_some() }
}

/// Adds the feature tags of one layout table to `out`. `language`: `None` for a run with no language (every
/// feature the table lists), else the language system tags the shaper tries in order (none: the script's default
/// language system).
fn collect(
    scripts: Result<ScriptList<'_>, ReadError>,
    features: Result<FeatureList<'_>, ReadError>,
    wanted: &[Tag],
    language: Option<&[Tag]>,
    out: &mut Vec<Tag>,
) {
    let Ok(features) = features else { return };
    let records = features.feature_records();
    let Some(language) = language else {
        out.extend(records.iter().map(|record| record.feature_tag()));
        return;
    };
    let Ok(scripts) = scripts else { return };
    // The run's script, else DFLT, dflt or latn, as a shaper picks it.
    let Some(selected) = scripts.select(wanted) else { return };
    let Ok(script) = scripts.get(selected.index) else { return };
    // The first tag the face has, else its `dflt` language system, else the script's default: the order the shaper uses.
    let dflt = Tag::new(b"dflt");
    let found = language.iter().chain([&dflt]).find_map(|tag| script.lang_sys_index_for_tag(*tag));
    let own = found.and_then(|index| script.lang_sys(index).ok()).map(|found| found.element);
    let Some(system) = own.or_else(|| script.default_lang_sys().and_then(Result::ok)) else { return };
    let required = system.required_feature_index();
    let indices = system.feature_indices().iter().map(|index| index.get()).chain((required != 0xFFFF).then_some(required));
    out.extend(indices.filter_map(|index| records.get(usize::from(index)).map(|record| record.feature_tag())));
}

/// The script of the character at byte `at` of `text` (floored to a character boundary; past the end, the end), as
/// a shaper splits text into script runs: a character with no script of its own takes the script of the text before
/// it, else of the text after it. So other text of the same style run never decides it (#18314).
fn script_at(text: &str, at: usize) -> Option<Tag> {
    script_char_at(text, at).map(|(_, script)| script)
}

/// The runs of `layer` that a command formatting the characters `range` (character indices; `None`: the whole
/// layer) covers, each with its style and the byte range of `layer.text` it covers there. A range with no characters
/// (a caret, an empty layer) covers the run at its position (the last one past the end), with an empty byte range.
pub(crate) fn covered_runs(layer: &TextLayer, range: Option<[usize; 2]>) -> Vec<(CharStyle, usize, usize)> {
    let text = &layer.text;
    let (from, to) = match range {
        Some([a, b]) => (crate::byte_index(text, a.min(b)), crate::byte_index(text, a.max(b))),
        None => (0, text.len()),
    };
    let mut covered = Vec::new();
    let mut at_position = None;
    let mut start = 0usize;
    for run in layer.char_runs() {
        let end = start.saturating_add(run.len);
        if from < to {
            let (lo, hi) = (start.max(from), end.min(to));
            if lo < hi {
                covered.push((run.style, lo, hi));
            }
        } else {
            at_position = Some((run.style, from, from));
            if from < end {
                break;
            }
        }
        start = end;
    }
    covered.extend(at_position);
    covered
}

/// Whether every run of `layer` that a command formatting `range` covers has a language ([`covered_runs`]). When one
/// has none (or the range covers no run), the rows are not judged by language and the face is not read.
pub fn runs_have_language(layer: &TextLayer, range: Option<[usize; 2]>) -> bool {
    let runs = covered_runs(layer, range);
    !runs.is_empty() && runs.iter().all(|(style, _, _)| style.language.as_deref().is_some_and(|language| !language.trim().is_empty()))
}

/// The byte position of the first character of each script the characters of `text[from..to]` have of their own, in
/// order: where a shaper reads each script table of the text there.
pub(crate) fn script_starts(text: &str, from: usize, to: usize) -> Vec<usize> {
    let mut seen: Vec<Tag> = Vec::new();
    let mut starts = Vec::new();
    for (offset, c) in text.get(from..to).unwrap_or_default().char_indices() {
        if let Some(script) = unicode_script(c)
            && !seen.contains(&script)
        {
            seen.push(script);
            starts.push(from + offset);
        }
    }
    starts
}

/// [`script_at`] with the character whose script it is: the one that decides which face the shaper reads.
pub(crate) fn script_char_at(text: &str, at: usize) -> Option<(char, Tag)> {
    let own = |c: char| unicode_script(c).map(|script| (c, script));
    let (before, after) = text.split_at_checked(text.floor_char_boundary(at)).unwrap_or((text, ""));
    let mut after = after.chars();
    after.next().and_then(own).or_else(|| before.chars().rev().find_map(own)).or_else(|| after.find_map(own))
}

/// The ISO 15924 code of the script `c` is written in, from the Unicode Script property (Unicode 18.0): `Zzzz` (the
/// unknown script) for a code point no script claims; `None` for the characters of the Common and Inherited scripts
/// (digits, punctuation, spaces, symbols, shared combining marks, the Arabic comma, the Devanagari danda), which take
/// the script of the text around them. A letter of any script has a script of its own, listed or not (N'Ko, Cherokee,
/// Braille): it never borrows the script of the text around it, and the shaper reads the same script (#18314).
pub(crate) fn unicode_script(c: char) -> Option<Tag> {
    use crate::script_ranges::SCRIPT_RANGES;
    let at = u32::from(c);
    let index = SCRIPT_RANGES.partition_point(|&(_, last, _)| last < at);
    match SCRIPT_RANGES.get(index) {
        Some(&(first, _, code)) if first <= at => match &code {
            b"Zyyy" | b"Zinh" => None,
            _ => Some(Tag::new(&code)),
        },
        _ => Some(Tag::new(b"Zzzz")),
    }
}
