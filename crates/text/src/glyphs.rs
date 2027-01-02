//! Glyphs panel support: the characters a face maps (its `cmap`) and its other glyphs, the "Show" categories,
//! and small glyph previews.

use std::collections::{HashMap, HashSet};

use parley::FontData;
use parley::fontique::{FontStyle, FontWeight, FontWidth};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, FontFeature, TextRun};
use photocraft_geom::Affine;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::{SingleSubst, SubstitutionLookup, SubstitutionSubtables};
use skrifa::{GlyphId, MetadataProvider};

use crate::FontDb;
use crate::layout::GlyphFace;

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
    /// Character coverage of the exact named face used by the type tool, each character with the id of its glyph,
    /// in code point order.
    pub fn mapped_glyphs_for_style(&mut self, style: &CharStyle) -> Vec<(char, u32)> {
        let mut style = style.clone();
        self.select_named_face(&mut style);
        self.mapped_glyphs(&style.font_family, style.weight, style.italic)
    }

    /// Characters mapped by the face of `family` nearest to `weight`/`italic`, ascending
    /// (controls and whitespace other than the space excluded). Empty for an unknown family.
    pub fn charmap(&mut self, family: &str, weight: u16, italic: bool) -> Vec<char> {
        self.mapped_glyphs(family, weight, italic).into_iter().map(|(c, _)| c).collect()
    }

    /// [`charmap`](Self::charmap), each character with the id of the glyph the face maps it to.
    fn mapped_glyphs(&mut self, family: &str, weight: u16, italic: bool) -> Vec<(char, u32)> {
        let Some(face) = self.nearest_face(family, weight, italic) else {
            return Vec::new();
        };
        let Some(font) = font_ref(&face) else {
            return Vec::new();
        };
        let mut out: Vec<(char, u32)> = mapped_chars(&font).filter(|(c, _)| is_listed(*c)).collect();
        // Stable: a character a broken map lists twice keeps its first glyph.
        out.sort_by_key(|(c, _)| *c);
        out.dedup_by_key(|(c, _)| *c);
        out
    }

    /// The face of `family` nearest to `weight`/`italic`. `None` for an unknown family or an unreadable file.
    fn nearest_face(&mut self, family: &str, weight: u16, italic: bool) -> Option<FontData> {
        let info = self.family_info(family)?;
        let font = info.fonts().iter().min_by_key(|f| {
            let it = !matches!(f.style(), FontStyle::Normal);
            (u32::from(it != italic) * 10_000) + (f.weight().value() - f32::from(weight)).abs() as u32
        })?;
        Some(FontData::new(font.load(Some(&mut self.fcx.source_cache))?, font.index()))
    }
}

fn font_ref(face: &FontData) -> Option<skrifa::FontRef<'_>> {
    skrifa::FontRef::from_index(face.data.as_ref(), face.index).ok()
}

/// The characters `font` maps to a glyph other than glyph 0, with that glyph's id.
fn mapped_chars<'a>(font: &skrifa::FontRef<'a>) -> impl Iterator<Item = (char, u32)> + use<'a> {
    font.charmap().mappings().filter(|(_, g)| g.to_u32() != 0).filter_map(|(u, g)| Some((char::from_u32(u)?, g.to_u32())))
}

/// Whether [`FontDb::charmap`] lists `c`: no controls, no whitespace but the space, no variation selectors.
fn is_listed(c: char) -> bool {
    c == ' ' || !(c.is_control() || c.is_whitespace() || is_variation_selector(c))
}

fn is_variation_selector(c: char) -> bool {
    ('\u{FE00}'..='\u{FE0F}').contains(&c)
}

