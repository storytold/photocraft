//! What a font menu filters and sorts by: a family's classification (Serif, Sans Serif, Script…),
//! its outline format and whether it is variable, read from the font's own tables (OS/2
//! `sFamilyClass` and PANOSE, `post.isFixedPitch`, `fvar`, `CFF `/`glyf`) and, where those say
//! nothing, from its outlines (a joined script) and its name. Photoshop's font menu offers the
//! same classes.

use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size};
use skrifa::raw::{FontRef, TableProvider};

/// A family's classification, as the font menu's class filter lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FontClass {
    Serif,
    SlabSerif,
    SansSerif,
    Script,
    Monospace,
    Handwritten,
    Blackletter,
    Decorative,
}

impl FontClass {
    /// Every class, in menu order.
    pub const ALL: [FontClass; 8] = [
        FontClass::Serif,
        FontClass::SlabSerif,
        FontClass::SansSerif,
        FontClass::Script,
        FontClass::Monospace,
        FontClass::Handwritten,
        FontClass::Blackletter,
        FontClass::Decorative,
    ];

    /// The English menu label (translated by the UI).
    pub fn label(self) -> &'static str {
        match self {
            FontClass::Serif => "Serif",
            FontClass::SlabSerif => "Slab Serif",
            FontClass::SansSerif => "Sans Serif",
            FontClass::Script => "Script",
            FontClass::Monospace => "Monospace",
            FontClass::Handwritten => "Handwritten",
            FontClass::Blackletter => "Blackletter",
            FontClass::Decorative => "Decorative",
        }
    }

    /// The stable key for commands and saved filters (`"slabSerif"`).
    pub fn key(self) -> &'static str {
        match self {
            FontClass::Serif => "serif",
            FontClass::SlabSerif => "slabSerif",
            FontClass::SansSerif => "sansSerif",
            FontClass::Script => "script",
            FontClass::Monospace => "monospace",
            FontClass::Handwritten => "handwritten",
            FontClass::Blackletter => "blackletter",
            FontClass::Decorative => "decorative",
        }
    }

    /// The class with this [`Self::key`].
    pub fn from_key(key: &str) -> Option<FontClass> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
}

/// How a family's outlines are stored, as the font menu's format badge shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontFormat {
    /// OpenType with PostScript (CFF) outlines.
    OpenType,
    /// TrueType outlines (`glyf`), including OpenType fonts that use them.
    TrueType,
    /// A variable font (`fvar`), whatever its outlines.
    Variable,
}

impl FontFormat {
    /// The badge text: Photoshop's "O", "TT" and "VAR".
    pub fn badge(self) -> &'static str {
        match self {
            FontFormat::OpenType => "O",
            FontFormat::TrueType => "TT",
            FontFormat::Variable => "VAR",
        }
    }
}

/// What the font menu knows about a family, from its representative (regular) face.
#[derive(Clone, Debug, PartialEq)]
pub struct FamilyTraits {
    pub class: Option<FontClass>,
    pub format: FontFormat,
    /// The 10 PANOSE digits (all 0 when the font doesn't say).
    pub panose: [u8; 10],
    /// `usWeightClass` (400 when absent).
    pub weight: u16,
}

impl FamilyTraits {
    pub fn variable(&self) -> bool {
        self.format == FontFormat::Variable
    }
}

/// Read a face's traits. Missing or malformed tables fall back to "unknown", never to an error.
pub fn traits_of(family: &str, font: &FontRef) -> FamilyTraits {
    let os2 = font.os2().ok();
    let family_class = os2.as_ref().map_or(0, |t| t.s_family_class());
    let mut panose = [0u8; 10];
    if let Some(bytes) = os2.as_ref().map(|t| t.panose_10()) {
        for (slot, b) in panose.iter_mut().zip(bytes.iter()) {
            *slot = *b;
        }
    }
    let weight = os2.as_ref().map_or(400, |t| t.us_weight_class()).clamp(1, 1000);
    let fixed_pitch = font.post().ok().is_some_and(|p| p.is_fixed_pitch() != 0);
    let format = if font.fvar().is_ok() {
        FontFormat::Variable
    } else if font.cff().is_ok() || font.cff2().is_ok() {
        FontFormat::OpenType
    } else {
        FontFormat::TrueType
    };
    FamilyTraits { class: classify_by(family, family_class, panose, fixed_pitch, &|| joined_script(font)), format, panose, weight }
}

