//! Glyphs panel support: the characters a face maps (its `cmap`), Photoshop's "Show" categories,
//! and small glyph previews.

use parley::fontique::{FontStyle, FontWeight, FontWidth};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, FontFeature, TextRun};
use photocraft_geom::Affine;
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::{SingleSubst, SubstitutionLookup, SubstitutionSubtables};
use skrifa::{GlyphId, MetadataProvider};

use crate::FontDb;

/// The Glyphs panel's "Show" categories, in menu order.
pub const CATEGORIES: &[&str] = &[
    "Entire Font",
    "Basic Latin",
    "Latin 1",
    "Latin Extended-A",
    "Latin Extended-B",
    "Greek",
    "Cyrillic",
    "Punctuation",
    "Numbers",
    "Currency",
    "Symbols",
    "Math Symbols",
    "Arrows",
    "Ornaments",
];

/// Whether `c` belongs to a [`CATEGORIES`] entry (unknown names match everything).
pub fn in_category(c: char, category: &str) -> bool {
    let u = c as u32;
    match category {
        "Basic Latin" => (0x20..=0x7E).contains(&u),
        "Latin 1" => (0xA0..=0xFF).contains(&u),
        "Latin Extended-A" => (0x100..=0x17F).contains(&u),
        "Latin Extended-B" => (0x180..=0x24F).contains(&u),
        "Greek" => (0x370..=0x3FF).contains(&u) || (0x1F00..=0x1FFF).contains(&u),
        "Cyrillic" => (0x400..=0x52F).contains(&u),
        "Punctuation" => {
            c.is_ascii_punctuation() && !matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~')
                || matches!(u, 0xA1 | 0xA7 | 0xAB | 0xB6 | 0xB7 | 0xBB | 0xBF)
                || (0x2010..=0x2027).contains(&u)
                || (0x2030..=0x205E).contains(&u)
                || (0x2E00..=0x2E7F).contains(&u)
                || (0x3000..=0x303F).contains(&u)
        }
        "Numbers" => c.is_numeric() || (0x2150..=0x218F).contains(&u),
        "Currency" => matches!(c, '$' | '¢' | '£' | '¤' | '¥') || (0x20A0..=0x20CF).contains(&u),
        "Symbols" => {
            matches!(c, '©' | '®' | '°' | '¦' | '¨' | '¯' | '´' | '¸' | '™' | '℠' | '№' | '℮' | '^' | '`' | '|' | '~')
                || (0x2100..=0x214F).contains(&u)
                || (0x2300..=0x23FF).contains(&u)
                || (0x2500..=0x25FF).contains(&u)
        }
        "Math Symbols" => {
            matches!(c, '+' | '<' | '=' | '>' | '±' | '×' | '÷' | '¬' | 'µ' | '¹' | '²' | '³' | '¼' | '½' | '¾')
                || (0x2070..=0x209F).contains(&u)
                || (0x2200..=0x22FF).contains(&u)
                || (0x27C0..=0x27EF).contains(&u)
                || (0x2980..=0x2AFF).contains(&u)
        }
        "Arrows" => (0x2190..=0x21FF).contains(&u) || (0x27F0..=0x27FF).contains(&u) || (0x2900..=0x297F).contains(&u) || (0x2B00..=0x2BFF).contains(&u),
        "Ornaments" => (0x2600..=0x27BF).contains(&u) || (0x1F300..=0x1FAFF).contains(&u) || (0xE000..=0xF8FF).contains(&u),
        _ => true,
    }
}

impl FontDb {
    /// Character coverage of the exact named face used by the type tool.
    pub fn charmap_for_style(&mut self, style: &CharStyle) -> Vec<char> {
        let mut style = style.clone();
        self.select_named_face(&mut style);
        self.charmap(&style.font_family, style.weight, style.italic)
    }

