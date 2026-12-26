//! The parts of the Glyphs panel's category list that depend on the face (#30306): the scripts it covers, the OpenType
//! features it lists, and the glyphs a feature reaches.

use std::collections::{BTreeSet, HashMap, HashSet};

use photocraft_doc::text::CharStyle;
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::{Gsub, SingleSubst, SubstitutionSubtables};
use skrifa::raw::tables::layout::{ChainedSequenceContext, CoverageTable, SequenceContext, SequenceLookupRecord};
use skrifa::{MetadataProvider, Tag};

use super::{SCRIPTS, font_ref, is_listed, mapped_chars, stands_in_text};
use crate::FontDb;

/// About the most table entries read for a face's feature list, and for the glyphs of one feature. Offsets in a face can alias
/// one another, so a small crafted face can name the same tables any number of times; past this, what was found so far
/// is listed.
const MAX_STEPS: usize = 1 << 20;

/// What a face adds to the category list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceCategories {
    /// The [`SCRIPTS`] the face covers, in that order.
    pub scripts: Vec<&'static str>,
    /// The tags of its substitution features, each once: the scripts in the face's order, each with its default
    /// language's features. A feature is listed when one script's record of it substitutes by itself, not only in a
    /// context, and never puts several glyphs in place of one. The Hebrew script's records do not count.
    pub features: Vec<String>,
}

impl FontDb {
    /// What the face `style` selects adds to the category list; nothing for an unknown family.
    pub fn face_categories(&mut self, style: &CharStyle) -> FaceCategories {
        let mut named = style.clone();
        self.select_named_face(&mut named);
        let Some(face) = self.nearest_face(&named.font_family, named.weight, named.italic) else { return FaceCategories::default() };
        let Some(font) = font_ref(&face) else { return FaceCategories::default() };
        let charmap = font.charmap();
        let covers = |script: &str| {
            // A basic letter: many Latin faces map a few Greek ones that stand for units and mathematics. The Indic
            // scripts count from their digits on.
            let sample = match script {
                "Greek" => '\u{3B1}',
                "Cyrillic" => '\u{430}',
                "Arabic" => '\u{627}',
                "Hebrew" => '\u{5D0}',
                "Devanagari" => '\u{966}',
                "Bengali" => '\u{9E6}',
                "Tamil" => '\u{BE6}',
                "Malayalam" => '\u{D66}',
                "Telugu" => '\u{C66}',
                "Gujarati" => '\u{AE6}',
                "Gurumukhi" => '\u{A66}',
                _ => return false,
            };
            charmap.map(sample).is_some_and(|glyph| glyph.to_u32() != 0)
        };
        let features = font.gsub().map_or_else(|_| Vec::new(), |gsub| listed_features(&gsub, MAX_STEPS));
        FaceCategories { scripts: SCRIPTS.iter().copied().filter(|script| covers(script)).collect(), features }
    }

    /// The glyphs the substitution feature `tag` can put into text in the face `style` selects, in glyph order and
    /// without glyph 0. Each has the first character that can stand in text for it, if any, a listed one before a space.
    /// Lookups are read as a whole: a contextual rule may use only some of the glyphs its lookups hold, and lookups a
    /// variable face swaps in at some axis positions are not read.
    pub fn feature_glyphs(&mut self, style: &CharStyle, tag: &str) -> Vec<(u32, Option<char>)> {
        let mut named = style.clone();
        self.select_named_face(&mut named);
        let Some(face) = self.nearest_face(&named.font_family, named.weight, named.italic) else { return Vec::new() };
        let (Some(font), Ok(tag)) = (font_ref(&face), Tag::new_checked(tag.as_bytes())) else { return Vec::new() };
        let Ok(gsub) = font.gsub() else { return Vec::new() };
        let reached = reached_by(&gsub, tag, MAX_STEPS);
        let count = font.maxp().map_or(0, |maxp| u32::from(maxp.num_glyphs()));
        let mut chars: HashMap<u32, char> = HashMap::new();
        for (c, glyph) in mapped_chars(&font).filter(|(c, glyph)| stands_in_text(*c) && reached.contains(glyph)) {
            let first = chars.entry(glyph).or_insert(c);
            if (!is_listed(c), c) < (!is_listed(*first), *first) {
                *first = c;
            }
        }
        reached.into_iter().filter(|glyph| (1..count).contains(glyph)).map(|glyph| (glyph, chars.get(&glyph).copied())).collect()
    }
}