/// Lowercase letters with neither ascender nor descender: a joined script carries their strokes
/// past the letter's advance, into the next letter.
const JOINING: &str = "acemnrsuvwxz";

/// The point at `t` of a cubic, in one coordinate.
fn cubic(p: [f32; 4], t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p[0] + 3.0 * u * u * t * p[1] + 3.0 * u * t * t * p[2] + t * t * t * p[3]
}

/// Where between its ends a cubic turns back in one coordinate, in order.
fn turns(p: [f32; 4]) -> impl Iterator<Item = f32> {
    // The roots of its derivative a·t² + b·t + c.
    let (d0, d1, d2) = (p[1] - p[0], p[2] - p[1], p[3] - p[2]);
    let (a, b, c) = (d0 - 2.0 * d1 + d2, 2.0 * (d1 - d0), d0);
    // In the form that stays exact as `a` goes to 0 (a curve raised from a quadratic).
    let q = -0.5 * (b + (b * b - 4.0 * a * c).sqrt().copysign(b));
    let (r, s) = (q / a, c / q);
    [r.min(s), r.max(s)].into_iter().filter(|&t| t > 0.0 && t < 1.0)
}

/// A piece of an outline that only rises or only falls: the cubic `x`, `y` from `t0` to `t1`.
struct Side {
    x: [f32; 4],
    y: [f32; 4],
    t0: f32,
    t1: f32,
}

impl Side {
    /// The heights of its two ends.
    fn ends(&self) -> [f32; 2] {
        [cubic(self.y, self.t0), cubic(self.y, self.t1)]
    }

    /// Where it crosses the height `y`, if it does.
    fn crossing(&self, y: f32) -> Option<f32> {
        let [from, to] = self.ends();
        if (from <= y) == (to <= y) {
            return None;
        }
        // Halved down to the precision of `t`: the piece crosses a height only once.
        let (mut lo, mut hi) = (self.t0, self.t1);
        for _ in 0..f32::MANTISSA_DIGITS {
            let mid = (lo + hi) / 2.0;
            if (cubic(self.y, mid) <= y) == (from <= y) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(cubic(self.x, (lo + hi) / 2.0))
    }
}

/// Outline pen keeping the outline's sides, its curves as they are, and how far it reaches to each
/// side, the curves' bulges included.
struct Sides {
    sides: Vec<Side>,
    start: (f32, f32),
    at: (f32, f32),
    left: f32,
    right: f32,
}

impl Sides {
    fn new() -> Self {
        Self { sides: Vec::new(), start: (0.0, 0.0), at: (0.0, 0.0), left: f32::MAX, right: f32::MIN }
    }

