//! Typed style model for type (text) layers: character runs, paragraph runs, point/box shape and
//! warp. Pure data; layout and rendering live in `photocraft-text`.
//!
//! Units follow Photoshop's Character/Paragraph panels: sizes, leading, indents and spacing are in
//! **points** (converted to pixels with the document resolution: `px = pt * dpi / 72`), tracking
//! is in 1/1000 em, and box bounds are in text-space **pixels** (before the layer transform).
//!
//! Runs cover the text by **UTF-8 byte length**, in order. A run list whose lengths don't add up
//! to `text.len()` is normalised by [`crate::TextLayer::char_runs`] (the last run is stretched or
//! truncated), so edits never produce unstyled text.

use photocraft_color::Color;
use serde::{Deserialize, Serialize};

/// Kerning mode (Photoshop: Metrics, Optical, 0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Kerning {
    /// Font kerning (`kern` feature).
    #[default]
    Metrics,
    /// Photoshop's optical kerning: pair spacing computed from the glyph outlines.
    Optical,
    /// No automatic kerning (Photoshop's "0" / manual kerning).
    Off,
}

/// Which digits the text's 0–9 are drawn with. The stored text keeps the digits as typed, so a
/// search, a copy and a PSD keep them; only the drawn glyphs change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Digits {
    /// As typed.
    #[default]
    AsTyped,
    /// Western digits (0–9), also for digits typed in an Indic or the Arabic script.
    Western,
    /// The digits of the Indic script of the last letter before them in the paragraph; Western
    /// after a letter of any other script, or with none before, except that Arabic-Indic and
    /// Persian digits stay as typed there.
    Contextual,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Odia,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    /// Arabic-Indic digits (U+0660–U+0669), as Arabic text uses.
    ArabicIndic,
    /// Extended Arabic-Indic digits (U+06F0–U+06F9), as Persian and Urdu text use.
    Persian,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Caps {
    #[default]
    Normal,
    SmallCaps,
    AllCaps,
}

/// Superscript / subscript (Photoshop's `FontBaseline`). The run is drawn smaller and raised or
/// lowered; `size_pt` and `baseline_shift_pt` keep their own values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum FontBaseline {
    #[default]
    Normal,
    Superscript,
    Subscript,
}

/// An OpenType feature setting, e.g. `{ tag: "ss01", value: 1 }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct FontFeature {
    pub tag: String,
    pub value: u16,
}

/// A variable-font axis setting, e.g. `{ axis: "wght", value: 650.0 }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct FontVariation {
    pub axis: String,
    pub value: f32,
}

/// Character style (Photoshop's Character panel).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default)]
pub struct CharStyle {
    /// Family name ("Inter"). Empty = the default family.
    pub font_family: String,
    /// Face style name as shown in the UI ("Bold Italic"); informational, `weight`/`italic` rule.
    pub font_style: String,
    /// PostScript name from a PSD (`ArialMT`), used to find the exact face when present.
    pub postscript_name: Option<String>,
    /// CSS-style weight, 100–900.
    pub weight: u16,
    pub italic: bool,
    pub size_pt: f32,
    pub color: Color,
    /// Letter spacing in 1/1000 em.
    pub tracking: f32,
    /// Tsume: the share (0 to 1) of the blank on both sides of a character that is taken away (#32330).
    pub tsume: f32,
    /// Baseline-to-baseline distance in points; `None` = auto (paragraph `auto_leading` × size).
    pub leading_pt: Option<f32>,
    /// Positive raises the text.
    pub baseline_shift_pt: f32,
    pub horizontal_scale: f32,
    pub vertical_scale: f32,
    pub underline: bool,
    pub strikethrough: bool,
    pub faux_bold: bool,
    pub faux_italic: bool,
    /// Automatic (pair) kerning mode.
    pub kerning: Kerning,
    /// Manual kerning in 1/1000 em between this character and the next one (Photoshop stores it
    /// per character run as `Kerning`). Added to the automatic kerning of the pair.
    pub kern: f32,
    pub caps: Caps,
    /// Superscript or subscript.
    pub baseline: FontBaseline,
    /// Standard ligatures (`liga`/`clig`).
    pub ligatures: bool,
    /// Discretionary ligatures (`dlig`).
    pub discretionary_ligatures: bool,
    /// Extra OpenType features (`ss01`, `onum`, `tnum`, …).
    pub features: Vec<FontFeature>,
    /// Variable-font axis values.
    pub variations: Vec<FontVariation>,
    /// BCP-47 language tag (affects shaping and line breaking).
    pub language: Option<String>,
    /// Digit style: which script's digits 0–9 are drawn with.
    pub digits: Digits,
    /// Vertical type: roman text (Latin, digits) runs rotated 90° clockwise along the column
    /// (PSD `BaselineDirection` 2) instead of standing upright one character per em
    /// (`BaselineDirection` 1, what Photoshop's Vertical Type tool sets, #9470). CJK text stands
    /// upright either way.
    pub rotate_roman: bool,
    /// Applied character style (id in [`crate::TextStyles`]); `None` = "None". Attributes above
    /// stay fully resolved; differences from the style are local overrides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_sheet: Option<u32>,
}