    /// Characters mapped by the face of `family` nearest to `weight`/`italic`, ascending
    /// (controls and whitespace other than the space excluded). Empty for an unknown family.
    pub fn charmap(&mut self, family: &str, weight: u16, italic: bool) -> Vec<char> {
        let Some(info) = self.family_info(family) else {
            return Vec::new();
        };
        let fonts = info.fonts();
        let Some(font) = fonts.iter().min_by_key(|f| {
            let it = !matches!(f.style(), parley::fontique::FontStyle::Normal);
            (u32::from(it != italic) * 10_000) + (f.weight().value() - f32::from(weight)).abs() as u32
        }) else {
            return Vec::new();
        };
        let Some(blob) = font.load(Some(&mut self.fcx.source_cache)) else {
            return Vec::new();
        };
        let Ok(fr) = skrifa::FontRef::from_index(blob.as_ref(), font.index()) else {
            return Vec::new();
        };
        let mut out: Vec<char> = fr
            .charmap()
            .mappings()
            .filter(|(_, g)| g.to_u32() != 0)
            .filter_map(|(u, _)| char::from_u32(u))
            .filter(|c| *c == ' ' || !(c.is_control() || c.is_whitespace() || ('\u{FE00}'..='\u{FE0F}').contains(c)))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The GSUB features whose substitutes are a glyph's alternates, in the order a glyph's alternates are listed:
/// access all alternates, stylistic alternates, the stylistic sets, then ordinals.
fn alternate_features() -> impl Iterator<Item = String> {
    ["aalt".to_string(), "salt".to_string()].into_iter().chain((1..=20).map(|n| format!("ss{n:02}"))).chain([ORDINALS.to_string()])
}

/// The ordinals feature. A glyph it reaches is set by it also where an earlier feature lists the same glyph, as the
/// reference application sets a superior letter (#30303).
const ORDINALS: &str = "ordn";

/// An alternate glyph of a character in a face.
#[derive(Clone, Debug, PartialEq)]
pub struct Alternate {
    /// The alternate's glyph id in the face.
    pub glyph: u32,
    /// The feature setting that shapes the character as this glyph.
    pub feature: FontFeature,
    /// The character the face maps to this glyph, if any; not one of the private use areas, which name no character.
    pub encoded: Option<char>,
}

/// Whether `tag` only picks alternates: a feature [`FontDb::glyph_alternates`] reads, but not ordinals, which is a
/// text format of its own as well.
pub fn is_alternate_feature(tag: &str) -> bool {
    tag != ORDINALS && alternate_features().any(|t| t == tag)
}

impl FontDb {
    /// The alternates of `c` in the face `style` selects: for each, the feature setting that shapes `c` as that
    /// alternate (`aalt`, `salt`, a stylistic set or `ordn`; an alternate substitution's value picks its n-th glyph). Each
    /// alternate glyph is listed once, under `ordn` or else the first feature that reaches it, and never the glyph `c`
    /// maps to.
    /// Empty when the face has no alternates for `c`, does not map it, or cannot be read.
    pub fn glyph_alternates(&mut self, style: &CharStyle, c: char) -> Vec<FontFeature> {
        self.read_face(style, |font| alternates_in(font, c)).unwrap_or_default()
    }

    /// [`glyph_alternates`](Self::glyph_alternates) with each alternate's glyph and the character it is mapped to.
    pub fn alternate_glyphs(&mut self, style: &CharStyle, c: char) -> Vec<Alternate> {
        self.read_face(style, |font| {
            let found = alternate_glyphs_in(font, c);
            if found.is_empty() {
                return Vec::new();
            }
            let private = |c: char| matches!(u32::from(c), 0xE000..=0xF8FF | 0xF_0000..);
            let mut encoded: std::collections::HashMap<u32, Option<char>> = found.iter().map(|(glyph, _)| (*glyph, None)).collect();
            // A crafted face can map more code points than there are.
            for (u, g) in font.charmap().mappings().take(char::MAX as usize) {
                if let Some(first @ None) = encoded.get_mut(&g.to_u32()) {
                    *first = char::from_u32(u).filter(|c| !private(*c));
                }
            }
            found.into_iter().map(|(glyph, feature)| Alternate { encoded: encoded.get(&glyph).copied().flatten(), glyph, feature }).collect()
        })
        .unwrap_or_default()
    }

    /// Runs `read` on the face `style` selects. `None` when it cannot be read.
    fn read_face<T>(&mut self, style: &CharStyle, read: impl FnOnce(&skrifa::FontRef<'_>) -> T) -> Option<T> {
        let mut style = style.clone();
        self.select_named_face(&mut style);
        let family = if style.font_family.is_empty() || !self.has_family(&style.font_family) { crate::fonts::DEFAULT_FAMILY } else { &style.font_family };
        let info = self.family_info(family)?;
        let italic = if style.italic { FontStyle::Italic } else { FontStyle::Normal };
        let font = info.match_font(FontWidth::default(), italic, FontWeight::new(f32::from(style.weight.clamp(1, 1000))), true)?;
        let blob = font.load(Some(&mut self.fcx.source_cache))?;
        let font = skrifa::FontRef::from_index(blob.as_ref(), font.index()).ok()?;
        Some(read(&font))
    }
}

/// The most alternates one feature may branch into. A crafted face can list tens of thousands of
/// alternates for one glyph, each of which then runs through every later lookup of the feature, so
/// the branching is cut off here and the panel lists the first alternates only.
const MAX_ALTERNATE_STATES: usize = 1024;

/// The most work one [`alternates_in`] call may do, in feature records and lookup indices read,
/// states run through a lookup, and subtables examined. Lookup, feature and subtable offsets can
/// alias one another, so a small crafted face can otherwise multiply a wide alternate set by tens
/// of thousands of lookups (in each of the alternate features), each scanning tens of thousands
/// of aliased subtables, and freeze the panel. A feature that would overrun the budget is dropped
/// whole rather than listed half-run, since the value it reported would shape to another glyph.
const MAX_ALTERNATE_STEPS: usize = 1 << 20;

/// The alternates of `c` in `font` ([`FontDb::glyph_alternates`]).
fn alternates_in(font: &skrifa::FontRef<'_>, c: char) -> Vec<FontFeature> {
    alternate_glyphs_in(font, c).into_iter().map(|(_, feature)| feature).collect()
}

/// The alternates of `c` in `font`, each with its glyph id.
fn alternate_glyphs_in(font: &skrifa::FontRef<'_>, c: char) -> Vec<(u32, FontFeature)> {
    let Some(glyph) = font.charmap().map(c).filter(|g| g.to_u32() != 0) else {
        return Vec::new();
    };
    let Ok(gsub) = font.gsub() else { return Vec::new() };
    let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::from([glyph.to_u32()]);
    let mut out: Vec<(u32, FontFeature)> = Vec::new();
    let mut steps = MAX_ALTERNATE_STEPS;
    for tag in alternate_features() {
        if steps == 0 {
            break;
        }
        let Ok(wanted) = skrifa::Tag::new_checked(tag.as_bytes()) else { continue };
        // A feature can have a record per script and language system; their lookups are read together, once each.
        // The records and indices read count against the budget: aliased records can name the same
        // index list tens of thousands of times.
        let mut indices = std::collections::BTreeSet::new();
        let mut over = false;
        for record in features.feature_records() {
            if steps == 0 {
                over = true;
                break;
            }
            steps -= 1;
            if record.feature_tag() != wanted {
                continue;
            }
            let Ok(feature) = record.feature(features.offset_data()) else { continue };
            for index in feature.lookup_list_indices() {
                if steps == 0 {
                    over = true;
                    break;
                }
                steps -= 1;
                indices.insert(index.get());
            }
            if over {
                break;
            }
        }
        if over {
            continue;
        }
        // The feature's lookups run in order, each on what the one before it left, as a shaper runs them: (the
        // feature value, once an alternate substitution has picked one, the glyph so far). Values are
        // distinct across states, so no two states ever merge.
        let mut states: Vec<(Option<u16>, u32)> = vec![(None, glyph.to_u32())];
        let mut complete = true;
        for index in indices {
            if states.len() > steps {
                complete = false;
                break;
            }
            steps -= states.len();
            let Ok(lookup) = lookups.lookups().get(usize::from(index)) else { continue };
            let mut next = Vec::with_capacity(states.len());
            for &(value, g) in &states {
                // Subtable scans charge the budget too: a lookup can list tens of thousands of
                // offsets aliasing one non-covering subtable, scanned once per state.
                let Some(substituted) = substitute(&lookup, GlyphId::new(g), value, &mut steps) else {
                    complete = false;
                    break;
                };
                match substituted {
                    Substitute::None => next.push((value, g)),
                    Substitute::Single(s) => next.push((value, s)),
                    Substitute::Alternates(set) => {
                        next.extend(set.iter().enumerate().filter_map(|(n, a)| u16::try_from(n + 1).ok().map(|v| (Some(v), *a))));
                    }
                }
            }
            if !complete {
                break;
            }
            states = next;
            if states.is_empty() {
                break;
            }
        }
        if !complete {
            continue;
        }
        for (value, g) in states {
            // A single substitution applies at any value (1).
            let feature = FontFeature { tag: tag.clone(), value: value.unwrap_or(1) };
            if seen.insert(g) {
                out.push((g, feature));
            } else if tag == ORDINALS
                && let Some((_, listed)) = out.iter_mut().find(|(glyph, _)| *glyph == g)
            {
                *listed = feature;
            }
        }
    }
    out
}

/// What one lookup does to a glyph.
enum Substitute {
    /// The lookup does not cover the glyph.
    None,
    /// A single substitution: the glyph it becomes.
    Single(u32),
    /// An alternate substitution: its alternates, the n-th picked by feature value n.
    Alternates(Vec<u32>),
}

/// What `lookup` substitutes for `glyph` at feature value `value`: an alternate substitution
/// branches only before a value is picked, and afterwards picks that value's glyph in place, so a
/// wide alternate set is never copied once per state. Each subtable examined charges one step of
/// `steps` (aliased offsets can name one subtable tens of thousands of times); `None` when the
/// budget runs out mid-scan, so the caller drops the feature whole.
fn substitute(lookup: &SubstitutionLookup<'_>, glyph: GlyphId, value: Option<u16>, steps: &mut usize) -> Option<Substitute> {
    match lookup.subtables() {
        Ok(SubstitutionSubtables::Single(tables)) => {
            for table in tables.iter() {
                if *steps == 0 {
                    return None;
                }
                *steps -= 1;
                let Ok(table) = table else { continue };
                let substitute = match &table {
                    SingleSubst::Format1(t) => {
                        t.coverage().ok().and_then(|c| c.get(glyph)).map(|_| (glyph.to_u32() as i32 + i32::from(t.delta_glyph_id())).rem_euclid(65_536) as u32)
                    }
                    SingleSubst::Format2(t) => t
                        .coverage()
                        .ok()
                        .and_then(|c| c.get(glyph))
                        .and_then(|i| t.substitute_glyph_ids().get(usize::from(i)))
                        .map(|g| u32::from(g.get().to_u16())),
                };
                if let Some(substitute) = substitute {
                    return Some(Substitute::Single(substitute));
                }
            }
            Some(Substitute::None)
        }
        Ok(SubstitutionSubtables::Alternate(tables)) => {
            for table in tables.iter() {
                if *steps == 0 {
                    return None;
                }
                *steps -= 1;
                let Ok(table) = table else { continue };
                if let Some(set) = table.coverage().ok().and_then(|c| c.get(glyph)).and_then(|i| table.alternate_sets().get(usize::from(i)).ok()) {
                    let ids = set.alternate_glyph_ids();
                    return Some(match value {
                        // A value past the end of the set leaves the glyph as it is.
                        Some(v) => {
                            Substitute::Single(usize::from(v).checked_sub(1).and_then(|i| ids.get(i)).map_or(glyph.to_u32(), |g| u32::from(g.get().to_u16())))
                        }
                        None => Substitute::Alternates(ids.iter().take(MAX_ALTERNATE_STATES).map(|g| u32::from(g.get().to_u16())).collect()),
                    });
                }
            }
            Some(Substitute::None)
        }
        _ => Some(Substitute::None),
    }
}

/// An 8-bit coverage preview of one character in a `px`-pixel em box, centred horizontally on
/// the baseline at 80 % of the box: (width = height = `px`, alpha bytes).
pub fn preview(engine: &mut crate::TextEngine, style: &CharStyle, c: char, px: u32) -> (u32, Vec<u8>) {
    let px = px.clamp(4, 512);
    let text = c.to_string();
    let mut st = style.clone();
    st.size_pt = px as f32 * 0.72;
    st.underline = false;
    st.strikethrough = false;
    st.tracking = 0.0;
    st.baseline_shift_pt = 0.0;
    let layer = TextLayer { runs: vec![TextRun { len: text.len(), style: st }], text, ..Default::default() };
    let layout = engine.layout(&layer, 72.0);
    let w = layout.bounds().map_or(0.0, |b| b[2] - b[0]);
    let x0 = layout.bounds().map_or(0.0, |b| b[0]);
    let tx = (px as f32 - w) / 2.0 - x0;
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let r = crate::render::rasterize_warped(
        &layout,
        &Affine::translate(f64::from(tx), f64::from(px as f32 * 0.78)),
        fmt,
        photocraft_doc::text::AntiAlias::Smooth,
        None,
    );
    let mut rgba = vec![[0u8; 4]; (px * px) as usize];
    r.surface.read_rgba8_into(photocraft_geom::Rect::new(0, 0, px as i32, px as i32), &mut rgba);
    (px, rgba.into_iter().map(|p| p[3]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_charmap_and_categories() {
        let mut db = FontDb::new();
        let cm = db.charmap(crate::fonts::DEFAULT_FAMILY, 400, false);
        assert!(cm.len() > 500, "{}", cm.len());
        assert!(cm.contains(&'A') && cm.contains(&'€') && cm.contains(&' '));
        assert!(!cm.contains(&'\n'));
        assert!(db.charmap("No Such Family", 400, false).is_empty());
        let latin: Vec<char> = cm.iter().copied().filter(|c| in_category(*c, "Basic Latin")).collect();
        assert_eq!(latin.len(), 95);
        assert!(in_category('€', "Currency") && in_category('—', "Punctuation") && in_category('→', "Arrows"));
        assert!(!in_category('A', "Punctuation") && in_category('A', "Entire Font"));
    }

    #[test]
    fn alternates_follow_a_substitution_into_later_lookups() {
        let mut db = FontDb::new();
        let st = CharStyle { font_family: crate::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
        // The bundled face's `aalt` first substitutes U+015E with another glyph, and a later lookup holds that glyph's
        // alternates: the second one is reached only by following the first substitution.
        let chained = db.glyph_alternates(&st, '\u{015E}');
        assert!(chained.iter().any(|f| f.tag == "aalt" && f.value > 1), "{chained:?}");
        // A glyph whose alternates sit directly in an alternate substitution keeps them.
        assert!(!db.glyph_alternates(&st, '1').is_empty());
    }

    /// Inter with its GSUB replaced by the features `tags`, all of the same lookups, whose first lookup alternates 'A' into
    /// `alternates` glyphs, followed by `singles` single-substitution lookups, each listing
    /// `subtables` offsets all aliasing one shared subtable that covers only 'A'.
    fn font_with_wide_alternates(tags: &[&[u8; 4]], alternates: u16, singles: u16, subtables: u16) -> Vec<u8> {
        fn push16(t: &mut Vec<u8>, v: u16) {
            t.extend_from_slice(&v.to_be_bytes());
        }
        fn put16(t: &mut [u8], at: usize, v: usize) {
            t[at..at + 2].copy_from_slice(&(v as u16).to_be_bytes());
        }
        let inter = crate::fonts::INTER_REGULAR.as_slice();
        let a = skrifa::FontRef::new(inter).unwrap().charmap().map('A').unwrap().to_u32() as u16;
        let lookups = 1 + singles;
        let mut g = Vec::new();
        // Header, an empty script list, then the feature list; the lookup list offset is patched in.
        for v in [1, 0, 10, 12, 0, 0] {
            push16(&mut g, v);
        }
        // A record for each tag, their one feature (every lookup, in order) right after the records.
        push16(&mut g, tags.len() as u16);
        for tag in tags {
            g.extend_from_slice(*tag);
            push16(&mut g, 2 + 6 * tags.len() as u16);
        }
        push16(&mut g, 0);
        push16(&mut g, lookups);
        for i in 0..lookups {
            push16(&mut g, i);
        }
        let ll = g.len();
        put16(&mut g, 8, ll);
        push16(&mut g, lookups);
        let offsets = g.len();
        g.resize(g.len() + 2 * usize::from(lookups), 0);
        // Lookup 0: an alternate substitution of 'A' into `alternates` glyphs.
        let at = g.len() - ll;
        put16(&mut g, offsets, at);
        for v in [3, 0, 1, 8] {
            push16(&mut g, v);
        }
        for v in [1, 8, 1, 14, 1, 1, a] {
            push16(&mut g, v);
        }
        push16(&mut g, alternates);
        for i in 0..alternates {
            push16(&mut g, 10_000 + i);
        }
        // The single lookups, every subtable offset aliasing the identity subtable placed after them.
        let mut single_at = Vec::new();
        for i in 1..lookups {
            let at = g.len();
            put16(&mut g, offsets + 2 * usize::from(i), at - ll);
            single_at.push(at);
            for v in [1, 0, subtables] {
                push16(&mut g, v);
            }
            g.resize(g.len() + 2 * usize::from(subtables), 0);
        }
        let shared = g.len();
        for at in single_at {
            for j in 0..usize::from(subtables) {
                put16(&mut g, at + 6 + 2 * j, shared - at);
            }
        }
        for v in [2, 8, 1, a, 1, 1, a] {
            push16(&mut g, v);
        }
        // Splice the GSUB into Inter in place of its own, the table directory rebuilt in tag order.
        let be16 = |o: usize| u16::from_be_bytes([inter[o], inter[o + 1]]) as usize;
        let be32 = |o: usize| u32::from_be_bytes([inter[o], inter[o + 1], inter[o + 2], inter[o + 3]]) as usize;
        let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..be16(4))
            .map(|i| {
                let r = 12 + 16 * i;
                ([inter[r], inter[r + 1], inter[r + 2], inter[r + 3]], inter[be32(r + 8)..be32(r + 8) + be32(r + 12)].to_vec())
            })
            .filter(|(tag, _)| tag != b"GSUB")
            .collect();
        tables.push((*b"GSUB", g));
        tables.sort_by_key(|t| t.0);
        let n = tables.len();
        let mut out = inter[..4].to_vec();
        let pow = 1usize << (usize::BITS - 1 - n.leading_zeros());
        for v in [n, pow * 16, pow.trailing_zeros() as usize, n * 16 - pow * 16] {
            push16(&mut out, v as u16);
        }
        let offset = 12 + 16 * n;
        let mut data = Vec::new();
        for (tag, body) in &tables {
            out.extend_from_slice(tag);
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&((offset + data.len()) as u32).to_be_bytes());
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            data.extend_from_slice(body);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn wide_alternate_set_is_bounded() {
        // A crafted face listing 5,000 alternates for one glyph lists only the first of them,
        // each still under the value that picks it.
        let font = font_with_wide_alternates(&[b"aalt"], 5_000, 0, 1);
        let alts = alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A');
        assert!(!alts.is_empty() && alts.len() <= 1024, "{}", alts.len());
        assert_eq!(alts.first().map(|f| (f.tag.as_str(), f.value)), Some(("aalt", 1)));
        // A feature whose later lookups would run the branched states past the work budget is
        // dropped whole, not listed half-run.
        let font = font_with_wide_alternates(&[b"aalt"], 2_000, 2_000, 1);
        assert!(alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A').is_empty());
        // The same bound through subtable scans: few lookups, but each lists 100 offsets aliasing
        // one subtable that covers none of the branched glyphs, so every state scans them all.
        let font = font_with_wide_alternates(&[b"aalt"], 2_000, 40, 100);
        assert!(alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A').is_empty());
    }

    /// #30303: ordinals set a glyph that `aalt` lists as well, and an alternate knows the character it is mapped to.
    #[test]
    fn alternates_prefer_ordinals_and_know_their_own_character() {
        let font = font_with_wide_alternates(&[b"aalt", b"ordn"], 3, 0, 1);
        let found: Vec<_> = alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A').into_iter().map(|f| (f.tag, f.value)).collect();
        assert_eq!(found, [1, 2, 3].map(|value| ("ordn".to_string(), value)));

        let mut db = FontDb::new();
        let st = CharStyle { font_family: crate::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
        assert!(db.alternate_glyphs(&st, 'A').iter().any(|a| a.encoded == Some('ª')));
        // The bundled face maps this alternate to a private use code point, which is no character.
        let private = db.alternate_glyphs(&st, 'Ä');
        assert!(!private.is_empty() && private.iter().all(|a| a.encoded.is_none()), "{private:?}");
    }

    #[test]
    fn preview_draws_ink() {
        let mut eng = crate::TextEngine::new();
        let st = CharStyle { font_family: crate::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
        let (n, a) = preview(&mut eng, &st, 'W', 32);
        assert_eq!((n, a.len()), (32, 32 * 32));
        let ink: u32 = a.iter().map(|&v| u32::from(v)).sum();
        assert!(ink > 20 * 255, "{ink}");
        let (_, sp) = preview(&mut eng, &st, ' ', 32);
        assert!(sp.iter().all(|&v| v == 0));
    }
}
