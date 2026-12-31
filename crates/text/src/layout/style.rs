use super::paragraphs::quote;
use super::{
    Caps, CharStyle, ClusterInfo, Cow, FontBaseline, FontDb, FontFamily, FontFeatures, FontStyle, FontVariations, FontWeight, Kerning, PlacedGlyph, RunBrush,
    StyleProperty, Tag,
};

/// Photoshop synthesizes small caps for faces without an OpenType `smcp` table. Keep the same
/// readable hierarchy for every font instead of silently rendering lowercase text unchanged.
pub(super) const SYNTHETIC_SMALL_CAPS_SCALE: f32 = 0.7;

/// Photoshop's default superscript / subscript size and position (Type preferences, stored in a
/// PSD's text resources as `SuperscriptSize` .583, `SuperscriptPosition` .333 and their
/// `Subscript` twins): the run is drawn at 58.3% of its size and moved by 33.3% of its size.
pub(super) const SCRIPT_SIZE: f32 = 0.583;

const SCRIPT_POSITION: f32 = 0.333;

pub(super) fn script_shift(baseline: FontBaseline, size_pt: f32) -> f32 {
    match baseline {
        FontBaseline::Normal => 0.0,
        FontBaseline::Superscript => SCRIPT_POSITION * size_pt,
        FontBaseline::Subscript => -SCRIPT_POSITION * size_pt,
    }
}

/// The style a run is drawn with: superscript and subscript shrink it and shift its baseline.
pub(super) fn drawn_style(s: &mut CharStyle) {
    if s.baseline != FontBaseline::Normal {
        s.baseline_shift_pt += script_shift(s.baseline, s.size_pt);
        s.size_pt *= SCRIPT_SIZE;
    }
}

/// The rendering path for a `SmallCaps` character style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SmallCapsMode {
    None,
    OpenType,
    Synthetic,
}

/// Whether the style's selected face has an `smcp` feature (a font load and GSUB parse).
pub(super) fn probe_smcp(fonts: &mut FontDb, style: &CharStyle) -> bool {
    #[cfg(test)]
    SMCP_PROBES.with(|c| c.set(c.get() + 1));
    fonts.selected_face_has_feature(&style.font_family, style.weight, style.italic, Tag::new(b"smcp"))
}