impl Default for CharStyle {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_style: String::new(),
            postscript_name: None,
            weight: 400,
            italic: false,
            size_pt: 12.0,
            color: Color::BLACK,
            tracking: 0.0,
            tsume: 0.0,
            leading_pt: None,
            baseline_shift_pt: 0.0,
            horizontal_scale: 1.0,
            vertical_scale: 1.0,
            underline: false,
            strikethrough: false,
            faux_bold: false,
            faux_italic: false,
            kerning: Kerning::Metrics,
            kern: 0.0,
            caps: Caps::Normal,
            baseline: FontBaseline::Normal,
            ligatures: true,
            discretionary_ligatures: false,
            features: Vec::new(),
            variations: Vec::new(),
            language: None,
            digits: Digits::AsTyped,
            rotate_roman: false,
            style_sheet: None,
        }
    }
}

/// A character style applied to `len` UTF-8 bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct TextRun {
    pub len: usize,
    pub style: CharStyle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    /// Justified, last line left.
    JustifyLeft,
    /// Justified, last line centered.
    JustifyCenter,
    /// Justified, last line right.
    JustifyRight,
    /// Justified including the last line.
    JustifyAll,
}

impl TextAlign {
    pub fn is_justified(self) -> bool {
        matches!(self, Self::JustifyLeft | Self::JustifyCenter | Self::JustifyRight | Self::JustifyAll)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum TextDirection {
    /// From the first strong character (Unicode bidi rules).
    #[default]
    Auto,
    Ltr,
    Rtl,
}

/// The longest name, in bytes, of a kinsoku or mojikumi set of a file ([`Kinsoku::Other`], [`Mojikumi::Other`]): a PSD does not
/// read a longer one back, as it would be copied into every paragraph that uses it.
pub const MAX_SET_NAME: usize = 128;

/// The set of characters a paragraph keeps off the start and end of a line (kinsoku). Kept with the
/// text; the layout does not apply it yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Kinsoku {
    #[default]
    None,
    JisWeak,
    JisMaximum,
    /// A set of a file that is none of the above, by its name there.
    Other(String),
}

/// The table a paragraph takes the spacing of its Japanese text from (mojikumi). Kept with the
/// text; the layout does not apply it yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Mojikumi {
    #[default]
    None,
    Set1,
    Set2,
    Set3,
    Set4,
    /// A table of a file that is none of the above, by its name there.
    Other(String),
}

/// The least, wanted and most spacing of a paragraph's text, as shares of the normal spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct SpacingRange {
    pub minimum: f32,
    pub desired: f32,
    pub maximum: f32,
}

