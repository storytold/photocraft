//! Per-paragraph preparation of a text layer's layout: the paragraph's shaped text (prefix, case
//! mapping, tabs), the parley shaping pass over it, and its line breaking.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;

use parley::{Alignment, AlignmentOptions, FontFeatures, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use photocraft_doc::text::{CharStyle, ParagraphStyle, TextAlign, TextDirection};

use super::area::{LineMetrics, MAX_AREA_PASSES, area_metrics, break_area};
use super::compose::break_every_line;
use super::paragraphs::{TabWidth, strip_break, tab_widths};
use super::style::{
    PALT, SYNTHETIC_SMALL_CAPS_SCALE, SmallCapsMode, drawn_style, effective_horizontal_scale, feature_list, hangul_runs, probe_smcp, proportional_metrics,
    small_caps_mode, style_props,
};
use super::vertical::vertical_class;
use super::{Env, FORCED_LINE_BREAK, Flow, LRM, RLM, RunBrush, Slot, VClass};
use crate::fonts::FontDb;
use crate::layout::DEFAULT_TAB_STOP_PT;

/// The space between a list marker and the paragraph's text (a figure space, about an en wide).
/// No break is allowed after it (see `Para::shape`), which would leave the marker alone on its line.
const LIST_MARKER_GAP: char = '\u{2007}';

/// The character styles of `runs`, with families resolved (PostScript names from PSDs, unknown
/// families) and drawn the way they are laid out.
pub(super) fn resolve_run_styles(fonts: &mut FontDb, runs: &[photocraft_doc::text::TextRun]) -> Vec<CharStyle> {
    runs.iter()
        .map(|r| {
            let mut s = r.style.clone();
            adopt_postscript_face(fonts, &mut s);
            // Drawn with a fallback for now; a host that serves this family fetches it (`served`).
            if !fonts.has_family(&s.font_family) {
                crate::served::request(&s.font_family);
            }
            fonts.select_named_face(&mut s);
            drawn_style(&mut s);
            s
        })
        .collect()
}

/// A style naming a PostScript face the family doesn't carry takes the family the face resolves to.
pub(crate) fn adopt_postscript_face(fonts: &mut FontDb, s: &mut CharStyle) {
    let Some(ps) = s.postscript_name.clone() else {
        return;
    };
    if fonts.faces(&s.font_family).iter().any(|f| f.postscript_name.as_deref() == Some(&ps)) {
        return;
    }
    let f = fonts.resolve_postscript(&ps);
    // An exact face match wins; a guessed family only fills a missing family.
    if f.exact || (!fonts.has_family(&s.font_family) && fonts.has_family(&f.family)) {
        s.font_family = f.family;
        s.weight = f.weight;
        s.italic = f.italic;
    }
}

/// Start offset of each item, given the items' lengths.
pub(super) fn running_starts(lens: impl Iterator<Item = usize>) -> Vec<usize> {
    lens.scan(0, |a, len| {
        let s = *a;
        *a += len;
        Some(s)
    })
    .collect()
}

/// How each style sets small caps. Fixed for the whole layout, and the font probe only matters for
/// styles that use small caps. A real `smcp` substitution must receive lowercase source text; only
/// the fallback path uppercases it and scales it down.
pub(super) fn small_caps_modes(fonts: &mut FontDb, styles: &[CharStyle]) -> Vec<SmallCapsMode> {
    styles
        .iter()
        .map(|style| match style.caps {
            photocraft_doc::text::Caps::SmallCaps => small_caps_mode(style.caps, probe_smcp(fonts, style)),
            _ => SmallCapsMode::None,
        })
        .collect()
}

/// The text handed to the shaper for one paragraph.
struct ParaText {
    ptext: String,
    /// Ranges in `ptext` for lowercase characters rendered as synthetic small caps. They have the
    /// same UTF-8 length as their uppercase form, so the layer's byte-based run and caret offsets
    /// remain unchanged.
    synthetic_small_caps: Vec<(Range<usize>, f32)>,
    /// Offsets in `ptext` of the spaces standing in for tabs.
    tabs: Vec<usize>,
    /// Where a digit style drew a digit with another UTF-8 length.
    remap: Remap,
}

/// Where `ptext` and the paragraph content stop lining up byte for byte: after each digit drawn in
/// a script whose digits have another UTF-8 length, the pair (content offset, `ptext` offset)
/// just past it, both ascending.
#[derive(Default)]
struct Remap(Vec<(usize, usize)>);

impl Remap {
    /// The `ptext` offset of content offset `c`.
    fn to_ptext(&self, c: usize, prefix: usize) -> usize {
        match self.0.partition_point(|&(sc, _)| sc <= c).checked_sub(1) {
            Some(i) => self.0[i].1 + (c - self.0[i].0),
            None => prefix + c,
        }
    }

    /// The content offset of `ptext` offset `o`, a character boundary.
    fn to_content(&self, o: usize, prefix: usize) -> usize {
        match self.0.partition_point(|&(_, po)| po <= o).checked_sub(1) {
            Some(i) => self.0[i].0 + (o - self.0[i].1),
            None => o.saturating_sub(prefix),
        }
    }
}

/// The shaped text of the paragraph at `range` (`content_end` excludes its break), led by `prefix`.
fn paragraph_text(env: &Env<'_>, prefix: &str, range: &Range<usize>, content_end: usize) -> ParaText {
    let content = &env.text[range.start..content_end];
    let mut ptext = String::with_capacity(prefix.len() + content.len());
    ptext.push_str(prefix);
    let mut synthetic_small_caps = Vec::new();
    let mut tabs = Vec::new();
    let mut remap = Remap::default();
    let mut ctx = crate::digits::Context::default();
    for (i, ch) in content.char_indices() {
        // A forced line break ends the line but not the paragraph. The line breaker knows
        // it as a newline, which has the same length, so text offsets don't move.
        if ch == FORCED_LINE_BREAK {
            ptext.push('\n');
            continue;
        }
        // Imported PSD text can contain literal tab controls. Font shaping may
        // render those as .notdef boxes; a space preserves the one-byte source
        // and style/caret offsets while supplying a real whitespace advance. The space
        // is widened to its tab stop after line breaking (`tab_px`).
        if ch == '\t' {
            tabs.push(ptext.len());
            ptext.push(' ');
            continue;
        }
        let si = env.style_at(range.start + i);
        let drawn = crate::digits::styled(ch, env.styles[si].digits, ctx);
        ctx.see(ch);
        if drawn != ch {
            ptext.push(drawn);
            if drawn.len_utf8() != ch.len_utf8() {
                remap.0.push((i + ch.len_utf8(), ptext.len()));
            }
            continue;
        }
        let synthetic = env.small_caps[si] == SmallCapsMode::Synthetic;
        push_cased(&mut ptext, &mut synthetic_small_caps, ch, &env.styles[si], synthetic, env.k);
    }
    ParaText { ptext, synthetic_small_caps, tabs, remap }
}

/// Whether a style in text `range` draws digits other than as typed.
fn restyles_digits(env: &Env<'_>, range: &Range<usize>) -> bool {
    let (si0, si_end) = (env.style_at(range.start), env.run_starts.partition_point(|&rs| rs < range.end).max(env.style_at(range.start) + 1));
    env.styles.get(si0..si_end.min(env.styles.len())).is_some_and(|s| s.iter().any(|st| st.digits != photocraft_doc::text::Digits::AsTyped))
}

/// Appends `ch` as its style sets it: uppercased for all caps and synthetic small caps (when the
/// uppercase form has the same length, so offsets don't move), recording small-cap pieces.
fn push_cased(ptext: &mut String, small_caps: &mut Vec<(Range<usize>, f32)>, ch: char, style: &CharStyle, synthetic: bool, k: f32) {
    let caps = style.caps;
    if caps == photocraft_doc::text::Caps::AllCaps || synthetic {
        let up: String = ch.to_uppercase().collect();
        if up.len() == ch.len_utf8() {
            ptext.push_str(&up);
            if caps == photocraft_doc::text::Caps::SmallCaps && ch.is_lowercase() {
                let end = ptext.len();
                small_caps.push((end - up.len()..end, style.size_pt * k * SYNTHETIC_SMALL_CAPS_SCALE));
            }
            return;
        }
    }
    ptext.push(ch);
}

/// Metrics kerning's proportional CJK widths (`palt`) for a horizontal run piece starting at
/// `start` (see [`proportional_metrics`]).
fn push_proportional(b: &mut parley::RangedBuilder<'_, RunBrush>, mut feats: Vec<String>, start: usize, piece: &str) {
    feats.push(PALT.into());
    b.push(StyleProperty::FontFeatures(FontFeatures::Source(Cow::Owned(feats.join(", ")))), start..start + piece.len());
}

/// One run piece of vertical type, whose upright stretches get the vertical alternates and their
/// class in the brush.
struct VerticalPiece<'a> {
    style: &'a CharStyle,
    run: usize,
    small_caps: SmallCapsMode,
    /// Offset of the piece in the paragraph text.
    start: usize,
}