#[cfg(test)]
thread_local! {
    pub(super) static SMCP_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn small_caps_mode(caps: Caps, face_has_smcp: bool) -> SmallCapsMode {
    match caps {
        Caps::SmallCaps if face_has_smcp => SmallCapsMode::OpenType,
        Caps::SmallCaps => SmallCapsMode::Synthetic,
        _ => SmallCapsMode::None,
    }
}

/// A style's horizontal scale; a negative or non-finite value (unset) is 100 %, while an explicit
/// 0 % is kept so the glyphs vanish instead of drawing at full width (#17962).
pub(crate) fn effective_horizontal_scale(st: &CharStyle) -> f32 {
    if st.horizontal_scale.is_finite() && st.horizontal_scale >= 0.0 { st.horizontal_scale } else { 1.0 }
}

/// OpenType feature settings of a character style (CSS `font-feature-settings` items).
pub(super) fn feature_list(st: &CharStyle, small_caps: SmallCapsMode) -> Vec<String> {
    let mut feats: Vec<String> = Vec::new();
    // Optical and manual kerning replace the font's kerning table; a character with a manual
    // kern is manually kerned whatever its mode (as in Photoshop).
    if st.kerning != Kerning::Metrics || st.kern != 0.0 {
        feats.push("\"kern\" 0".into());
    }
    if !st.ligatures {
        feats.push("\"liga\" 0".into());
        feats.push("\"clig\" 0".into());
    }
    if st.discretionary_ligatures {
        feats.push("\"dlig\" 1".into());
    }
    if small_caps == SmallCapsMode::OpenType {
        feats.push("\"smcp\" 1".into());
    }
    // `calt` 1 is the shaper's default. Sent, it would split the shaping run from a neighbour without the entry, and a
    // contextual form across the two would be lost (#32338). A higher value can pick another alternate, so it is sent.
    let calt_default = st.features.iter().filter(|f| f.tag == "calt").all(|f| f.value == 1);
    for f in st.features.iter().filter(|f| !(calt_default && f.tag == "calt")) {
        if f.tag.len() == 4 && f.tag.is_ascii() {
            feats.push(format!("\"{}\" {}", f.tag, f.value));
        }
    }
    feats
}

/// The OpenType feature that sets CJK characters on their proportional widths.
pub(super) const PALT: &str = "\"palt\" 1";

/// Whether horizontal type in this style takes the font's proportional CJK widths (`palt`).
/// Photoshop's Metrics kerning does: Photoshop 2026 closes up 月, 日, kana and full-width
/// punctuation (、。！？) of a Japanese OpenType face by exactly their `palt` values, while "0"
/// (manual) leaves them on full-width cells. Vertical type would take `vpal`, which is not done
/// yet. A character with a manual kern is manually kerned whatever its mode, as for `kern`; an
/// explicit `palt` setting in the style's features wins.
pub(super) fn proportional_metrics(st: &CharStyle) -> bool {
    st.kerning == Kerning::Metrics && st.kern == 0.0 && !st.features.iter().any(|f| f.tag == "palt")
}

/// The font variations for a run: the explicit axis values, plus `opsz` at the type size when the
/// style doesn't set it (as CSS `font-optical-sizing: auto`). A font without an `opsz` axis
/// ignores it.
pub(super) fn variation_list(st: &CharStyle) -> Vec<String> {
    let mut vars: Vec<String> =
        st.variations.iter().filter(|v| v.axis.len() == 4 && v.axis.is_ascii() && v.value.is_finite()).map(|v| format!("\"{}\" {}", v.axis, v.value)).collect();
    if st.size_pt.is_finite() && !st.variations.iter().any(|v| v.axis == "opsz") {
        vars.push(format!("\"opsz\" {}", st.size_pt.max(0.01)));
    }
    vars
}

/// What faux bold adds to every character's advance, in ems: Photoshop widens each glyph (space
/// and paragraph return included) by the same amount, whatever its shape, as tracking would. Its
/// record of `photoshop/text/faux-bold-italic-runs.psd` (Arial, 20 px) has each glyph of the
/// faux-bold run exactly 55/2048 em wider than plain, and each glyph of the faux bold and italic
/// run 59/2048 em; faux italic alone adds nothing. A justified Arial paragraph at 51.67 px and 98%
/// measures the same 55/2048 em once its horizontal scale is applied, as it is to the advance.
pub(super) const FAUX_BOLD_EM: f32 = 55.0 / 2048.0;

/// [`FAUX_BOLD_EM`] of a style, with faux italic's addition; 0 without faux bold.
pub(super) fn faux_bold_spacing_em(st: &CharStyle) -> f32 {
    match (st.faux_bold, st.faux_italic) {
        (false, _) => 0.0,
        (true, false) => FAUX_BOLD_EM,
        (true, true) => 59.0 / 2048.0,
    }
}

/// The letter spacing (px, before horizontal scale) after each character of `st` at `px`: its
/// tracking, plus faux bold's widening. In vertical type this is what a letter turned along the
/// column takes, as in a row: Photoshop 2026 sets 21 turned Arial "H" at 100 px 1501 px long plain
/// and 1557 px with faux bold, 55/2048 em more each (#34650). Upright characters keep their cell
/// ([`upright_letter_spacing`]).
pub(super) fn letter_spacing(st: &CharStyle, px: f32) -> f32 {
    upright_letter_spacing(st, px) + faux_bold_spacing_em(st) * px
}

/// The letter spacing (px, before horizontal scale) after each upright character of vertical type:
/// tracking alone. Faux bold doesn't widen an upright cell (Photoshop 2026: 21 upright "H" at
/// 100 px measure 2072 px plain and 2074 px with faux bold).
pub(super) fn upright_letter_spacing(st: &CharStyle, px: f32) -> f32 {
    st.tracking / 1000.0 * px
}

pub(super) fn style_props(st: &CharStyle, k: f32, fallback: &[String], idx: u32, small_caps: SmallCapsMode) -> Vec<StyleProperty<'static, RunBrush>> {
    let px = (st.size_pt * k).max(0.001);
    let mut fam: Vec<String> = Vec::new();
    if !st.font_family.is_empty() {
        fam.push(quote(&st.font_family));
    }
    // Serif runs fall back to a Mincho face for Japanese (craft-fonts), others to a Gothic one.
    if crate::craft_fonts::is_serif_family(&st.font_family) {
        fam.extend(crate::craft_fonts::mincho_first(fallback).iter().map(|f| quote(f)));
    } else {
        fam.extend(fallback.iter().map(|f| quote(f)));
    }
    fam.push("sans-serif".into());
    let feats = feature_list(st, small_caps);
    let vars = variation_list(st);
    vec![
        StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(fam.join(", ")))),
        StyleProperty::FontSize(px),
        StyleProperty::FontWeight(FontWeight::new(st.weight.clamp(1, 1000) as f32)),
        StyleProperty::FontStyle(if st.italic { FontStyle::Italic } else { FontStyle::Normal }),
        StyleProperty::FontFeatures(FontFeatures::Source(Cow::Owned(feats.join(", ")))),
        StyleProperty::FontVariations(FontVariations::Source(Cow::Owned(vars.join(", ")))),
        StyleProperty::LetterSpacing(letter_spacing(st, px)),
        StyleProperty::Underline(st.underline),
        StyleProperty::Strikethrough(st.strikethrough),
        StyleProperty::Brush(RunBrush(idx, 0)),
        StyleProperty::Locale(st.language.as_deref().and_then(|l| parley::fontique::Language::parse(l).ok())),
    ]
}