    fn reach(&mut self, x: f32) {
        self.left = self.left.min(x);
        self.right = self.right.max(x);
    }
}

impl skrifa::outline::OutlinePen for Sides {
    fn move_to(&mut self, x: f32, y: f32) {
        self.reach(x);
        self.start = (x, y);
        self.at = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        // The same line as a cubic.
        let (x0, y0) = self.at;
        let third = |from: f32, to: f32| from + (to - from) / 3.0;
        self.curve_to(third(x0, x), third(y0, y), third(x, x0), third(y, y0), x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        // The same curve as a cubic.
        let third = |end: f32, control: f32| end + (control - end) * 2.0 / 3.0;
        let (x0, y0) = self.at;
        self.curve_to(third(x0, cx), third(y0, cy), third(x, cx), third(y, cy), x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (xs, ys) = ([self.at.0, cx0, cx1, x], [self.at.1, cy0, cy1, y]);
        for t in turns(xs) {
            self.reach(cubic(xs, t));
        }
        self.reach(x);
        let mut t0 = 0.0;
        for t1 in turns(ys).chain([1.0]) {
            self.sides.push(Side { x: xs, y: ys, t0, t1 });
            t0 = t1;
        }
        self.at = (x, y);
    }
    fn close(&mut self) {
        self.line_to(self.start.0, self.start.1);
    }
}

/// Whether the face is drawn as a joined script, for fonts whose tables don't say (many script
/// fonts from small foundries leave `sFamilyClass` and PANOSE at 0, and few have "Script" in their
/// name). Two things in the outlines give it away: the lowercase strokes reach past the advance to
/// join the neighbouring letters, on average 4 % of the em or more (text faces, italics included,
/// stay inside it), or they reach past it a little and the `l` leans 22° or more (a slanted script
/// whose joins are shorter).
pub(crate) fn joined_script(font: &FontRef) -> bool {
    script_measures(font).is_some_and(|(overhang, lean)| overhang >= 0.04 || (overhang >= 0.005 && lean >= 22.0))
}

/// How far the [`JOINING`] letters reach past their advance (mean, in em) and how far the `l`
/// leans (degrees, positive to the right). `None` when the font has too few of those letters.
fn script_measures(font: &FontRef) -> Option<(f32, f32)> {
    let upm = f32::from(font.head().map_or(1000, |h| h.units_per_em()).max(16));
    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let outline = |c: char| {
        let g = charmap.map(c)?;
        let mut pen = Sides::new();
        outlines.get(g)?.draw(skrifa::outline::DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok()?;
        (!pen.sides.is_empty()).then_some((pen, metrics.advance_width(g)?))
    };
    let (mut overhang, mut letters) = (0.0f32, 0);
    for (p, advance) in JOINING.chars().filter_map(outline) {
        overhang += ((p.right - advance).max(0.0) + (-p.left).max(0.0)) / upm;
        letters += 1;
    }
    // A font with only a few of them (symbols, a caps-only face) says too little.
    if letters < JOINING.len() / 2 {
        return None;
    }
    let overhang = overhang / letters as f32;
    let lean = outline('l').map_or(0.0, |(p, _)| lean(&p.sides));
    Some((overhang, lean))
}

/// The lean in degrees of the stroke outlined by `sides`: how its middle moves from its bottom
/// fifth to its top fifth. The middle is measured across the stroke at even heights, so it doesn't
/// depend on where the outline's points sit.
fn lean(sides: &[Side]) -> f32 {
    let (y0, y1) = sides.iter().flat_map(Side::ends).fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
    let h = y1 - y0;
    if h <= 0.0 {
        return 0.0;
    }
    // Halfway between the outermost sides at height `y`.
    let across = |y: f32| {
        let (l, r) = sides.iter().filter_map(|s| s.crossing(y)).fold((f32::MAX, f32::MIN), |(l, r), x| (l.min(x), r.max(x)));
        (l <= r).then_some(((l + r) / 2.0, y))
    };
    // The mean of those over the fifth that starts at `from`; `None` where the outline has a gap.
    let middle = |from: f32| {
        let (x, y, n) =
            (0..8).filter_map(|i| across(from + 0.2 * h * (i as f32 + 0.5) / 8.0)).fold((0.0, 0.0, 0.0f32), |(x, y, n), p| (x + p.0, y + p.1, n + 1.0));
        (n > 0.0).then(|| (x / n, y / n))
    };
    match (middle(y0), middle(y1 - 0.2 * h)) {
        (Some(bottom), Some(top)) => ((top.0 - bottom.0) / (top.1 - bottom.1)).atan().to_degrees(),
        _ => 0.0,
    }
}

/// Name fragments (lowercase) that mark a blackletter face; the tables have no class for it.
const BLACKLETTER: [&str; 7] = ["fraktur", "blackletter", "black letter", "textura", "old english", "schwabacher", "rotunda"];

/// Classify from the OS/2 `sFamilyClass` (high byte: the IBM class), the PANOSE digits, the
/// `post` fixed-pitch flag and, last, the family name.
pub fn classify(family: &str, family_class: i16, panose: [u8; 10], fixed_pitch: bool) -> Option<FontClass> {
    classify_by(family, family_class, panose, fixed_pitch, &|| false)
}

/// [`classify`], with `joined` telling whether the outlines are a joined script
/// ([`joined_script`]), asked only where the tables leave it open.
fn classify_by(family: &str, family_class: i16, panose: [u8; 10], fixed_pitch: bool, joined: &dyn Fn() -> bool) -> Option<FontClass> {
    let name = family.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    // Whole words of the name, so "Encode Sans" isn't read as a "code" font.
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // PANOSE Latin Text proportion 9 is monospaced.
    if fixed_pitch || (panose[0] == 2 && panose[3] == 9) {
        return Some(FontClass::Monospace);
    }
    if has(&BLACKLETTER) {
        return Some(FontClass::Blackletter);
    }
    // PANOSE family kind: 3 Latin Hand Written, 4 Latin Decoratives, 5 Latin Symbol.
    match panose[0] {
        // Latin Hand Written holds scripts and handwriting alike: a joined one is a script, but for a
        // marker or chalk face, as below.
        3 => return Some(if family_class >> 8 == 10 || (!has(&["marker", "chalk"]) && joined()) { FontClass::Script } else { FontClass::Handwritten }),
        4 | 5 => return Some(FontClass::Decorative),
        _ => {}
    }
    match family_class >> 8 {
        // 4 is Clarendon: bracketed serifs (Georgia), not slabs.
        1..=4 | 7 => return Some(FontClass::Serif),
        5 => return Some(FontClass::SlabSerif),
        8 => return Some(FontClass::SansSerif),
        9 | 12 => return Some(FontClass::Decorative),
        // A marker or chalk face is lettering, its strokes overlapping or not; a joined one of the
        // others is a script.
        10 => {
            return Some(if has(&["marker", "chalk"]) || (has(&["hand", "brush", "pen"]) && !joined()) { FontClass::Handwritten } else { FontClass::Script });
        }
        _ => {}
    }
    // PANOSE Latin Text serif style: 11-15 are sans (normal, obtuse, perpendicular, flared,
    // rounded); square (6) is a slab; the rest, the square coves (bracketed serifs, as Georgia's)
    // included, are serifs.
    if panose[0] == 2 {
        match panose[1] {
            11..=15 => return Some(FontClass::SansSerif),
            6 => return Some(FontClass::SlabSerif),
            2..=10 => return Some(FontClass::Serif),
            _ => {}
        }
    }
    // Then the outlines: a joined script is a script whatever else its name says, but for a marker
    // or chalk face, whose overlapping strokes are lettering.
    if !has(&["marker", "chalk"]) && joined() {
        return Some(FontClass::Script);
    }
    // Last, the name.
    if words.iter().any(|w| matches!(*w, "mono" | "monospace" | "monospaced" | "code" | "courier") || w.starts_with("consol")) {
        Some(FontClass::Monospace)
    } else if has(&["slab"]) {
        Some(FontClass::SlabSerif)
    } else if has(&["sans", "grotesk", "grotesque", "gothic"]) {
        Some(FontClass::SansSerif)
    } else if has(&["serif", "roman", "garamond", "times", "bodoni", "baskerville", "caslon"]) {
        Some(FontClass::Serif)
    } else if has(&["hand", "marker", "brush", "chalk"]) {
        Some(FontClass::Handwritten)
    } else if has(&["script"]) {
        Some(FontClass::Script)
    } else {
        None
    }
}

/// How unlike `b` is to `a`: 0 for the same traits, larger the more they differ. Used to list
/// similar fonts (Photoshop's "Show similar fonts"): the class matters most, then the PANOSE
/// digits both fonts state (serif style, weight, proportion, contrast…), then the weight.
pub fn difference(a: &FamilyTraits, b: &FamilyTraits) -> f32 {
    let mut d = 0.0;
    if a.class != b.class {
        d += 20.0;
    }
    // Digits 1..=9; 0 and 1 mean "any"/"no fit", so only stated digits count.
    for (x, y) in a.panose.iter().zip(b.panose.iter()).skip(1) {
        if *x > 1 && *y > 1 {
            d += f32::from(x.abs_diff(*y)).min(6.0);
        }
    }
    d + f32::from(a.weight.abs_diff(b.weight)) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [u8; 10] = [0; 10];

    #[test]
    fn the_os2_class_wins_over_the_name() {
        assert_eq!(classify("Georgia", 0x0105, NONE, false), Some(FontClass::Serif));
        assert_eq!(classify("Georgia", 0x0405, NONE, false), Some(FontClass::Serif), "Clarendon is a serif");
        assert_eq!(classify("Rockwell", 0x0501, NONE, false), Some(FontClass::SlabSerif));
        assert_eq!(classify("Arial", 0x0805, NONE, false), Some(FontClass::SansSerif));
        assert_eq!(classify("Edwardian Script ITC", 0x0a05, NONE, false), Some(FontClass::Script));
        assert_eq!(classify("Wingdings", 0x0c00, NONE, false), Some(FontClass::Decorative));
    }

    #[test]
    fn panose_classifies_fonts_without_an_os2_class() {
        let sans = [2, 11, 6, 4, 2, 2, 2, 2, 2, 4];
        let slab = [2, 6, 6, 3, 2, 2, 2, 2, 2, 4];
        let serif = [2, 2, 6, 3, 5, 4, 5, 2, 3, 4];
        let hand = [3, 1, 1, 1, 1, 1, 1, 1, 1, 1];
        let deco = [4, 1, 1, 1, 1, 1, 1, 1, 1, 1];
        let mono = [2, 11, 6, 9, 2, 2, 2, 2, 2, 4];
        assert_eq!(classify("A", 0, sans, false), Some(FontClass::SansSerif));
        assert_eq!(classify("B", 0, slab, false), Some(FontClass::SlabSerif));
        assert_eq!(classify("C", 0, serif, false), Some(FontClass::Serif));
        assert_eq!(classify("D", 0, hand, false), Some(FontClass::Handwritten));
        assert_eq!(classify("E", 0, deco, false), Some(FontClass::Decorative));
        assert_eq!(classify("F", 0, mono, false), Some(FontClass::Monospace));
        // Georgia: square cove serifs are bracketed serifs, not slabs.
        assert_eq!(classify("Georgia", 0, [2, 4, 5, 2, 5, 4, 5, 2, 3, 3], false), Some(FontClass::Serif));
    }

    #[test]
    fn fixed_pitch_and_names_decide_the_rest() {
        assert_eq!(classify("Anything", 0x0805, NONE, true), Some(FontClass::Monospace), "fixed pitch beats the class");
        assert_eq!(classify("UnifrakturMaguntia", 0, NONE, false), Some(FontClass::Blackletter));
        assert_eq!(classify("Old English Text MT", 0x0805, NONE, false), Some(FontClass::Blackletter));
        assert_eq!(classify("Roboto Slab", 0, NONE, false), Some(FontClass::SlabSerif));
        assert_eq!(classify("Noto Serif", 0, NONE, false), Some(FontClass::Serif));
        assert_eq!(classify("Noto Sans", 0, NONE, false), Some(FontClass::SansSerif));
        assert_eq!(classify("Fira Code", 0, NONE, false), Some(FontClass::Monospace));
        assert_eq!(classify("Space Mono", 0, NONE, false), Some(FontClass::Monospace));
        // "code" inside a word, or a name the tables contradict, doesn't make a monospace.
        assert_eq!(classify("Encode Sans", 0, NONE, false), Some(FontClass::SansSerif));
        assert_eq!(classify("Encode Sans", 0x0805, NONE, false), Some(FontClass::SansSerif));
        assert_eq!(classify("Code Pro Sans", 0x0805, NONE, false), Some(FontClass::SansSerif), "the class beats the name");
        assert_eq!(classify("Permanent Marker", 0, NONE, false), Some(FontClass::Handwritten));
        assert_eq!(classify("Unknowable", 0, NONE, false), None);
        // Out-of-range or garbage table values don't panic or misfile.
        assert_eq!(classify("X", i16::MIN, [255; 10], false), None);
        assert_eq!(classify("X", -1, [2, 200, 0, 0, 0, 0, 0, 0, 0, 0], false), None);
    }

    #[test]
    fn similar_fonts_share_class_shape_and_weight() {
        let t = |class, panose, weight| FamilyTraits { class: Some(class), format: FontFormat::TrueType, panose, weight };
        let arial = t(FontClass::SansSerif, [2, 11, 6, 4, 2, 2, 2, 2, 2, 4], 400);
        let helvetica = t(FontClass::SansSerif, [2, 11, 6, 4, 2, 2, 2, 2, 2, 4], 400);
        let arial_black = t(FontClass::SansSerif, [2, 11, 10, 4, 2, 1, 2, 2, 2, 4], 900);
        let times = t(FontClass::Serif, [2, 2, 6, 3, 5, 4, 5, 2, 3, 4], 400);
        assert_eq!(difference(&arial, &helvetica), 0.0);
        assert!(difference(&arial, &arial_black) < difference(&arial, &times));
        assert!(difference(&arial, &times) >= 20.0, "another class is far away");
    }

    #[test]
    fn bundled_families_are_read_from_their_tables() {
        let mut db = crate::FontDb::new();
        let mono = db.family_traits(crate::fonts::MONO_FAMILY).expect("the bundled mono font");
        assert_eq!(mono.class, Some(FontClass::Monospace));
        // Inter states no class or PANOSE: it is read, but left unclassified rather than guessed.
        let sans = db.family_traits(crate::fonts::DEFAULT_FAMILY).expect("the bundled UI font");
        assert!(sans.class.is_none() || sans.class == Some(FontClass::SansSerif), "{:?}", sans.class);
        assert!((1..=1000).contains(&sans.weight));
        assert_eq!(db.family_traits("No Such Family"), None);
        assert_eq!(db.family_traits(crate::fonts::DEFAULT_FAMILY), Some(sans), "cached");
    }

    #[test]
    fn class_keys_round_trip() {
        for c in FontClass::ALL {
            assert_eq!(FontClass::from_key(c.key()), Some(c));
        }
        assert_eq!(FontClass::from_key("slabSerif"), Some(FontClass::SlabSerif));
        assert_eq!(FontClass::from_key("nope"), None);
    }

    /// `font` with one table's bytes changed in place by `edit`.
    fn patched(font: &[u8], tag: &[u8; 4], edit: impl Fn(&mut [u8])) -> Vec<u8> {
        let mut out = font.to_vec();
        let n = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let r = (0..n).map(|i| 12 + 16 * i).find(|&r| &font[r..r + 4] == tag).expect("the table is there");
        let be32 = |o: usize| u32::from_be_bytes([font[o], font[o + 1], font[o + 2], font[o + 3]]) as usize;
        let (off, len) = (be32(r + 8), be32(r + 12));
        edit(&mut out[off..off + len]);
        out
    }

    /// Inter with no `sFamilyClass` and no PANOSE: the tables say nothing, as in most script
    /// fonts from small foundries.
    fn silent(font: &[u8]) -> Vec<u8> {
        patched(font, b"OS/2", |t| t[30..42].fill(0))
    }

    /// `font` with the [`JOINING`] letters' advances cut by a tenth of the em, so their strokes
    /// reach into the next letter as a joined script's do.
    fn joined(font: &[u8]) -> Vec<u8> {
        let f = FontRef::new(font).unwrap();
        let upm = f.head().unwrap().units_per_em();
        let metrics = usize::from(f.hhea().unwrap().number_of_h_metrics());
        let ids: Vec<usize> = JOINING.chars().filter_map(|c| f.charmap().map(c)).map(|g| g.to_u32() as usize).collect();
        patched(font, b"hmtx", |t| {
            for &g in ids.iter().filter(|&&g| g < metrics) {
                let a = u16::from_be_bytes([t[4 * g], t[4 * g + 1]]);
                t[4 * g..4 * g + 2].copy_from_slice(&a.saturating_sub(upm / 10).to_be_bytes());
            }
        })
    }

    /// Many script fonts leave `sFamilyClass` and PANOSE at 0, so only a "Script" in the name put
    /// them under Script, and the class filter missed most of them. A face whose lowercase strokes
    /// run into the next letter is a script, whatever its name.
    #[test]
    fn a_joined_script_whose_tables_say_nothing_is_a_script() {
        let inter = crate::fonts::INTER_REGULAR.as_slice();
        let class = |name: &str, font: &[u8]| traits_of(name, &FontRef::new(font).unwrap()).class;
        let (silent, script) = (silent(inter), joined(&silent(inter)));
        assert!(!joined_script(&FontRef::new(&silent).unwrap()), "a text face's letters stay inside their advances");
        assert!(joined_script(&FontRef::new(&script).unwrap()));
        assert_eq!(class("Quill", &silent), None, "nothing to go on");
        assert_eq!(class("Quill", &script), Some(FontClass::Script), "its outlines are a joined script");
        assert_eq!(class("Sunday Handmade", &silent), Some(FontClass::Handwritten), "the name, when the outlines aren't joined");
        assert_eq!(class("Sunday Handmade", &script), Some(FontClass::Script), "joined outlines outrank a 'hand' in the name");
        assert_eq!(class("Felt Marker", &script), Some(FontClass::Handwritten), "a marker's overlapping strokes are lettering");
        // Tables that say what the font is still decide: a sans PANOSE keeps it a sans.
        let sans = patched(&script, b"OS/2", |t| t[32..42].copy_from_slice(&[2, 11, 6, 4, 2, 2, 2, 2, 2, 4]));
        assert_eq!(class("Quill", &sans), Some(FontClass::SansSerif));
    }

    /// PANOSE "Latin Hand Written" holds formal scripts and casual handwriting alike: a joined one
    /// is a script.
    #[test]
    fn a_joined_latin_hand_written_face_is_a_script() {
        let hand = [3, 2, 5, 7, 0, 0, 0, 2, 0, 2];
        assert_eq!(classify_by("Velvet", 0, hand, false, &|| true), Some(FontClass::Script));
        assert_eq!(classify_by("Doodle", 0, hand, false, &|| false), Some(FontClass::Handwritten));
        assert_eq!(classify_by("Felt Marker", 0, hand, false, &|| true), Some(FontClass::Handwritten), "a marker's overlapping strokes are lettering");
        assert_eq!(classify_by("Brush Pen", 0x0a00, NONE, false, &|| true), Some(FontClass::Script));
        assert_eq!(classify_by("Brush Pen", 0x0a00, NONE, false, &|| false), Some(FontClass::Handwritten));
        // A monospaced face is monospaced, joined or not.
        assert_eq!(classify_by("Script Mono", 0, NONE, true, &|| true), Some(FontClass::Monospace));
    }

    /// How far an outline reaches doesn't depend on where its curves are split.
    #[test]
    fn a_curve_reaches_as_far_as_its_bulge() {
        use skrifa::outline::OutlinePen;
        let reach = |draw: &dyn Fn(&mut Sides)| {
            let mut pen = Sides::new();
            pen.move_to(480.0, 0.0);
            draw(&mut pen);
            (pen.left, pen.right)
        };
        // The curve through (580, 250), whole, split there, and as a cubic; then its mirror image.
        let whole = reach(&|p| p.quad_to(680.0, 250.0, 480.0, 500.0));
        let split = reach(&|p| {
            p.quad_to(580.0, 125.0, 580.0, 250.0);
            p.quad_to(580.0, 375.0, 480.0, 500.0);
        });
        let cubic = reach(&|p| p.curve_to(480.0 + 400.0 / 3.0, 500.0 / 3.0, 480.0 + 400.0 / 3.0, 1000.0 / 3.0, 480.0, 500.0));
        let mirrored = reach(&|p| p.quad_to(280.0, 250.0, 480.0, 500.0));
        for (got, want) in [(whole, split), (cubic, split), (mirrored, (380.0, 480.0))] {
            assert!((got.0 - want.0).abs() < 0.1 && (got.1 - want.1).abs() < 0.1, "{got:?}, not {want:?}");
        }
    }

    /// A straight stroke leans the same with or without more points along its sides, on one side
    /// as well as on both.
    #[test]
    fn a_strokes_lean_does_not_depend_on_its_points() {
        use skrifa::outline::OutlinePen;
        let want = 0.36f32.atan().to_degrees();
        // Heights of the points between the corners, up the right side and down the left one.
        for (up, down) in [(&[][..], &[][..]), (&[200.0, 800.0], &[800.0, 200.0]), (&[800.0], &[200.0]), (&[850.0, 900.0, 950.0], &[])] {
            let mut pen = Sides::new();
            pen.move_to(0.0, 0.0);
            for &y in [0.0].iter().chain(up).chain(&[1000.0]) {
                pen.line_to(0.36 * y + 160.0, y);
            }
            for &y in [1000.0].iter().chain(down) {
                pen.line_to(0.36 * y, y);
            }
            pen.close();
            let got = lean(&pen.sides);
            assert!((got - want).abs() < 0.1, "{got}, not {want}, with points at {up:?} and {down:?}");
        }
    }

    /// Nor does a curved stroke's lean depend on where its curves are split, and it is the lean of
    /// the curves themselves, not of straight lines between points on them.
    #[test]
    fn a_curved_strokes_lean_does_not_depend_on_its_splits() {
        use skrifa::outline::OutlinePen;
        type P = (f32, f32);
        let mid = |a: P, b: P| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        // Each curve cut in half `halvings` times over.
        fn draw(pen: &mut Sides, [a, b, c, d]: [P; 4], halvings: u32, mid: &dyn Fn(P, P) -> P) {
            if halvings == 0 {
                return pen.curve_to(b.0, b.1, c.0, c.1, d.0, d.1);
            }
            let (ab, bc, cd) = (mid(a, b), mid(b, c), mid(c, d));
            let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
            let m = mid(abc, bcd);
            draw(pen, [a, ab, abc, m], halvings - 1, mid);
            draw(pen, [m, bcd, cd, d], halvings - 1, mid);
        }
        // An S-shaped edge, and one that dips below its start and rises above its end; the
        // stroke's other edge is the same curve 100 units to the right.
        for edge in [[(0.0, 0.0), (113.0, 161.0), (743.0, 332.0), (400.0, 1000.0)], [(0.0, 0.0), (90.0, -300.0), (500.0, 1300.0), (400.0, 1000.0)]] {
            let measure = |halvings: u32| {
                let right = edge.map(|(x, y): P| (x + 100.0, y));
                let mut pen = Sides::new();
                pen.move_to(edge[0].0, edge[0].1);
                draw(&mut pen, edge, halvings, &mid);
                pen.line_to(right[3].0, right[3].1);
                draw(&mut pen, [right[3], right[2], right[1], right[0]], halvings, &mid);
                pen.close();
                lean(&pen.sides)
            };
            let whole = measure(0);
            for halvings in [1, 2, 6] {
                let split = measure(halvings);
                assert!((whole - split).abs() < 0.01, "{whole} whole, {split} with the curves halved {halvings} times");
            }
        }
    }
}