impl VerticalPiece<'_> {
    fn push_upright(&self, b: &mut parley::RangedBuilder<'_, RunBrush>, from: usize, to: usize, cls: VClass) {
        if cls == VClass::Rotate || from >= to {
            return;
        }
        let mut feats = feature_list(self.style, self.small_caps);
        feats.push("\"vert\" 1".into());
        let r = (self.start + from)..(self.start + to);
        b.push(StyleProperty::FontFeatures(FontFeatures::Source(Cow::Owned(feats.join(", ")))), r.clone());
        b.push(StyleProperty::Brush(RunBrush(self.run as u32, cls as u8)), r);
    }

    /// Splits `piece` into stretches of one vertical class and styles each.
    fn push_all(&self, b: &mut parley::RangedBuilder<'_, RunBrush>, piece: &str) {
        let mut seg: Option<(usize, VClass)> = None;
        for (i, ch) in piece.char_indices() {
            let cls = match vertical_class(ch) {
                VClass::Rotate if !self.style.rotate_roman && upright_roman(ch) => VClass::Upright,
                cls => cls,
            };
            match seg {
                Some((_, c)) if c == cls => {}
                Some((from, c)) => {
                    self.push_upright(b, from, i, c);
                    seg = Some((i, cls));
                }
                None => seg = Some((i, cls)),
            }
        }
        if let Some((from, c)) = seg {
            self.push_upright(b, from, piece.len(), c);
        }
    }
}