/// The glyphs of the face `style` selects that no character of [`FontDb::mapped_glyphs_for_style`] maps to (#30302), in
/// glyph order and without glyph 0. Each has the first character that can stand in text for it, which is a space other
/// than U+0020, or `None`: the glyph has no character, or only a control character, a line break or a variation
/// selector. Empty for an unknown family.
pub fn unlisted_glyphs(engine: &mut crate::TextEngine, style: &CharStyle) -> Vec<(u32, Option<char>)> {
    let mut named = style.clone();
    engine.fonts.select_named_face(&mut named);
    let Some(face) = engine.fonts.nearest_face(&named.font_family, named.weight, named.italic) else {
        return Vec::new();
    };
    let Some(font) = font_ref(&face) else {
        return Vec::new();
    };
    let count = font.maxp().map_or(0, |maxp| u32::from(maxp.num_glyphs()));
    let mut listed = HashSet::new();
    let mut spaces: HashMap<u32, char> = HashMap::new();
    for (c, glyph) in mapped_chars(&font) {
        if is_listed(c) {
            listed.insert(glyph);
        } else if !(c.is_control() || is_variation_selector(c) || matches!(c, '\u{2028}' | '\u{2029}')) {
            let first = spaces.entry(glyph).or_insert(c);
            *first = c.min(*first);
        }
    }
    (1..count).filter(|glyph| !listed.contains(glyph)).map(|glyph| (glyph, spaces.get(&glyph).copied())).collect()
}

/// The GSUB features whose substitutes are a glyph's alternates, in the order a glyph's alternates are listed:
/// access all alternates, stylistic alternates, then the stylistic sets.
fn alternate_features() -> impl Iterator<Item = String> {
    ["aalt".to_string(), "salt".to_string()].into_iter().chain((1..=20).map(|n| format!("ss{n:02}")))
}

/// Whether `tag` is one of the features [`FontDb::glyph_alternates`] reads.
pub fn is_alternate_feature(tag: &str) -> bool {
    alternate_features().any(|t| t == tag)
}

impl FontDb {
    /// The alternates of `c` in the face `style` selects: for each, the feature setting that shapes `c` as that
    /// alternate (`aalt`, `salt` or a stylistic set; an alternate substitution's value picks its n-th glyph). Each
    /// alternate glyph is listed once, under the first feature that reaches it, and never the glyph `c` maps to.
    /// Empty when the face has no alternates for `c`, does not map it, or cannot be read.
    pub fn glyph_alternates(&mut self, style: &CharStyle, c: char) -> Vec<FontFeature> {
        let mut style = style.clone();
        self.select_named_face(&mut style);
        let family = if style.font_family.is_empty() || !self.has_family(&style.font_family) { crate::fonts::DEFAULT_FAMILY } else { &style.font_family };
        let Some(info) = self.family_info(family) else {
            return Vec::new();
        };
        let italic = if style.italic { FontStyle::Italic } else { FontStyle::Normal };
        let Some(font) = info.match_font(FontWidth::default(), italic, FontWeight::new(f32::from(style.weight.clamp(1, 1000))), true) else {
            return Vec::new();
        };
        let Some(blob) = font.load(Some(&mut self.fcx.source_cache)) else {
            return Vec::new();
        };
        let Ok(font) = skrifa::FontRef::from_index(blob.as_ref(), font.index()) else {
            return Vec::new();
        };
        alternates_in(&font, c)
    }
}

/// The most alternates one feature may branch into. A crafted face can list tens of thousands of
/// alternates for one glyph, each of which then runs through every later lookup of the feature, so
/// the branching is cut off here and the panel lists the first alternates only.
const MAX_ALTERNATE_STATES: usize = 1024;

/// The most work one [`alternates_in`] call may do, in feature records and lookup indices read,
/// states run through a lookup, and subtables examined. Lookup, feature and subtable offsets can
/// alias one another, so a small crafted face can otherwise multiply a wide alternate set by tens
/// of thousands of lookups (in each of the 22 alternate features), each scanning tens of thousands
/// of aliased subtables, and freeze the panel. A feature that would overrun the budget is dropped
/// whole rather than listed half-run, since the value it reported would shape to another glyph.
const MAX_ALTERNATE_STEPS: usize = 1 << 20;