impl SpacingRange {
    /// Word spacing (shares of the font's space) of a new paragraph, and its limits.
    pub const WORD: Self = Self::new(0.8, 1.0, 1.33);
    pub const WORD_LIMITS: (f32, f32) = (0.0, 10.0);
    /// Letter spacing (shares of the font's space, added after each character).
    pub const LETTER: Self = Self::new(0.0, 0.0, 0.0);
    pub const LETTER_LIMITS: (f32, f32) = (-1.0, 5.0);
    /// Glyph scaling (shares of the glyphs' width).
    pub const GLYPH: Self = Self::new(1.0, 1.0, 1.0);
    pub const GLYPH_LIMITS: (f32, f32) = (0.5, 2.0);

    pub const fn new(minimum: f32, desired: f32, maximum: f32) -> Self {
        Self { minimum, desired, maximum }
    }

    /// Whether the values are in order and inside `limits`.
    pub fn is_valid(&self, (least, most): (f32, f32)) -> bool {
        least <= self.minimum && self.minimum <= self.desired && self.desired <= self.maximum && self.maximum <= most
    }
}

/// The spacing a paragraph's unjustified lines are set with: the desired value of each range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DesiredSpacing {
    pub word: f32,
    pub letter: f32,
    pub glyph: f32,
}

/// Paragraph style (Photoshop's Paragraph panel).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default)]
pub struct ParagraphStyle {
    pub align: TextAlign,
    pub first_line_indent_pt: f32,
    pub start_indent_pt: f32,
    pub end_indent_pt: f32,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    /// Auto leading as a multiple of the font size (Photoshop default 1.2).
    pub auto_leading: f32,
    pub direction: TextDirection,
    pub hyphenate: bool,
    /// Roman hanging punctuation: in box text, the punctuation mark at either end of a line stands
    /// outside the text edge and takes no room when lines are broken (#31472).
    pub hanging_punctuation: bool,
    /// A word hyphenates when it has more letters than this. The reference shows one less.
    pub hyphenate_word_size: u32,
    /// Fewest letters before the hyphen.
    pub hyphenate_after_first: u32,
    /// Fewest letters after the hyphen.
    pub hyphenate_before_last: u32,
    /// Most lines in a row that end in a hyphen; 0 = no limit.
    pub hyphenate_limit: u32,
    /// A word hyphenates only when its line would otherwise be left with more space than this, in
    /// document pixels at any resolution, as the reference compares it. Unused in justified text.
    pub hyphenation_zone: f32,
    /// Whether words that start with a capital hyphenate.
    pub hyphenate_capitalized: bool,
    /// Applied paragraph style (id in [`crate::TextStyles`]); `None` = Basic Paragraph.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_sheet: Option<u32>,
    /// Bulleted or numbered list item (#6725); `None` = not a list item. Always serialized, so
    /// `list` is a paragraph attribute that styles can set and clear.
    pub list: Option<ListStyle>,
    pub kinsoku: Kinsoku,
    pub mojikumi: Mojikumi,
    /// Word spacing (#29156), in shares of the font's space.
    pub word_spacing: SpacingRange,
    /// Letter spacing, in shares of the font's space.
    pub letter_spacing: SpacingRange,
    /// Glyph scaling, in shares of the glyphs' width.
    pub glyph_scaling: SpacingRange,
}

impl ParagraphStyle {
    /// The desired word and letter spacing and glyph scaling, inside their limits whatever a file says.
    pub fn desired_spacing(&self) -> DesiredSpacing {
        let desired = |range: SpacingRange, default: SpacingRange, (least, most): (f32, f32)| {
            if range.desired.is_finite() { range.desired.clamp(least, most) } else { default.desired }
        };
        DesiredSpacing {
            word: desired(self.word_spacing, SpacingRange::WORD, SpacingRange::WORD_LIMITS),
            letter: desired(self.letter_spacing, SpacingRange::LETTER, SpacingRange::LETTER_LIMITS),
            glyph: desired(self.glyph_scaling, SpacingRange::GLYPH, SpacingRange::GLYPH_LIMITS),
        }
    }
}