/// Line breaks before an ideographic space (U+3000), see [`ideographic_space_break`].
static IDEOGRAPHIC_SPACE_BREAKS: &parley::LineBreakOverrideFn = &(ideographic_space_break as fn(parley::LineBreakContext) -> Option<bool>);

/// An ideographic space is set as a full-width character, not as a word space: a line may end
/// before it, so at a wrap it starts the next line or column and the character before it stays
/// where it was, as the reference application sets it (#11111). Unicode's rules forbid that break
/// (LB21), which carried the character before the spaces along with them. A line still never ends
/// on an opening mark, on a character made to stop a break after it, or on our direction mark.
fn ideographic_space_break(cx: parley::LineBreakContext) -> Option<bool> {
    let keeps = is_opening_punctuation(cx.before) || is_no_break_glue(cx.before) || cx.before.is_control() || matches!(cx.before, '\u{200E}' | '\u{200F}');
    (cx.after == '\u{3000}' && !keeps).then_some(true)
}

/// Opening punctuation by Unicode's line-break class OP: no line may end on it. Wider than
/// `is_opening`, which lists only the brackets that get mojikumi spacing.
pub(super) fn is_opening_punctuation(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '\u{A1}'
            | '\u{BF}'
            | '\u{F3A}'
            | '\u{F3C}'
            | '\u{169B}'
            | '\u{201A}'
            | '\u{201E}'
            | '\u{2045}'
            | '\u{207D}'
            | '\u{208D}'
            | '\u{2308}'
            | '\u{230A}'
            | '\u{2329}'
            | '\u{2768}'
            | '\u{276A}'
            | '\u{276C}'
            | '\u{276E}'
            | '\u{2770}'
            | '\u{2772}'
            | '\u{2774}'
            | '\u{27C5}'
            | '\u{27E6}'
            | '\u{27E8}'
            | '\u{27EA}'
            | '\u{27EC}'
            | '\u{27EE}'
            | '\u{2983}'
            | '\u{2985}'
            | '\u{2987}'
            | '\u{2989}'
            | '\u{298B}'
            | '\u{298D}'
            | '\u{298F}'
            | '\u{2991}'
            | '\u{2993}'
            | '\u{2995}'
            | '\u{2997}'
            | '\u{29D8}'
            | '\u{29DA}'
            | '\u{29FC}'
            | '\u{2E18}'
            | '\u{2E22}'
            | '\u{2E24}'
            | '\u{2E26}'
            | '\u{2E28}'
            | '\u{2E42}'
            | '\u{2E55}'
            | '\u{2E57}'
            | '\u{2E59}'
            | '\u{2E5B}'
            | '\u{3008}'
            | '\u{300A}'
            | '\u{300C}'
            | '\u{300E}'
            | '\u{3010}'
            | '\u{3014}'
            | '\u{3016}'
            | '\u{3018}'
            | '\u{301A}'
            | '\u{301D}'
            | '\u{FD3F}'
            | '\u{FE17}'
            | '\u{FE35}'
            | '\u{FE37}'
            | '\u{FE39}'
            | '\u{FE3B}'
            | '\u{FE3D}'
            | '\u{FE3F}'
            | '\u{FE41}'
            | '\u{FE43}'
            | '\u{FE47}'
            | '\u{FE59}'
            | '\u{FE5B}'
            | '\u{FE5D}'
            | '\u{FF08}'
            | '\u{FF3B}'
            | '\u{FF5B}'
            | '\u{FF5F}'
            | '\u{FF62}'
    )
}