/// The features the category list offers, in its order. As measured on nine faces in the reference application: a
/// feature counts for a script when one of its lookups substitutes by itself, not only in a context, and none puts
/// several glyphs in place of one. The Hebrew script's features do not count.
fn listed_features(gsub: &Gsub<'_>, mut steps: usize) -> Vec<String> {
    let (Ok(scripts), Ok(features), Ok(lookups)) = (gsub.script_list(), gsub.feature_list(), gsub.lookup_list()) else { return Vec::new() };
    let mut order: Vec<Tag> = Vec::new();
    let (mut known, mut listed): (HashSet<Tag>, HashSet<Tag>) = (HashSet::new(), HashSet::new());
    let mut read: HashSet<u16> = HashSet::new();
    for script in scripts.script_records().iter().filter(|record| record.script_tag() != Tag::new(b"hebr")) {
        let Some(Ok(language)) = script.script(scripts.offset_data()).ok().and_then(|script| script.default_lang_sys()) else { continue };
        for index in language.feature_indices() {
            steps = steps.saturating_sub(1);
            if steps == 0 {
                break;
            }
            // Scripts mostly share their records.
            if !read.insert(index.get()) {
                continue;
            }
            let Some(record) = features.feature_records().get(usize::from(index.get())) else { continue };
            let tag = record.feature_tag();
            if known.insert(tag) {
                order.push(tag);
            }
            let Ok(feature) = record.feature(features.offset_data()) else { continue };
            steps = steps.saturating_sub(feature.lookup_list_indices().len());
            let (mut direct, mut multiple) = (false, false);
            for lookup in feature.lookup_list_indices() {
                match lookups.lookups().get(usize::from(lookup.get())).and_then(|lookup| lookup.subtables()) {
                    Ok(SubstitutionSubtables::Multiple(_)) => multiple = true,
                    Ok(
                        SubstitutionSubtables::Contextual(_)
                        | SubstitutionSubtables::ChainContextual(_)
                        | SubstitutionSubtables::Reverse(_)
                        | SubstitutionSubtables::EmptyExtension,
                    )
                    | Err(_) => {}
                    Ok(_) => direct = true,
                }
            }
            if direct && !multiple {
                listed.insert(tag);
            }
        }
    }
    order.into_iter().filter(|tag| listed.contains(tag)).map(|tag| tag.to_string()).collect()
}

/// The glyphs the lookups of feature `tag` substitute in, those of the lookups a contextual rule runs included.
fn reached_by(gsub: &Gsub<'_>, tag: Tag, steps: usize) -> BTreeSet<u32> {
    let mut walk = Walk { glyphs: BTreeSet::new(), lookups: Vec::new(), steps };
    let (Ok(features), Ok(list)) = (gsub.feature_list(), gsub.lookup_list()) else { return walk.glyphs };
    // A feature can have a record per script and language system.
    for record in features.feature_records().iter().filter(|record| record.feature_tag() == tag) {
        let Ok(feature) = record.feature(features.offset_data()) else { continue };
        for index in feature.lookup_list_indices() {
            if !walk.step() {
                return walk.glyphs;
            }
            walk.lookups.push(index.get());
        }
    }
    let mut done = HashSet::new();
    while let Some(index) = walk.lookups.pop() {
        if done.insert(index)
            && let Ok(tables) = list.lookups().get(usize::from(index)).and_then(|lookup| lookup.subtables())
            && walk.read(&tables).is_none()
        {
            break;
        }
    }
    walk.glyphs
}