impl ParagraphStyle {
    /// The side box and area text sets its lines to; not for point text and the Block layout of
    /// Dynamic Text, which use the stored alignment. Horizontal text set right-to-left keeps Left as
    /// its stored alignment, but its lines start at the right edge (#31461), and keeps Right as its
    /// stored alignment, but its lines start at the left edge (#33736). Vertical type and a
    /// direction taken from the text (Auto) keep the stored side.
    pub fn box_align(&self, vertical: bool) -> TextAlign {
        if self.set_from_right(vertical) {
            TextAlign::Right
        } else if self.set_from_left(vertical) {
            TextAlign::Left
        } else {
            self.align
        }
    }

    /// Whether box and area text stored as Left is set from the right edge.
    pub fn set_from_right(&self, vertical: bool) -> bool {
        self.align == TextAlign::Left && self.direction == TextDirection::Rtl && !vertical
    }

    /// Whether box and area text stored as Right is set from the left edge.
    pub fn set_from_left(&self, vertical: bool) -> bool {
        self.align == TextAlign::Right && self.direction == TextDirection::Rtl && !vertical
    }
}

impl Default for ParagraphStyle {
    fn default() -> Self {
        Self {
            align: TextAlign::Left,
            first_line_indent_pt: 0.0,
            start_indent_pt: 0.0,
            end_indent_pt: 0.0,
            space_before_pt: 0.0,
            space_after_pt: 0.0,
            auto_leading: 1.2,
            direction: TextDirection::Auto,
            hyphenate: false,
            hanging_punctuation: false,
            hyphenate_word_size: 6,
            hyphenate_after_first: 2,
            hyphenate_before_last: 2,
            hyphenate_limit: 0,
            hyphenation_zone: 36.0,
            hyphenate_capitalized: true,
            style_sheet: None,
            list: None,
            kinsoku: Kinsoku::None,
            mojikumi: Mojikumi::None,
            word_spacing: SpacingRange::WORD,
            letter_spacing: SpacingRange::LETTER,
            glyph_scaling: SpacingRange::GLYPH,
        }
    }
}

/// How a numbered list counts its items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Numbering {
    /// 1, 2, 3, …
    #[default]
    Decimal,
    /// a, b, … z, aa, ab, …
    LowerAlpha,
    /// A, B, … Z, AA, AB, …
    UpperAlpha,
    /// i, ii, iii, …
    LowerRoman,
    /// I, II, III, …
    UpperRoman,
}

/// The marker a list item is drawn with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum ListMarker {
    /// The same marker before every item ("•", "*", "-").
    Bullet { marker: String },
    /// The item's number in `numbering`, then `suffix` (the "." of "1.", the ")" of "a)").
    Numbered { numbering: Numbering, suffix: String },
}

/// A paragraph's list style (#6725). The marker is drawn before the paragraph's text and is not
/// part of the text, so editing, copying and searching the text never see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default)]
pub struct ListStyle {
    pub marker: ListMarker,
    /// Nesting level, 0 the outermost. Numbered items count per tier.
    pub tier: u32,
    /// The number of a numbered list's first item.
    pub start: u32,
}

impl Default for ListStyle {
    fn default() -> Self {
        Self { marker: ListMarker::Bullet { marker: "\u{2022}".into() }, tier: 0, start: 1 }
    }
}

impl ListStyle {
    /// A numbered list in `numbering` from 1, with `suffix` after each number.
    pub fn numbered(numbering: Numbering, suffix: &str) -> Self {
        Self { marker: ListMarker::Numbered { numbering, suffix: suffix.into() }, ..Self::default() }
    }

    /// A bulleted list with `marker` before each item.
    pub fn bullet(marker: &str) -> Self {
        Self { marker: ListMarker::Bullet { marker: marker.into() }, ..Self::default() }
    }

    /// The marker of the item numbered `n` (bullets ignore it).
    pub fn marker_text(&self, n: u32) -> String {
        match &self.marker {
            ListMarker::Bullet { marker } => marker.clone(),
            ListMarker::Numbered { numbering, suffix } => format!("{}{suffix}", number_text(*numbering, n)),
        }
    }
}