/// The alternates of `c` in `font` ([`FontDb::glyph_alternates`]).
fn alternates_in(font: &skrifa::FontRef<'_>, c: char) -> Vec<FontFeature> {
    let Some(glyph) = font.charmap().map(c).filter(|g| g.to_u32() != 0) else {
        return Vec::new();
    };
    let Ok(gsub) = font.gsub() else { return Vec::new() };
    let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::from([glyph.to_u32()]);
    let mut out = Vec::new();
    let mut steps = MAX_ALTERNATE_STEPS;
    for tag in alternate_features() {
        if steps == 0 {
            break;
        }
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
            if record.feature_tag().to_string() != tag {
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
            for (value, g) in std::mem::take(&mut states) {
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
            if seen.insert(g) {
                // A single substitution applies at any value (1).
                out.push(FontFeature { tag: tag.clone(), value: value.unwrap_or(1) });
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
    draw(&char_layout(engine, style, c, px as f32), px)
}

/// The same preview of the glyph `id` of the face `style` selects, which needs no character. `None` when the face
/// has no such glyph or cannot be read.
pub fn preview_glyph(engine: &mut crate::TextEngine, style: &CharStyle, id: u32, px: u32) -> Option<(u32, Vec<u8>)> {
    let px = px.clamp(4, 512);
    let mut named = style.clone();
    engine.fonts.select_named_face(&mut named);
    let listed = engine.fonts.nearest_face(&named.font_family, named.weight, named.italic)?;
    let font = font_ref(&listed)?;
    if id >= u32::from(font.maxp().ok()?.num_glyphs()) {
        return None;
    }
    // A laid-out character sets the face up (variations, synthetic bold and slant); the glyph then takes its place.
    let charmap = font.charmap();
    let mapped = |c: &char| charmap.map(*c).is_some_and(|g| g.to_u32() != 0);
    // A face with no letter or digit takes a listed character it maps (not the space), so the layout stays in the
    // listed face and keeps its coordinates and synthesis. A character that lays out no glyph (a zero-width one the
    // shaper drops) is passed over for the next; only when none lays out does the unmapped 'A' stand in.
    let probes = ['A', 'a', '0']
        .into_iter()
        .find(mapped)
        .into_iter()
        .chain(mapped_chars(&font).map(|(c, _)| c).filter(|c| c.is_alphanumeric()).take(1))
        .chain(mapped_chars(&font).map(|(c, _)| c).filter(|&c| c != ' ' && is_listed(c)).take(8))
        .chain(std::iter::once('A'));
    let mut layout = None;
    let mut tried = Vec::new();
    for probe in probes {
        if tried.contains(&probe) {
            continue;
        }
        tried.push(probe);
        let candidate = char_layout(engine, style, probe, px as f32);
        if !candidate.glyphs.is_empty() {
            layout = Some(candidate);
            break;
        }
    }
    let mut layout = layout?;
    let mut glyph = *layout.glyphs.first()?;
    let mut face = layout.faces.get(glyph.face as usize)?.clone();
    let same_file = face.font.data.id() == listed.data.id() || face.font.data.as_ref() == listed.data.as_ref();
    if !(same_file && face.font.index == listed.index) {
        // The character came from another face, whose glyph ids mean other glyphs.
        face = GlyphFace { font: listed.clone(), coords: Vec::new(), embolden: false, skew_deg: 0.0, ..face };
    }
    let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
    let advance = font.glyph_metrics(Size::new(face.size_px), LocationRef::new(&coords)).advance_width(GlyphId::new(id)).unwrap_or(0.0);
    (glyph.face, glyph.id, glyph.x) = (0, id, 0.0);
    let line = layout.lines.first_mut()?;
    (line.x0, line.x1) = (0.0, advance);
    layout.faces = vec![face];
    layout.glyphs = vec![glyph];
    layout.glyph_ranges.truncate(1);
    Some(draw(&layout, px))
}

/// `c` alone in `style`, upright and undecorated, at `px` pixels per em.
fn char_layout(engine: &mut crate::TextEngine, style: &CharStyle, c: char, px: f32) -> crate::TextLayout {
    let text = c.to_string();
    let mut st = style.clone();
    st.size_pt = px * 0.72;
    st.underline = false;
    st.strikethrough = false;
    st.tracking = 0.0;
    st.tsume = 0.0;
    st.baseline_shift_pt = 0.0;
    let layer = TextLayer { runs: vec![TextRun { len: text.len(), style: st }], text, ..Default::default() };
    engine.layout(&layer, 72.0)
}

/// `layout` in a `px`-pixel box, as [`preview`] places it.
fn draw(layout: &crate::TextLayout, px: u32) -> (u32, Vec<u8>) {
    let w = layout.bounds().map_or(0.0, |b| b[2] - b[0]);
    let x0 = layout.bounds().map_or(0.0, |b| b[0]);
    let tx = (px as f32 - w) / 2.0 - x0;
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let r = crate::render::rasterize_warped(
        layout,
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

    /// Inter with its GSUB replaced by an `aalt` feature whose first lookup alternates 'A' into
    /// `alternates` glyphs, followed by `singles` single-substitution lookups, each listing
    /// `subtables` offsets all aliasing one shared subtable that covers only 'A'.
    fn font_with_wide_alternates(alternates: u16, singles: u16, subtables: u16) -> Vec<u8> {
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
        // One `aalt` record, its feature (every lookup, in order) right after the record.
        push16(&mut g, 1);
        g.extend_from_slice(b"aalt");
        push16(&mut g, 8);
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
            let at = g.len() - ll;
            put16(&mut g, offsets + 2 * usize::from(i), at);
            single_at.push(g.len());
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
        let font = font_with_wide_alternates(5_000, 0, 1);
        let alts = alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A');
        assert!(!alts.is_empty() && alts.len() <= 1024, "{}", alts.len());
        assert_eq!(alts.first().map(|f| (f.tag.as_str(), f.value)), Some(("aalt", 1)));
        // A feature whose later lookups would run the branched states past the work budget is
        // dropped whole, not listed half-run.
        let font = font_with_wide_alternates(2_000, 2_000, 1);
        assert!(alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A').is_empty());
        // The same bound through subtable scans: few lookups, but each lists 100 offsets aliasing
        // one subtable that covers none of the branched glyphs, so every state scans them all.
        let font = font_with_wide_alternates(2_000, 40, 100);
        assert!(alternates_in(&skrifa::FontRef::new(&font).unwrap(), 'A').is_empty());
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

    #[test]
    fn a_glyph_id_draws_what_its_character_draws() {
        let mut eng = crate::TextEngine::new();
        // The family has no italic, so the slant the layout adds must reach the glyph too (#30302).
        let st = CharStyle { font_family: crate::fonts::DEFAULT_FAMILY.into(), weight: 700, italic: true, ..Default::default() };
        let face = eng.fonts.nearest_face(crate::fonts::DEFAULT_FAMILY, 700, true).unwrap();
        let font = font_ref(&face).unwrap();
        let id = font.charmap().map('W').unwrap().to_u32();
        // The two may be centred a hair apart; another weight, slant or glyph is far off.
        let far = |a: &[u8], b: &[u8]| a.len() != b.len() || a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 8);
        let by_id = preview_glyph(&mut eng, &st, id, 32).unwrap().1;
        assert!(!far(&by_id, &preview(&mut eng, &st, 'W', 32).1));
        for other in [CharStyle { weight: 400, ..st.clone() }, CharStyle { italic: false, ..st.clone() }] {
            assert!(far(&by_id, &preview(&mut eng, &other, 'W', 32).1));
        }
        assert_eq!(preview_glyph(&mut eng, &st, u32::MAX, 32), None);

        // The listed characters' glyphs and the unlisted ones are the whole font.
        let unlisted = unlisted_glyphs(&mut eng, &st);
        assert!(unlisted.iter().any(|(_, c)| *c == Some('\u{2003}')));
        let mut all: Vec<u32> = eng.fonts.mapped_glyphs_for_style(&st).into_iter().filter_map(|(c, _)| font.charmap().map(c)).map(|g| g.to_u32()).collect();
        all.extend(unlisted.iter().map(|(id, _)| *id));
        all.sort_unstable();
        all.dedup();
        assert!(all.into_iter().eq(1..u32::from(font.maxp().unwrap().num_glyphs())));
    }
}
