//! Glyphs panel support: the characters a face maps (its `cmap`) and its other glyphs, the "Show" categories,
//! and small glyph previews.

mod features;

use std::collections::{HashMap, HashSet};

use icu_properties::{CodePointMapData, props::GeneralCategory};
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

pub use features::FaceCategories;

use crate::FontDb;
use crate::layout::GlyphFace;

/// The Glyphs panel's categories that depend on the character alone, in menu order (#30306).
pub const CATEGORIES: &[&str] = &[
    "Basic Latin and Latin 1",
    "Extended Latin A",
    "Extended Latin B",
    "Punctuation",
    "Open & Close Punctuation",
    "Dashes & Quotes",
    "Superscript & Subscript",
    "Currency",
    "Numbers",
    "Math Symbols",
    "Symbols",
];

/// The scripts the panel offers for a face that covers them, in menu order.
pub const SCRIPTS: &[&str] = &["Greek", "Cyrillic", "Arabic", "Hebrew", "Devanagari", "Bengali", "Tamil", "Malayalam", "Telugu", "Gujarati", "Gurumukhi"];

/// Whether `c` belongs to a [`CATEGORIES`] or [`SCRIPTS`] entry (nothing belongs to an unknown name).
pub fn in_category(c: char, category: &str) -> bool {
    let u = c as u32;
    match category {
        "Basic Latin and Latin 1" => (0x20..=0x7E).contains(&u) || (0xA0..=0xFF).contains(&u),
        "Extended Latin A" => (0x100..=0x17F).contains(&u),
        "Extended Latin B" => (0x180..=0x24F).contains(&u),
        "Greek" => (0x370..=0x3FF).contains(&u) || (0x1F00..=0x1FFF).contains(&u),
        "Cyrillic" => matches!(u, 0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F),
        "Arabic" => matches!(u, 0x600..=0x6FF | 0x750..=0x77F | 0x870..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC),
        "Hebrew" => matches!(u, 0x590..=0x5FF | 0xFB1D..=0xFB4F),
        "Devanagari" => (0x900..=0x97F).contains(&u) || (0xA8E0..=0xA8FF).contains(&u),
        "Bengali" => (0x980..=0x9FF).contains(&u),
        "Gurumukhi" => (0xA00..=0xA7F).contains(&u),
        "Gujarati" => (0xA80..=0xAFF).contains(&u),
        "Tamil" => (0xB80..=0xBFF).contains(&u),
        "Telugu" => (0xC00..=0xC7F).contains(&u),
        "Malayalam" => (0xD00..=0xD7F).contains(&u),
        "Open & Close Punctuation" => {
            matches!(general_category(c), GeneralCategory::OpenPunctuation | GeneralCategory::ClosePunctuation) && !is_bracket_quote(c)
        }
        "Dashes & Quotes" => {
            matches!(c, '"' | '\'')
                || is_bracket_quote(c)
                || matches!(general_category(c), GeneralCategory::DashPunctuation | GeneralCategory::InitialPunctuation | GeneralCategory::FinalPunctuation)
        }
        "Superscript & Subscript" => (0x2070..=0x209F).contains(&u) || matches!(u, 0xB9 | 0xB2 | 0xB3),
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
        _ => false,
    }
}

fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