/// `n` written in `numbering`. Letters and Roman numerals have no zero, and Roman numerals stop at
/// 3999: those numbers are written in decimal.
fn number_text(numbering: Numbering, n: u32) -> String {
    match numbering {
        Numbering::Decimal => n.to_string(),
        Numbering::LowerAlpha | Numbering::UpperAlpha if n > 0 => {
            // Bijective base 26: z is followed by aa.
            let base = if numbering == Numbering::LowerAlpha { b'a' } else { b'A' };
            let mut digits = Vec::new();
            let mut m = n;
            while m > 0 {
                m -= 1;
                digits.push(char::from(base + (m % 26) as u8));
                m /= 26;
            }
            digits.iter().rev().collect()
        }
        Numbering::LowerRoman | Numbering::UpperRoman if (1..4000).contains(&n) => {
            const ROMAN: [(u32, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let mut out = String::new();
            let mut m = n;
            for (value, letters) in ROMAN {
                while m >= value {
                    out.push_str(letters);
                    m -= value;
                }
            }
            if numbering == Numbering::UpperRoman { out.to_uppercase() } else { out }
        }
        _ => n.to_string(),
    }
}

/// The number of each paragraph of `paragraphs` (in order) in its list, for
/// [`ListStyle::marker_text`]; 0 for a bulleted item or a paragraph that is no list item. Only the
/// numbers are kept, so the marker text is made for the paragraphs that are laid out, not for
/// every paragraph of a long layer at once. A numbered item counts on from the numbered items before it at its tier, back to
/// the nearest paragraph that ends the list there: one that is no list item, a list item of a
/// lower tier, or a bulleted item of the same tier. Items of deeper tiers in between don't end
/// it. The count starts at the first item's `start`.
pub fn list_numbers(paragraphs: &[&ParagraphStyle]) -> Vec<u32> {
    let mut out = Vec::with_capacity(paragraphs.len());
    // The open list of each tier, by ascending tier (a stack): the number of its last numbered
    // item, `None` after a bullet. Each paragraph pushes at most one entry and pops only what it
    // ends, so the pass is linear in the paragraphs however deep their tiers go.
    let mut open: Vec<(u32, Option<u32>)> = Vec::new();
    for p in paragraphs {
        let Some(list) = &p.list else {
            open.clear();
            out.push(0);
            continue;
        };
        // A paragraph of a lower tier ends the deeper lists.
        while open.last().is_some_and(|(tier, _)| *tier > list.tier) {
            open.pop();
        }
        let same_tier = open.last_mut().filter(|(tier, _)| *tier == list.tier);
        let n = match (&list.marker, same_tier.as_ref().and_then(|o| o.1)) {
            (ListMarker::Numbered { .. }, Some(previous)) => Some(previous.saturating_add(1)),
            (ListMarker::Numbered { .. }, None) => Some(list.start),
            (ListMarker::Bullet { .. }, _) => None,
        };
        match same_tier {
            Some(slot) => slot.1 = n,
            None => open.push((list.tier, n)),
        }
        out.push(n.unwrap_or(0));
    }
    out
}

/// A paragraph style applied to `len` UTF-8 bytes (whole paragraphs, including the break).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct ParagraphRun {
    pub len: usize,
    pub style: ParagraphStyle,
}

/// Point text grows from its anchor (text-space origin = first baseline at the anchor);
/// paragraph (box) text wraps inside a rectangle; path text runs along a curve; area text
/// wraps inside a closed path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum TextShape {
    #[default]
    Point,
    /// Text-space pixels, before the layer transform.
    Box { x: f32, y: f32, width: f32, height: f32 },
    /// Type on a path: one line laid out like point text, then each glyph is placed on `path`
    /// (text-space pixels, before the layer transform) by arc length and turned to follow the
    /// curve. `start` is the arc-length offset (px) of the text origin along the path; `flip`
    /// puts the text on the other side of the path.
    Path {
        path: super::vector::Subpath,
        start: f32,
        /// Unwrapped arc-length end offset in text-space pixels, measured in the current
        /// travel direction (`flip` reverses that direction). It may exceed the path length
        /// on closed paths: for a 100 px loop, start 80 and end 120 cross the seam by 20 px.
        /// End equal to start is empty; start plus the path length permits one full lap.
        /// `None` preserves legacy unbounded clipping and alignment around the start anchor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<f32>,
        flip: bool,
        /// On a closed path, the lines after the first run along the half of the path opposite
        /// `start`, the other way round and with their tops toward the other side of the path,
        /// so they read upright where the first line would read upside down (#19136). Each line
        /// keeps its paragraph alignment around that opposite point. No effect on an open path, on
        /// vertical type or on a single line.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lower_half: bool,
    },
    /// Area type: paragraph text that wraps inside the closed subpaths of `path` (text-space
    /// pixels, before the layer transform), combined with their path operations and fill rule.
    /// Text that doesn't fit is hidden, as in a text box.
    Area { path: super::vector::Path },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Orientation {
    #[default]
    Horizontal,
    /// Vertical type (tategaki): columns top to bottom, advancing right to left.
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum AntiAlias {
    None,
    Sharp,
    Crisp,
    Strong,
    #[default]
    Smooth,
    /// Photoshop's "Windows" (platform grayscale) anti-aliasing; rendered like `Sharp`.
    Windows,
    /// Photoshop's "Windows LCD" (platform subpixel) anti-aliasing; rendered like `Sharp` (we
    /// never produce colour-fringed subpixel text in document pixels).
    WindowsLcd,
}

/// Warp text settings (Photoshop `warp` descriptor), applied to the glyph outlines by
/// `photocraft-text` (see its `warp` module) and round-tripped through PSD.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct TextWarp {
    /// `warpNone`, `warpArc`, `warpFlag`, …
    pub style: String,
    /// Bend in percent (-100..100).
    pub value: f32,
    pub horizontal_distortion: f32,
    pub vertical_distortion: f32,
    /// Horizontal (true) or vertical warp axis.
    pub horizontal: bool,
    /// A Cylinder's (`warpCylinder`) seven `warpValues` in text space: left, bottom, right, top, the
    /// top and bottom ellipses' depths and the wrap. Empty for every other style.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<f64>,
}

/// How Dynamic Text lays the type out: Block fits it to its box; Circle, Arch and Bow set it on
/// a full circle, an upper half circle and a lower half circle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum DynamicLayout {
    #[default]
    Block,
    Circle,
    Arch,
    Bow,
}