/// Closing CJK punctuation: its full-width cell has blank space after the mark.
fn is_closing(c: char) -> bool {
    matches!(c, '、' | '。' | '，' | '．' | '」' | '』' | '）' | '〕' | '】' | '〉' | '》' | '〙' | '〗' | '］' | '｝')
}

/// Opening CJK brackets: blank space before the mark.
fn is_opening(c: char) -> bool {
    matches!(c, '「' | '『' | '（' | '〔' | '【' | '〈' | '《' | '〘' | '〖' | '［' | '｛')
}

/// Basic Japanese punctuation squeeze (JIS X 4051 style) for one line in line space: between a
/// closing mark and a following opening or closing mark, the closing mark's trailing half-em
/// blank is removed; between two opening brackets, the second one's leading half-em. Clusters and
/// glyphs from the squeezed point on move back. With `whole_pixel` (fractional widths off, #5608:
/// one document pixel in text-space pixels) each cut is a whole number of document pixels, so the
/// squeezed characters keep whole-pixel spacing. `tsume` has what tsume took off each cluster's advance (empty:
/// nothing anywhere); as in the reference application, the marks close up by as much as without it. Returns the total
/// length removed.
///
/// Only a pair of characters that both kern by the font's metrics closes up (`metrics` says it of
/// the character starting at a byte of `text`, see [`squeezes`]): Photoshop 2026 sets 11 pairs of
/// 、 and 「 in a Yu Gothic column at 100 px 2190 px long with kerning "0" and with optical kerning,
/// and 1090 px with metrics kerning (#34650).
pub(crate) fn squeeze_punctuation(
    text: &str,
    clusters: &mut [ClusterInfo],
    glyphs: &mut [PlacedGlyph],
    whole_pixel: Option<f32>,
    tsume: &[f32],
    metrics: impl Fn(usize) -> bool,
) -> f32 {
    let first = |c: &ClusterInfo| text.get(c.range.clone()).and_then(|s| s.chars().next());
    let last = |c: &ClusterInfo| text.get(c.range.clone()).and_then(|s| s.chars().next_back());
    let half = |i: usize, c: &ClusterInfo| (c.advance + tsume.get(i).copied().unwrap_or(0.0)) * 0.5;
    // Shift to apply from each cluster on.
    let mut shifts = vec![0.0f32; clusters.len()];
    let mut total = 0.0f32;
    for i in 1..clusters.len() {
        let (Some(prev), Some(cur)) = (clusters.get(i - 1), clusters.get(i)) else { continue };
        if prev.rtl || cur.rtl {
            continue;
        }
        let (Some(a), Some(b)) = (last(prev), first(cur)) else { continue };
        let cut = if !metrics(prev.range.start) || !metrics(cur.range.start) {
            0.0
        } else if is_closing(a) && (is_opening(b) || is_closing(b)) {
            half(i - 1, prev)
        } else if is_opening(a) && is_opening(b) {
            half(i, cur)
        } else {
            0.0
        };
        let cut = whole_pixel.map_or(cut, |px| (cut / px).round() * px);
        if cut.is_finite() && cut > 0.0 {
            total += cut;
        }
        if let Some(s) = shifts.get_mut(i) {
            *s = total;
        }
    }
    if total <= 0.0 {
        return 0.0;
    }
    let starts: Vec<f32> = clusters.iter().map(|c| c.x).collect();
    for (c, s) in clusters.iter_mut().zip(&shifts) {
        c.x -= s;
    }
    for g in glyphs.iter_mut() {
        let i = starts.iter().rposition(|&s| s <= g.x + 1e-3).unwrap_or(0);
        g.x -= shifts.get(i).copied().unwrap_or(0.0);
    }
    total
}