/// The quotation marks Unicode counts as brackets: the low ones and the CJK double primes.
fn is_bracket_quote(c: char) -> bool {
    matches!(c, '\u{201A}' | '\u{201E}' | '\u{2E42}' | '\u{301D}'..='\u{301F}')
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
        let Some(face) = self.nearest_face(family, weight, italic) else {
            return Vec::new();
        };
        let Some(font) = font_ref(&face) else {
            return Vec::new();
        };
        let mut out: Vec<char> = mapped_chars(&font).map(|(c, _)| c).filter(|c| is_listed(*c)).collect();
        out.sort_unstable();
        out.dedup();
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

/// Whether `c` can stand in text for its glyph: also the spaces [`is_listed`] leaves out, but no line break.
fn stands_in_text(c: char) -> bool {
    !(c.is_control() || is_variation_selector(c) || matches!(c, '\u{2028}' | '\u{2029}'))
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// The glyphs of the face `style` selects that no character of [`FontDb::charmap_for_style`] maps to (#30302), in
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
        } else if stands_in_text(c) {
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

/// The alternates of `c` in `font` ([`FontDb::glyph_alternates`]).
fn alternates_in(font: &skrifa::FontRef<'_>, c: char) -> Vec<FontFeature> {
    let Some(glyph) = font.charmap().map(c).filter(|g| g.to_u32() != 0) else {
        return Vec::new();
    };
    let Ok(gsub) = font.gsub() else { return Vec::new() };
    let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else {
        return Vec::new();
    };
    let mut seen = vec![glyph.to_u32()];
    let mut out = Vec::new();
    for tag in alternate_features() {
        // A feature can have a record per script and language system; their lookups are read together, once each.
        let mut indices: Vec<u16> = features
            .feature_records()
            .iter()
            .filter(|record| record.feature_tag().to_string() == tag)
            .filter_map(|record| record.feature(features.offset_data()).ok())
            .flat_map(|feature| feature.lookup_list_indices().iter().map(|i| i.get()).collect::<Vec<_>>())
            .collect();
        indices.sort_unstable();
        indices.dedup();
        // The feature's lookups run in order, each on what the one before it left, as a shaper runs them: (the
        // feature value, once an alternate substitution has picked one, the glyph so far).
        let mut states: Vec<(Option<u16>, u32)> = vec![(None, glyph.to_u32())];
        for index in indices {
            let Ok(lookup) = lookups.lookups().get(usize::from(index)) else { continue };
            let mut next = Vec::new();
            for (value, g) in states {
                match (substitute(&lookup, GlyphId::new(g)), value) {
                    (Substitute::None, _) => next.push((value, g)),
                    (Substitute::Single(s), _) => next.push((value, s)),
                    // A value past the end of the set leaves the glyph as it is.
                    (Substitute::Alternates(set), Some(v)) => {
                        next.push((value, usize::from(v).checked_sub(1).and_then(|i| set.get(i)).copied().unwrap_or(g)));
                    }
                    (Substitute::Alternates(set), None) => {
                        next.extend(set.iter().enumerate().filter_map(|(n, a)| u16::try_from(n + 1).ok().map(|v| (Some(v), *a))));
                    }
                }
            }
            next.dedup();
            states = next;
        }
        for (value, g) in states {
            if !seen.contains(&g) {
                seen.push(g);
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

/// What `lookup` substitutes for `glyph`.
fn substitute(lookup: &SubstitutionLookup<'_>, glyph: GlyphId) -> Substitute {
    match lookup.subtables() {
        Ok(SubstitutionSubtables::Single(tables)) => {
            for table in tables.iter().flatten() {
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
                    return Substitute::Single(substitute);
                }
            }
            Substitute::None
        }
        Ok(SubstitutionSubtables::Alternate(tables)) => {
            for table in tables.iter().flatten() {
                if let Some(set) = table.coverage().ok().and_then(|c| c.get(glyph)).and_then(|i| table.alternate_sets().get(usize::from(i)).ok()) {
                    return Substitute::Alternates(set.alternate_glyph_ids().iter().map(|g| u32::from(g.get().to_u16())).collect());
                }
            }
            Substitute::None
        }
        _ => Substitute::None,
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
        assert!(!['\u{180B}', '\u{FE0F}', '\u{E0100}'].into_iter().any(|c| is_listed(c) || stands_in_text(c)), "variation selectors");
        assert!(db.charmap("No Such Family", 400, false).is_empty());
        let latin: Vec<char> = cm.iter().copied().filter(|c| in_category(*c, "Basic Latin and Latin 1")).collect();
        assert!(latin.contains(&'A') && latin.contains(&'é') && !latin.contains(&'Ā'));
        assert!(in_category('€', "Currency") && in_category('—', "Punctuation") && in_category('„', "Dashes & Quotes"));
        assert!(in_category('ب', "Arabic") && in_category('ב', "Hebrew") && !in_category('ב', "Arabic"));
        assert!(!in_category('A', "Punctuation") && !in_category('„', "Open & Close Punctuation"));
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
        let mut all: Vec<u32> = eng.fonts.charmap_for_style(&st).into_iter().filter_map(|c| font.charmap().map(c)).map(|g| g.to_u32()).collect();
        all.extend(unlisted.iter().map(|(id, _)| *id));
        all.sort_unstable();
        all.dedup();
        assert!(all.into_iter().eq(1..u32::from(font.maxp().unwrap().num_glyphs())));
    }
}