impl DynamicLayout {
    /// Whether the type runs along a circle (Circle, Arch, Bow) rather than filling a box.
    pub fn is_path(self) -> bool {
        self != Self::Block
    }
}

/// Where Circle, Arch and Bow type sits against its circle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum DynamicPosition {
    /// On top of the circle (the Circle and Arch default).
    #[default]
    Above,
    /// Centered on the circle.
    Centered,
    /// Below the circle (the Bow default).
    Below,
}

/// Dynamic Text settings of a type layer, as a PSD stores them in its type descriptor. The
/// spacings are the fractions the file holds (1 = 100 %), so they survive a save unchanged.
/// The text engine fits Block type to its text box or shape. Nothing lays Circle, Arch or Bow
/// type out yet: a layer keeps the pixels its file has until it is edited, and one the file has
/// no pixels for is drawn as ordinary type.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default)]
pub struct DynamicText {
    pub layout: DynamicLayout,
    /// Block word spacing; 1 is the font's own word space.
    pub word_spacing: f32,
    /// Block line spacing.
    pub line_spacing: f32,
    /// Circle, Arch and Bow: where the type sits against the circle.
    pub position: DynamicPosition,
    /// Circle, Arch and Bow: the type runs counterclockwise.
    pub reverse: bool,
}

impl Default for DynamicText {
    fn default() -> Self {
        Self::new(DynamicLayout::Block)
    }
}