/// Whether a character in `st` closes up with the punctuation squeeze: it kerns by the font's
/// metrics. A character with a manual kern is manually kerned whatever its mode, as for `kern`.
pub(crate) fn squeezes(st: &CharStyle) -> bool {
    st.kerning == Kerning::Metrics && st.kern == 0.0
}

/// Whether to embolden a face synthetically. Font matching (fontique) asks for it whenever the
/// requested weight is above the face's, so Regular (400) from a family with only W3 (300) and W6
/// (600), like Hiragino Mincho ProN, came out as a smeared bold W3. Like Photoshop and CSS, only
/// a bold request (≥ 600) on a face that isn't bold (≤ 500) is emboldened; anything else uses the
/// nearest face as it is (Faux Bold stays a separate, explicit style).
pub(crate) fn synthetic_bold(matcher_says: bool, requested: u16, face_weight: f32) -> bool {
    matcher_says && requested >= 600 && face_weight <= 500.0
}

/// How far the first baseline of box text lies below the box's top: the greatest [`first_line_height`]
/// of the line's runs.
pub(super) fn first_ascent(line: &parley::Line<'_, RunBrush>) -> Option<f32> {
    let mut best: Option<f32> = None;
    for run in line.runs() {
        let fd = run.font();
        let Ok(font) = skrifa::FontRef::from_index(fd.data.as_ref(), fd.index) else {
            continue;
        };
        let coords: Vec<skrifa::instance::NormalizedCoord> = run.normalized_coords().iter().map(|&c| skrifa::instance::NormalizedCoord::from_bits(c)).collect();
        let h = first_line_height(&font, &coords, run.font_size());
        best = Some(best.map_or(h, |b: f32| b.max(h)));
    }
    best
}

/// What a font of `size` px takes up above the first baseline of box text: the height of its 'd'.
/// Measured on the reference application (#27108): a font without a 'd' takes half its em plus half
/// the capital height it states (an em box centred on the capitals), or 0.88 em when it states none.
/// Its other metrics and its glyphs don't count.
fn first_line_height(font: &skrifa::FontRef<'_>, coords: &[skrifa::instance::NormalizedCoord], size: f32) -> f32 {
    use skrifa::MetadataProvider;
    d_height(font, coords, size).unwrap_or_else(|| {
        let m = font.metrics(skrifa::instance::Size::new(size), skrifa::instance::LocationRef::new(coords));
        m.cap_height.filter(|cap| *cap > 0.0).map_or(size * 0.88, |cap| (size + cap) / 2.0)
    })
}

/// The height of the ascenders ('d') of a font at `size` px.
pub(super) fn ascender_height(font: &skrifa::FontRef<'_>, coords: &[skrifa::instance::NormalizedCoord], size: f32) -> f32 {
    use skrifa::MetadataProvider;
    d_height(font, coords, size).unwrap_or_else(|| {
        let m = font.metrics(skrifa::instance::Size::new(size), skrifa::instance::LocationRef::new(coords));
        m.cap_height.unwrap_or(m.ascent * 0.75)
    })
}

/// The height of a font's 'd' at `size` px; `None` when it has none.
fn d_height(font: &skrifa::FontRef<'_>, coords: &[skrifa::instance::NormalizedCoord], size: f32) -> Option<f32> {
    use skrifa::MetadataProvider;
    let glyph = font.charmap().map('d')?;
    let bounds = font.glyph_metrics(skrifa::instance::Size::new(size), skrifa::instance::LocationRef::new(coords)).bounds(glyph)?;
    Some(bounds.y_max)
}

/// Hangul (syllables and jamo).
fn is_hangul(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7AF}' | '\u{D7B0}'..='\u{D7FF}')
}

/// The byte ranges of `text` made of Hangul, each as long as it runs.
pub(crate) fn hangul_runs(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, c) in text.char_indices().filter(|&(_, c)| is_hangul(c)) {
        match runs.last_mut() {
            Some(r) if r.end == i => r.end = i + c.len_utf8(),
            _ => runs.push(i..i + c.len_utf8()),
        }
    }
    runs
}