/// Characters whose purpose is to stop a break after them: the word joiner and zero-width
/// no-break space (class WJ), the zero-width joiner (ZWJ), and the no-break spaces and hyphen (GL).
pub(super) fn is_no_break_glue(c: char) -> bool {
    matches!(c, '\u{A0}' | '\u{F08}' | '\u{F0C}' | '\u{F12}' | '\u{180E}' | '\u{200D}' | '\u{2007}' | '\u{2011}' | '\u{202F}' | '\u{2060}' | '\u{FEFF}')
}

/// What line placement needs of one paragraph: its text, styles, indents and the extents its lines
/// break at.
pub(super) struct Para<'a> {
    pub(super) env: &'a Env<'a>,
    pub(super) index: usize,
    pub(super) ps: ParagraphStyle,
    pub(super) start: usize,
    pub(super) content_end: usize,
    /// The direction mark leading the paragraph text, if any.
    pub(super) prefix: &'static str,
    /// The list marker after it (#6725), with its gap; empty when the paragraph is no list item.
    /// It is drawn, but it is not part of the layer's text: no caret stops in it.
    marker: String,
    ptext: String,
    synthetic_small_caps: Vec<(Range<usize>, f32)>,
    /// Offsets in the paragraph text of the spaces standing in for tabs.
    pub(super) tabs: Vec<usize>,
    remap: Remap,
    /// Runs intersecting the paragraph: `si0..si_end`.
    si0: usize,
    si_end: usize,
    roman: Vec<(Range<usize>, f32, f32, usize)>,
    fallback: Vec<String>,
    pub(super) indent_start: f32,
    indent_end: f32,
    pub(super) first_indent: f32,
    /// Box extent along the lines: where they start.
    pub(super) line_origin: f32,
    /// Box extent along the lines, less the indents; `None` for point text.
    pub(super) avail: Option<f32>,
    pub(super) break_scale: f32,
    pub(super) tab_px: f32,
    /// Line-breaking passes left for this paragraph's area type (see `break_area`).
    area_budget: Cell<usize>,
}