impl DynamicText {
    pub const WORD_SPACING_MIN: f32 = 0.0;
    pub const WORD_SPACING_MAX: f32 = 3.0;
    pub const LINE_SPACING_MIN: f32 = 0.0;
    pub const LINE_SPACING_MAX: f32 = 2.0;

    /// `layout` with the settings a new conversion gets: 100 % word spacing, 25 % line spacing,
    /// clockwise, above the circle (below for Bow).
    pub fn new(layout: DynamicLayout) -> Self {
        let position = if layout == DynamicLayout::Bow { DynamicPosition::Below } else { DynamicPosition::Above };
        Self { layout, word_spacing: 1.0, line_spacing: 0.25, position, reverse: false }
    }

    /// These settings with only the ones `layout` uses: the spacings of Block, the position and
    /// direction of Circle, Arch and Bow (the others at their [`Self::new`] values), and the
    /// spacings in range (a non-finite one at its default).
    pub fn normalized(self) -> Self {
        let base = Self::new(self.layout);
        if self.layout.is_path() {
            return Self { position: self.position, reverse: self.reverse, ..base };
        }
        let clean = |v: f32, default: f32, min: f32, max: f32| if v.is_finite() { v.clamp(min, max) } else { default };
        Self {
            word_spacing: clean(self.word_spacing, base.word_spacing, Self::WORD_SPACING_MIN, Self::WORD_SPACING_MAX),
            line_spacing: clean(self.line_spacing, base.line_spacing, Self::LINE_SPACING_MIN, Self::LINE_SPACING_MAX),
            ..base
        }
    }
}

#[cfg(test)]
mod tests {
    /// Ensures `TextShape::Path` serializes backward-compatibly without an `"end"` field when `end` is `None`.
    #[test]
    fn path_end_is_backward_compatible() {
        let shape = super::TextShape::Path { path: Default::default(), start: 2.0, end: None, flip: false, lower_half: false };
        let value = serde_json::to_value(&shape).unwrap();
        assert!(value.get("Path").unwrap().get("end").is_none());
        assert_eq!(serde_json::from_value::<super::TextShape>(value).unwrap(), shape);
    }

    /// #19136: path text saved before `lower_half` existed opens with it off, and a layer that
    /// has it on keeps it through a save.
    #[test]
    fn path_lower_half_is_saved_only_when_on() {
        let off = super::TextShape::Path { path: Default::default(), start: 2.0, end: None, flip: false, lower_half: false };
        let value = serde_json::to_value(&off).unwrap();
        assert!(value.get("Path").unwrap().get("lower_half").is_none(), "older readers see the same data");
        assert_eq!(serde_json::from_value::<super::TextShape>(value).unwrap(), off);
        let on = super::TextShape::Path { path: Default::default(), start: 2.0, end: None, flip: false, lower_half: true };
        assert_eq!(serde_json::from_value::<super::TextShape>(serde_json::to_value(&on).unwrap()).unwrap(), on);
    }

    use super::*;
    use crate::TextLayer;

    fn run(len: usize, size: f32) -> TextRun {
        TextRun { len, style: CharStyle { size_pt: size, ..Default::default() } }
    }