/// The glyphs found, the lookups still to read and the entries that may still be read.
struct Walk {
    glyphs: BTreeSet<u32>,
    lookups: Vec<u16>,
    steps: usize,
}

impl Walk {
    /// Counts one entry read; `false` once there were too many.
    fn step(&mut self) -> bool {
        self.steps = self.steps.saturating_sub(1);
        self.steps > 0
    }

    fn add(&mut self, glyph: impl Into<u32>) -> Option<()> {
        self.glyphs.insert(glyph.into());
        self.step().then_some(())
    }

    /// Queues the lookups a contextual rule runs.
    fn run(&mut self, records: &[SequenceLookupRecord]) -> Option<()> {
        for record in records {
            self.lookups.push(record.lookup_list_index());
            self.step().then_some(())?;
        }
        self.step().then_some(())
    }

    /// Reads one lookup's subtables; `None` once too many entries were read. A damaged subtable is passed over.
    fn read(&mut self, tables: &SubstitutionSubtables<'_>) -> Option<()> {
        match tables {
            SubstitutionSubtables::Single(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    match table {
                        Ok(SingleSubst::Format1(t)) => {
                            let Ok(coverage) = t.coverage() else { continue };
                            // Ranges that hold no glyph cost time too.
                            if let CoverageTable::Format2(ranges) = &coverage {
                                self.steps = self.steps.saturating_sub(ranges.range_records().len());
                            }
                            for glyph in coverage.iter() {
                                self.add(glyph.to_u16().wrapping_add_signed(t.delta_glyph_id()))?;
                            }
                        }
                        Ok(SingleSubst::Format2(t)) => {
                            for glyph in t.substitute_glyph_ids() {
                                self.add(glyph.get().to_u16())?;
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
            SubstitutionSubtables::Multiple(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    let Ok(table) = table else { continue };
                    for sequence in table.sequences().iter() {
                        self.step().then_some(())?;
                        for glyph in sequence.iter().flat_map(|s| s.substitute_glyph_ids()) {
                            self.add(glyph.get().to_u16())?;
                        }
                    }
                }
            }
            SubstitutionSubtables::Alternate(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    let Ok(table) = table else { continue };
                    for set in table.alternate_sets().iter() {
                        self.step().then_some(())?;
                        for glyph in set.iter().flat_map(|s| s.alternate_glyph_ids()) {
                            self.add(glyph.get().to_u16())?;
                        }
                    }
                }
            }
            SubstitutionSubtables::Ligature(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    let Ok(table) = table else { continue };
                    for set in table.ligature_sets().iter() {
                        self.step().then_some(())?;
                        let Ok(set) = set else { continue };
                        for ligature in set.ligatures().iter() {
                            self.step().then_some(())?;
                            if let Ok(ligature) = ligature {
                                self.add(ligature.ligature_glyph().to_u16())?;
                            }
                        }
                    }
                }
            }
            SubstitutionSubtables::Reverse(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    for glyph in table.iter().flat_map(|t| t.substitute_glyph_ids()) {
                        self.add(glyph.get().to_u16())?;
                    }
                }
            }
            SubstitutionSubtables::Contextual(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    match table {
                        Ok(SequenceContext::Format1(t)) => {
                            for set in t.seq_rule_sets().iter() {
                                self.step().then_some(())?;
                                let Some(Ok(set)) = set else { continue };
                                for rule in set.seq_rules().iter() {
                                    self.run(rule.as_ref().map_or(&[], |rule| rule.seq_lookup_records()))?;
                                }
                            }
                        }
                        Ok(SequenceContext::Format2(t)) => {
                            for set in t.class_seq_rule_sets().iter() {
                                self.step().then_some(())?;
                                let Some(Ok(set)) = set else { continue };
                                for rule in set.class_seq_rules().iter() {
                                    self.run(rule.as_ref().map_or(&[], |rule| rule.seq_lookup_records()))?;
                                }
                            }
                        }
                        Ok(SequenceContext::Format3(t)) => self.run(t.seq_lookup_records())?,
                        Err(_) => {}
                    }
                }
            }
            SubstitutionSubtables::ChainContextual(tables) => {
                for table in tables.iter() {
                    self.step().then_some(())?;
                    match table {
                        Ok(ChainedSequenceContext::Format1(t)) => {
                            for set in t.chained_seq_rule_sets().iter() {
                                self.step().then_some(())?;
                                let Some(Ok(set)) = set else { continue };
                                for rule in set.chained_seq_rules().iter() {
                                    self.run(rule.as_ref().map_or(&[], |rule| rule.seq_lookup_records()))?;
                                }
                            }
                        }
                        Ok(ChainedSequenceContext::Format2(t)) => {
                            for set in t.chained_class_seq_rule_sets().iter() {
                                self.step().then_some(())?;
                                let Some(Ok(set)) = set else { continue };
                                for rule in set.chained_class_seq_rules().iter() {
                                    self.run(rule.as_ref().map_or(&[], |rule| rule.seq_lookup_records()))?;
                                }
                            }
                        }
                        Ok(ChainedSequenceContext::Format3(t)) => self.run(t.seq_lookup_records())?,
                        Err(_) => {}
                    }
                }
            }
            SubstitutionSubtables::EmptyExtension => {}
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_reaches_its_own_glyphs_only() {
        let mut db = FontDb::new();
        let st = CharStyle { font_family: crate::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
        // Fractions is contextual in the bundled face: its glyphs come from the lookups its rules run (#30306).
        for tag in ["frac", "tnum", "sups"] {
            let found = db.feature_glyphs(&st, tag);
            assert!(!found.is_empty(), "{tag}");
            assert!(!found.iter().any(|(_, c)| *c == Some('A')), "{tag} leaves A as it is");
        }
        let tabular = db.feature_glyphs(&st, "tnum");
        assert!(!tabular.iter().any(|(_, c)| c.is_some_and(|c| c.is_ascii_digit())), "the plain digits are what it replaces");
        assert!(db.feature_glyphs(&st, "zzzz").is_empty());
        assert!(db.feature_glyphs(&st, "not a tag").is_empty());
    }

    #[test]
    fn reading_a_face_ends_at_the_limit() {
        let mut db = FontDb::new();
        let face = db.nearest_face(crate::fonts::DEFAULT_FAMILY, 400, false).unwrap();
        let gsub = font_ref(&face).unwrap().gsub().unwrap();
        // One feature that substitutes by itself and one whose contextual rules run other lookups.
        for tag in [Tag::new(b"aalt"), Tag::new(b"frac")] {
            let all = reached_by(&gsub, tag, MAX_STEPS).len();
            assert!((1..1000).any(|steps| (1..all).contains(&reached_by(&gsub, tag, steps).len())), "{tag} is cut off");
        }
        let (few, all) = (listed_features(&gsub, 20), listed_features(&gsub, MAX_STEPS));
        assert!(!few.is_empty() && few.len() < all.len() && all.starts_with(&few));
    }

    #[test]
    fn a_feature_that_only_works_in_a_context_is_not_listed() {
        let mut db = FontDb::new();
        let mut lists = |family: &str| {
            let st = CharStyle { font_family: family.into(), ..Default::default() };
            db.face_categories(&st).features.iter().any(|tag| tag == "frac")
        };
        assert!(!lists(crate::fonts::DEFAULT_FAMILY), "its fractions are contextual rules only");
        assert!(lists(crate::fonts::MONO_FAMILY), "its fractions substitute by themselves");
    }
}