impl<'a> Para<'a> {
    pub(super) fn new(env: &'a Env<'a>, fonts: &FontDb, index: usize, range: Range<usize>, ps: ParagraphStyle, marker: &str) -> Self {
        let k = env.k;
        let content_end = strip_break(env.text, &range);
        // A marker loaded from a document is not checked: line breaks and other control
        // characters would break the line or be shaped as glyphs, so they are left out.
        let marker: String = marker.chars().filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')).collect();
        let marker = if marker.is_empty() { String::new() } else { format!("{marker}{LIST_MARKER_GAP}") };
        let prefix = match ps.direction {
            // A marker of letters ("a)") would set the paragraph's direction: the text sets it.
            TextDirection::Auto if !marker.is_empty() => {
                if crate::digits::starts_rtl(&env.text[range.start..content_end]) {
                    RLM
                } else {
                    LRM
                }
            }
            // Drawn Indic digits would count as the first left-to-right letter: keep the typed
            // text's direction.
            TextDirection::Auto if restyles_digits(env, &range) && crate::digits::starts_rtl(&env.text[range.start..content_end]) => RLM,
            TextDirection::Auto => "",
            TextDirection::Ltr => LRM,
            TextDirection::Rtl => RLM,
        };
        let ParaText { ptext, synthetic_small_caps, tabs, remap } = paragraph_text(env, &format!("{prefix}{marker}"), &range, content_end);
        // Scripts the loaded fonts may lack (Arabic, Japanese, …): a host serving a font for them
        // fetches it (`served`); it joins the fallback stack once it arrives.
        crate::served::request_for_text(&ptext);
        let fallback = fonts.fallback_stack().map(str::to_string).collect();
        let si0 = env.style_at(range.start);
        let si_end = env.run_starts.partition_point(|&rs| rs < content_end).max(si0 + 1).min(env.styles.len());
        let indent_start = ps.start_indent_pt * k;
        let indent_end = ps.end_indent_pt * k;
        let first_indent = ps.first_line_indent_pt * k;
        // Box extent along the lines: width, or height for vertical type (columns).
        let (box_x, box_y, box_w, box_h) = env.box_rect;
        let (line_origin, line_len) = if env.vertical { (box_y, box_h) } else { (box_x, box_w) };
        let avail = if env.is_box { Some((line_len - indent_start - indent_end).max(1.0)) } else { None };
        let mut para = Self {
            env,
            index,
            ps,
            start: range.start,
            content_end,
            prefix,
            marker,
            ptext,
            synthetic_small_caps,
            tabs,
            remap,
            si0,
            si_end,
            roman: Vec::new(),
            fallback,
            indent_start,
            indent_end,
            first_indent,
            line_origin,
            avail,
            break_scale: 1.0,
            tab_px: DEFAULT_TAB_STOP_PT * k,
            area_budget: Cell::new(MAX_AREA_PASSES),
        };
        para.break_scale = para.horizontal_break_scale();
        para.roman = para.roman_ranges();
        para
    }

    fn roman_ranges(&self) -> Vec<(Range<usize>, f32, f32, usize)> {
        let env = self.env;
        let mut roman = Vec::new();
        if env.vertical {
            // The list marker is set in the paragraph's first style, as the text after it.
            let st = &env.styles[self.si0];
            if !st.rotate_roman {
                let px = st.size_pt * env.k;
                for (i, ch) in self.text_of(self.prefix.len()..self.lead()).char_indices() {
                    if upright_roman(ch) && !ch.is_whitespace() {
                        let at = self.prefix.len() + i;
                        roman.push((at..at + ch.len_utf8(), st.tracking / 1000.0 * px, px, self.si0));
                    }
                }
            }
            for (ri, st) in env.styles.iter().enumerate().take(self.si_end).skip(self.si0) {
                let rs = env.run_starts[ri];
                let (a, z) = (rs.max(self.start), (rs + env.runs[ri].len).min(self.content_end));
                if a >= z || st.rotate_roman {
                    continue;
                }
                let base = self.to_ptext(a);
                let piece = self.ptext.get(base..self.to_ptext(z)).unwrap_or("");
                let px = st.size_pt * env.k;
                for (i, ch) in piece.char_indices() {
                    if upright_roman(ch) && !ch.is_whitespace() {
                        roman.push(((base + i)..(base + i + ch.len_utf8()), st.tracking / 1000.0 * px, px, ri));
                    }
                }
            }
        }
        roman
    }