    #[test]
    fn runs_are_normalized_to_the_text() {
        let base = TextLayer { text: "héllo".into(), size_pt: 9.0, ..Default::default() };
        // No runs: one run from the summary fields.
        let r = base.char_runs();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].len, r[0].style.size_pt), (6, 9.0));
        // Too short: last run stretched. Split inside 'é' snaps to the char boundary.
        let t = TextLayer { runs: vec![run(2, 10.0), run(1, 20.0)], ..base.clone() };
        let r = t.char_runs();
        assert_eq!(r.iter().map(|r| r.len).collect::<Vec<_>>(), vec![3, 3]);
        // Too long: truncated; empty runs dropped.
        let t = TextLayer { runs: vec![run(0, 1.0), run(100, 10.0), run(5, 20.0)], ..base.clone() };
        let r = t.char_runs();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].len, r[0].style.size_pt), (6, 10.0));
        // Empty text keeps the first run's style.
        let t = TextLayer { text: String::new(), runs: vec![run(0, 33.0)], ..base.clone() };
        assert_eq!(t.char_runs()[0].style.size_pt, 33.0);
        assert_eq!(t.paragraph_runs().len(), 1);
    }

    #[test]
    fn summary_follows_first_run() {
        let mut t = TextLayer {
            text: "ab".into(),
            runs: vec![TextRun { len: 2, style: CharStyle { font_family: "X".into(), size_pt: 7.0, ..Default::default() } }],
            ..Default::default()
        };
        t.sync_summary();
        assert_eq!((t.font_family.as_str(), t.size_pt), ("X", 7.0));
    }

    #[test]
    fn numbered_markers_follow_their_numbering() {
        let marker = |numbering, n| ListStyle::numbered(numbering, ".").marker_text(n);
        assert_eq!(marker(Numbering::Decimal, 12), "12.");
        assert_eq!([1, 26, 27, 52, 53].map(|n| marker(Numbering::LowerAlpha, n)), ["a.", "z.", "aa.", "az.", "ba."]);
        assert_eq!(marker(Numbering::UpperAlpha, 28), "AB.");
        assert_eq!([4, 9, 14, 1994].map(|n| marker(Numbering::LowerRoman, n)), ["iv.", "ix.", "xiv.", "mcmxciv."]);
        assert_eq!(marker(Numbering::UpperRoman, 3999), "MMMCMXCIX.");
        // No letter or Roman numeral for these: written in decimal.
        assert_eq!([marker(Numbering::LowerAlpha, 0), marker(Numbering::UpperRoman, 0), marker(Numbering::UpperRoman, 4000)], ["0.", "0.", "4000."]);
        assert_eq!(ListStyle::bullet("*").marker_text(3), "*");
    }

    /// Every paragraph opening a deeper tier than the one before: numbering stays linear in the
    /// paragraphs, about as fast as a list of one tier (a scan of the open tiers per item made it
    /// quadratic, tens of seconds here), and each item still starts its own list.
    #[test]
    fn numbering_ever_deeper_tiers_takes_one_pass() {
        let items = |tier: fn(u32) -> u32| -> Vec<ParagraphStyle> {
            (0..100_000u32)
                .map(|i| ParagraphStyle {
                    list: Some(ListStyle { tier: tier(i), start: 3, ..ListStyle::numbered(Numbering::Decimal, ".") }),
                    ..Default::default()
                })
                .collect()
        };
        let (deep, flat) = (items(|i| i), items(|_| 0));
        let timed = |styles: &[ParagraphStyle]| {
            let at = std::time::Instant::now();
            let numbers = list_numbers(&styles.iter().collect::<Vec<_>>());
            (numbers, at.elapsed())
        };
        let (flat_numbers, flat_time) = timed(&flat);
        let (deep_numbers, deep_time) = timed(&deep);
        assert_eq!(flat_numbers.last(), Some(&100_002));
        assert!(deep_numbers.iter().all(|&n| n == 3));
        assert!(deep_time < flat_time * 20 + std::time::Duration::from_secs(2), "{deep_time:?} for deep tiers, {flat_time:?} for one tier");
        // Back at a tier left open: it counts on.
        let back = [&deep[0], &deep[1], &deep[2], &deep[0]];
        assert_eq!(list_numbers(&back), [3, 3, 3, 4]);
    }

    #[test]
    fn styles_serialize() {
        let s = CharStyle { features: vec![FontFeature { tag: "ss01".into(), value: 1 }], ..Default::default() };
        let v = serde_json::to_value(&s).unwrap();
        let back: CharStyle = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
        // Missing keys take defaults.
        let p: ParagraphStyle = serde_json::from_str(r#"{"align":"Center"}"#).unwrap();
        assert_eq!((p.align, p.auto_leading), (TextAlign::Center, 1.2));
    }
}