    pub(super) fn first_style(&self) -> &'a CharStyle {
        &self.env.styles[self.si0]
    }

    /// Where the layer's text starts in the paragraph text: after the direction mark and the
    /// list marker, which are ours.
    pub(super) fn lead(&self) -> usize {
        self.prefix.len() + self.marker.len()
    }

    /// Text offset of the paragraph text's byte `o`, as the layer's text offset.
    pub(super) fn map_offset(&self, o: usize) -> usize {
        (self.start + self.remap.to_content(o, self.lead())).min(self.content_end)
    }

    /// The paragraph text offset of the layer text offset `t` (inside this paragraph).
    fn to_ptext(&self, t: usize) -> usize {
        self.remap.to_ptext(t - self.start, self.lead())
    }

    /// The paragraph text up to the end of the run piece at text range `range`.
    pub(super) fn text_of(&self, range: Range<usize>) -> &str {
        self.ptext.get(range).unwrap_or("")
    }

    /// Horizontal scale is applied after shaping, so paragraph text breaks at the box (or area span)
    /// width divided by it (#5565). Mixed scales break at the largest, so no line overflows the box.
    fn horizontal_break_scale(&self) -> f32 {
        let env = self.env;
        if !env.wraps {
            return 1.0;
        }
        let scale = (self.si0..self.si_end)
            .filter(|&ri| {
                let rs = env.run_starts.get(ri).copied().unwrap_or(0);
                let end = rs.saturating_add(env.runs.get(ri).map_or(0, |r| r.len));
                ri == self.si0 || (rs.max(self.start) < end.min(self.content_end))
            })
            .filter_map(|ri| env.styles.get(ri))
            .map(effective_horizontal_scale)
            .fold(0.0f32, f32::max);
        if scale > 0.0 { scale } else { 1.0 }
    }

    /// Shapes the paragraph, each tab widened by its letter spacing in `tab_spacing` (px).
    fn shape(&self, lcx: &mut LayoutContext<RunBrush>, fcx: &mut parley::FontContext, tab_spacing: &[f32], roman_spacing: &[f32]) -> Layout<RunBrush> {
        let env = self.env;
        let mut b = lcx.ranged_builder(fcx, &self.ptext, 1.0, false);
        // Paragraph-start style as the default (covers the direction mark and empty
        // paragraphs), then every run piece intersecting this paragraph.
        for p in style_props(&env.styles[self.si0], env.k, &self.fallback, self.si0 as u32, env.small_caps[self.si0], env.vertical) {
            b.push_default(p);
        }
        // Paragraph text breaks a word wider than the box at the box edge, as Photoshop
        // does (#6694): parley's default only breaks at UAX #14 opportunities and lets the
        // word run out of the box. Point text has no width to overflow.
        if env.is_box {
            b.push_default(StyleProperty::OverflowWrap(parley::style::OverflowWrap::BreakWord));
        }
        b.set_line_break_override(Some(IDEOGRAPHIC_SPACE_BREAKS));
        for ri in self.si0..self.si_end {
            self.push_run_piece(&mut b, ri);
        }
        // The list marker and its gap do not wrap: the line can break neither inside them nor
        // between them and the text's first character (parley reads a break before a character from
        // the wrap mode of the one before it). In a box narrower than the marker and that character,
        // the marker overflows the box instead of standing alone on a line.
        if !self.marker.is_empty() {
            b.push(StyleProperty::TextWrapMode(parley::style::TextWrapMode::NoWrap), self.prefix.len()..self.lead());
        }
        // The list marker, in the paragraph's first style, stands upright or turns as that style
        // sets its text.
        if env.vertical && !self.marker.is_empty() {
            let range = self.prefix.len()..self.lead();
            let piece = VerticalPiece { style: &env.styles[self.si0], run: self.si0, small_caps: env.small_caps[self.si0], start: range.start };
            piece.push_all(&mut b, self.text_of(range));
        }
        // The direction mark is ours, not the text's: letter spacing (tracking, faux bold's
        // widening) would give it an advance and start the paragraph late.
        if !self.prefix.is_empty() {
            b.push(StyleProperty::LetterSpacing(0.0), 0..self.prefix.len());
        }
        for (range, size) in &self.synthetic_small_caps {
            b.push(StyleProperty::FontSize(*size), range.clone());
        }
        // Korean breaks lines at spaces, between words, as Photoshop sets it; Unicode's
        // default rules break between any two Hangul syllables, mid-word (#5959).
        for range in hangul_runs(&self.ptext) {
            b.push(StyleProperty::WordBreak(parley::WordBreak::KeepAll), range);
        }
        for (&at, &spacing) in self.tabs.iter().zip(tab_spacing) {
            b.push(StyleProperty::LetterSpacing(spacing), at..at + 1);
        }
        for ((range, _, _, ri), &spacing) in self.roman.iter().zip(roman_spacing) {
            b.push(StyleProperty::LetterSpacing(spacing), range.clone());
            let mut feats = feature_list(&env.styles[*ri], env.small_caps[*ri]);
            feats.extend(["kern", "liga", "clig", "dlig"].map(|f| format!("\"{f}\" 0")));
            b.push(StyleProperty::FontFeatures(FontFeatures::Source(Cow::Owned(feats.join(", ")))), range.clone());
        }
        b.build(&self.ptext)
    }

    /// Styles the part of run `ri` inside this paragraph.
    fn push_run_piece(&self, b: &mut parley::RangedBuilder<'_, RunBrush>, ri: usize) {
        let env = self.env;
        let rs = env.run_starts[ri];
        let (a, z) = (rs.max(self.start), (rs + env.runs[ri].len).min(self.content_end));
        if a >= z {
            return;
        }
        let range = self.to_ptext(a)..self.to_ptext(z);
        for p in style_props(&env.styles[ri], env.k, &self.fallback, ri as u32, env.small_caps[ri], env.vertical) {
            b.push(p, range.clone());
        }
        if env.vertical {
            let piece = VerticalPiece { style: &env.styles[ri], run: ri, small_caps: env.small_caps[ri], start: range.start };
            piece.push_all(b, self.text_of(range));
        } else if proportional_metrics(&env.styles[ri]) {
            push_proportional(b, feature_list(&env.styles[ri], env.small_caps[ri]), range.start, self.text_of(range));
        }
    }

    /// Where an area paragraph's first row goes: no higher than one leading (plus paragraph
    /// spacing) below the previous paragraph's last line.
    fn area_origin(&self, m: LineMetrics, flow: &Flow) -> f32 {
        let space_before = if flow.prev_baseline.is_some() { self.ps.space_before_pt * self.env.k } else { 0.0 };
        match (&self.env.area, flow.prev_baseline) {
            (Some(_), Some(b)) => b + m.leading + flow.pending_space + space_before,
            (Some(a), None) => a.bounds[1] + m.ascent,
            (None, _) => 0.0,
        }
    }

    /// Breaks `layout` into lines; for area type also returns each line's slot and whether the
    /// shape ran full.
    fn break_lines(&self, layout: &mut Layout<RunBrush>, flow: &Flow) -> (Vec<Slot>, bool) {
        let env = self.env;
        if self.first_indent != 0.0 {
            layout.set_text_indent(self.first_indent / self.break_scale, parley::IndentOptions::default());
        }
        let Some(a) = &env.area else {
            match self.avail.map(|a| a / self.break_scale) {
                // Paragraph text set to the every-line composer weighs all its line breaks
                // together (#13403).
                Some(avail) if self.composes_every_line() => {
                    break_every_line(layout, &self.ptext, avail, self.first_indent / self.break_scale, self.space_shrink())
                }
                avail => layout.break_all_lines(avail),
            }
            return (Vec::new(), false);
        };
        // Plan every row with the paragraph's real line metrics (its tallest font and
        // largest leading, measured on the unwrapped paragraph), so no wrapped line comes
        // out taller than the row it was planned in and no second plan is needed.
        layout.break_all_lines(None);
        let m = area_metrics(layout, env.styles, &self.ps, env.k, self.first_style(), env.vertical);
        let from = self.area_origin(m, flow);
        let first_px = self.first_style().size_pt * env.k;
        break_area(layout, a, from, m, (self.indent_start, self.indent_end), first_px, self.break_scale, &self.area_budget)
    }

    /// Whether box text breaks its lines together ([`break_every_line`]): a paragraph set to the
    /// every-line composer. Hyphenated text keeps greedy breaking, and so does text with tabs
    /// (their widths settle after breaking); the single-line composer fills each line as far as it
    /// goes.
    pub(super) fn composes_every_line(&self) -> bool {
        self.avail.is_some() && self.env.area.is_none() && !self.ps.hyphenate && self.ps.every_line_composer && self.tabs.is_empty()
    }

    /// How far the every-line composer may tighten a line's word spaces to fit it
    /// ([`super::compose::SPACE_SHRINK`]). Not under horizontal scale, which changes the line's
    /// widths after breaking.
    pub(super) fn space_shrink(&self) -> f64 {
        if self.break_scale == 1.0 { super::compose::SPACE_SHRINK } else { 0.0 }
    }

    /// The widths of the tabs on the broken lines of `layout`.
    fn tab_widths(&self, layout: &Layout<RunBrush>) -> Vec<TabWidth> {
        tab_widths(layout, &self.tabs, self.env.styles, self.indent_start, self.first_indent, self.tab_px)
    }

    /// Shapes and breaks the paragraph into lines (and area slots).
    ///
    /// A tab is never wider than a space plus one tab interval, so breaking lines at that width
    /// keeps the expanded tabs inside the box, but can wrap early. Break again with the tab widths
    /// that layout gives until they agree; if they don't settle, keep the safe layout.
    pub(super) fn break_paragraph(&self, lcx: &mut LayoutContext<RunBrush>, fcx: &mut parley::FontContext, flow: &Flow) -> (Layout<RunBrush>, Vec<Slot>, bool) {
        let wide = if self.env.wraps { self.tab_px } else { 0.0 };
        let mut roman_spacing: Vec<f32> = self.roman.iter().map(|r| r.1).collect();
        let mut layout = self.shape(lcx, fcx, &vec![wide; self.tabs.len()], &roman_spacing);
        if !self.roman.is_empty() {
            let _ = self.break_lines(&mut layout, flow);
            let advances = cluster_advances(&layout, &self.roman);
            roman_spacing = self.roman.iter().zip(&advances).map(|((_, track, em, _), a)| a.map_or(*track, |a| em + track - (a - track))).collect();
            layout = self.shape(lcx, fcx, &vec![wide; self.tabs.len()], &roman_spacing);
        }
        let (mut slots, mut full) = self.break_lines(&mut layout, flow);
        if self.env.wraps
            && !self.tabs.is_empty()
            && let Some((settled, settled_slots, settled_full)) = self.settle_tabs(lcx, fcx, &layout, flow, &roman_spacing)
        {
            layout = settled;
            slots = settled_slots;
            full = settled_full;
        }
        (layout, slots, full)
    }

    /// Re-breaks until the tab widths the layout gives agree with the ones it was shaped for.
    fn settle_tabs(
        &self,
        lcx: &mut LayoutContext<RunBrush>,
        fcx: &mut parley::FontContext,
        layout: &Layout<RunBrush>,
        flow: &Flow,
        roman_spacing: &[f32],
    ) -> Option<(Layout<RunBrush>, Vec<Slot>, bool)> {
        let first = self.tab_widths(layout);
        let mut want: Vec<f32> = first.iter().map(|t| t.width).collect();
        for _ in 0..4 {
            let spacing: Vec<f32> = first.iter().zip(&want).map(|(t, w)| w / t.scale - (t.advance - self.tab_px)).collect();
            // A tab in a run at 0 % horizontal scale divides by zero (#17962): shape no further and
            // keep the safe layout, so no non-finite spacing reaches the glyph positions.
            if spacing.iter().any(|s| !s.is_finite()) {
                return None;
            }
            let mut next = self.shape(lcx, fcx, &spacing, roman_spacing);
            let (next_slots, next_full) = self.break_lines(&mut next, flow);
            let got: Vec<f32> = self.tab_widths(&next).iter().map(|t| t.width).collect();
            if got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.01) {
                return Some((next, next_slots, next_full));
            }
            want = got;
        }
        None
    }

    /// How parley aligns the paragraph's lines.
    pub(super) fn alignment(&self) -> Alignment {
        if !self.env.wraps {
            return Alignment::Left;
        }
        match self.ps.align {
            TextAlign::Left => Alignment::Left,
            TextAlign::Center => Alignment::Center,
            TextAlign::Right => Alignment::Right,
            _ => Alignment::Justify,
        }
    }

    pub(super) fn align_options(&self) -> AlignmentOptions {
        AlignmentOptions { align_when_overflowing: !self.env.wraps }
    }
}

/// Whether vertical type sets `c` upright when its style doesn't rotate roman text (#9470): the
/// rotating class except half-width katakana and Hangul, which keep their rotated setting.
fn upright_roman(c: char) -> bool {
    vertical_class(c) == VClass::Rotate && !(0xFF61..=0xFFDC).contains(&(c as u32))
}

/// The shaped advance (px, letter spacing included) of the cluster starting each of `ranges`
/// (sorted byte ranges of the shaped text), `None` where no cluster starts there.
fn cluster_advances(layout: &Layout<RunBrush>, ranges: &[(Range<usize>, f32, f32, usize)]) -> Vec<Option<f32>> {
    let mut out = vec![None; ranges.len()];
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(gr) = item else {
                continue;
            };
            for c in gr.run().visual_clusters() {
                if let Ok(i) = ranges.binary_search_by_key(&c.text_range().start, |r| r.0.start) {
                    out[i] = Some(c.advance());
                }
            }
        }
    }
    out
}
