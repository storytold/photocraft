//! Per-paragraph preparation of a text layer's layout: the paragraph's shaped text (prefix, case
//! mapping, tabs), the parley shaping pass over it, and its line breaking.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;

use parley::{Alignment, AlignmentOptions, FontFeatures, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use photocraft_doc::text::{CharStyle, DesiredSpacing, ListMarker, ParagraphStyle, TextAlign, TextDirection};

use super::area::{AreaPasses, LineMetrics, MAX_AREA_PASSES, area_metrics, break_area, tight_room};
use super::compose::break_every_line;
use super::hyphen::{Hyphens, LineEnd, MAX_HYPHEN_REBREAKS, MAX_REFUSED_LINES, SOFT_HYPHEN};
use super::limits::Reach;
use super::paragraphs::{TabWidth, strip_break, tab_widths};
use super::style::{
    PALT, SYNTHETIC_SMALL_CAPS_SCALE, SmallCapsMode, drawn_style, effective_horizontal_scale, feature_list, hangul_runs, letter_spacing, probe_smcp,
    proportional_metrics, small_caps_mode, style_props,
};
use super::vertical::vertical_class;
use super::{Env, FORCED_LINE_BREAK, Flow, LRM, RLM, RunBrush, Slot, VClass};
use crate::fonts::FontDb;
use crate::layout::DEFAULT_TAB_STOP_PT;

/// The space between a list marker and the paragraph's text (a figure space, about an en wide;
/// `Para::hang_list` widens it).
/// No break is allowed after it (see `Para::shape`), which would leave the marker alone on its line.
const LIST_MARKER_GAP: char = '\u{2007}';

/// How far from its marker's start a list item's text starts, in ems of its first character
/// (#31460): measured in the reference application at 18 px, 24 px after a bullet and 34 px after
/// a one-digit number. A marker too wide for that keeps [`LIST_MARKER_GAP`] before the text.
const BULLET_INDENT_EM: f32 = 24.0 / 18.0;
const NUMBER_INDENT_EM: f32 = 34.0 / 18.0;

/// How far (shaped px) a line's text and hyphen may pass the width the line was broken at and
/// still count as fitting: rounding in the sums, not room.
const HYPHEN_ROOM_SLACK: f32 = 0.01;

/// The feature setting that tells a soft hyphen's shaping from its neighbours' (see
/// `Para::split_hyphens`). It names no feature a font has.
const HYPHEN_SPLIT_FEATURE: &str = "\"shyp\" 1";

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
    if fonts.known_faces(&s.font_family).iter().any(|f| f.has_postscript_name(&ps)) {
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
    /// Where a digit style drew a digit with another UTF-8 length, and where soft hyphens went.
    remap: Remap,
}

/// Where `ptext` and the paragraph content stop lining up byte for byte: after each digit drawn in
/// a script whose digits have another UTF-8 length, and after each soft hyphen inserted at a
/// hyphenation point, the pair (content offset, `ptext` offset) just past it, both ascending.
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

/// The shaped text of the paragraph at `range` (`content_end` excludes its break), led by `prefix`,
/// with a soft hyphen before each of the layer offsets `hyphens`.
fn paragraph_text(env: &Env<'_>, prefix: &str, range: &Range<usize>, content_end: usize, hyphens: &[usize]) -> ParaText {
    let content = &env.text[range.start..content_end];
    let mut ptext = String::with_capacity(prefix.len() + content.len());
    ptext.push_str(prefix);
    let mut synthetic_small_caps: Vec<(Range<usize>, f32)> = Vec::new();
    let mut tabs = Vec::new();
    let mut remap = Remap::default();
    let mut ctx = crate::digits::Context::default();
    let mut hyphens = hyphens.iter().peekable();
    for (i, ch) in content.char_indices() {
        if hyphens.next_if(|&&h| h <= range.start + i).is_some_and(|&h| h == range.start + i) {
            // After a synthetic small cap the soft hyphen takes its size: the hyphen it draws at a
            // line end matches the letters, and no change of size splits the word's shaping.
            // A combining mark is part of its letter, so it is looked past.
            let letter_end = ptext.trim_end_matches(|c: char| !c.is_alphabetic()).len();
            let small = synthetic_small_caps.last().filter(|(r, _)| r.end >= letter_end).map(|&(_, size)| size);
            ptext.push_str(SOFT_HYPHEN);
            if let Some(size) = small {
                synthetic_small_caps.push((ptext.len() - SOFT_HYPHEN.len()..ptext.len(), size));
            }
            remap.0.push((i, ptext.len()));
        }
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
    /// The width the list marker and its gap take, where the item's other lines hang under its
    /// text (see `hang_list`), and the letter spacing (shaped px) that gives the gap that width.
    list_indent: Option<(f32, f32)>,
    ptext: String,
    synthetic_small_caps: Vec<(Range<usize>, f32)>,
    /// Offsets in the paragraph text of the spaces standing in for tabs.
    pub(super) tabs: Vec<usize>,
    remap: Remap,
    /// Where the paragraph hyphenates (Paragraph › Hyphenate).
    pub(super) hyphens: Hyphens,
    /// Runs intersecting the paragraph: `si0..si_end`.
    si0: usize,
    si_end: usize,
    pub(super) roman: Vec<(Range<usize>, f32, f32, usize)>,
    /// The characters tsume tightens, by offset, as the paragraph's last first shaping has them (see `tsume`).
    pub(super) tightened: RefCell<Vec<super::tsume::Tightened>>,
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
    /// Times left to break the lines again for a hyphen's room (see `break_lines`).
    hyphen_rebreaks: Cell<usize>,
    /// Hyphenation points found ending a line with no room for their hyphen (layer offsets):
    /// the next shaping of the paragraph leaves them out.
    no_room: RefCell<Vec<usize>>,
    /// Whether each soft hyphen starts a shaping run of its own, so no ligature joins the letters
    /// around it and the line can break there (see `hyphens_in_ligatures`).
    pub(super) split_hyphens: bool,
    /// The paragraph's word and letter spacing (shares of a space).
    spacing: DesiredSpacing,
    /// How far its justified lines may be squeezed and stretched.
    pub(super) least: Reach,
    pub(super) most: Reach,
}

/// Whether a list item's wrapped lines hang under its text (#31460) wherever it is set in a
/// horizontal box (`Para::hang_list` adds that the text is box text): the item is left-aligned, of
/// the outermost tier, with a marker and left-to-right text. `marker` is the marker's text, `text`
/// the item's text without its paragraph break. A right-to-left direction, marker or text can take
/// the marker's gap along to its right. A tab goes to its stop from where the marker ends, which a
/// paragraph's own hanging indent counts on.
pub fn list_item_hangs(ps: &ParagraphStyle, marker: &str, text: &str) -> bool {
    // A marker's control characters and line breaks are left out of the text (see `Para::new`).
    let marker_drawn = marker.chars().any(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'));
    ps.list.as_ref().is_some_and(|list| list.tier == 0)
        && ps.align == TextAlign::Left
        && ps.direction != TextDirection::Rtl
        && marker_drawn
        && !crate::digits::starts_rtl(marker)
        && !crate::digits::starts_rtl(text)
        && !(ps.first_line_indent_pt < 0.0 && text.contains('\t'))
}

impl<'a> Para<'a> {
    pub(super) fn new(env: &'a Env<'a>, fonts: &mut FontDb, index: usize, range: Range<usize>, ps: ParagraphStyle, marker: &str) -> Self {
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
        // Box and area text hyphenate; point text has no width to break at.
        let hyphens = if ps.hyphenate && env.wraps {
            let language = |at: usize| env.styles.get(env.style_at(at)).and_then(|s| s.language.as_deref());
            Hyphens { points: super::hyphen::points(&env.text[range.start..content_end], range.start, &ps, language), ends: Vec::new() }
        } else {
            Hyphens::default()
        };
        let ParaText { ptext, synthetic_small_caps, tabs, remap } = paragraph_text(env, &format!("{prefix}{marker}"), &range, content_end, &hyphens.points);
        // Scripts the loaded fonts may lack (Arabic, Japanese, …): a host serving a font for them
        // fetches it (`served`); it joins the fallback stack once it arrives.
        crate::served::request_for_text(&ptext);
        fonts.register_fallbacks_for(&ptext);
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
        let (least, most) = Reach::both(&ps);
        let mut para = Self {
            env,
            index,
            spacing: ps.desired_spacing(),
            least,
            most,
            ps,
            start: range.start,
            content_end,
            prefix,
            marker,
            list_indent: None,
            ptext,
            synthetic_small_caps,
            tabs,
            remap,
            hyphens,
            si0,
            si_end,
            roman: Vec::new(),
            tightened: RefCell::default(),
            fallback,
            indent_start,
            indent_end,
            first_indent,
            line_origin,
            avail,
            break_scale: 1.0,
            tab_px: DEFAULT_TAB_STOP_PT * k,
            area_budget: Cell::new(MAX_AREA_PASSES),
            hyphen_rebreaks: Cell::new(MAX_HYPHEN_REBREAKS),
            no_room: RefCell::new(Vec::new()),
            split_hyphens: false,
        };
        para.break_scale = para.horizontal_break_scale();
        para.roman = para.roman_ranges();
        para
    }

    /// Hangs a list item's wrapped lines under its text (#31460): the marker and its gap take a
    /// fixed width, which becomes the indent of every line but the first. The first line still
    /// starts at the paragraph's own indents, and the stored style keeps them. Only for left-aligned,
    /// left-to-right, horizontal box text; other lists and nested items keep their lines at the
    /// paragraph's indent, as does an item whose box would leave its text less than an em.
    pub(super) fn hang_list(&mut self, lcx: &mut LayoutContext<RunBrush>, fcx: &mut parley::FontContext) {
        let env = self.env;
        let Some(list) = self.ps.list.as_ref() else { return };
        let em = match list.marker {
            ListMarker::Bullet { .. } => BULLET_INDENT_EM,
            ListMarker::Numbered { .. } => NUMBER_INDENT_EM,
        };
        let text = env.text.get(self.start..self.content_end).unwrap_or("");
        if !list_item_hangs(&self.ps, &self.marker, text) || !env.is_box || env.vertical {
            return;
        }
        let st = self.first_style();
        let px = st.size_pt * env.k;
        let (shaped, drawn) = self.lead_advance(lcx, fcx);
        let fixed = env.whole_pixel.map_or(em * px, |step| (em * px / step).round() * step);
        // A paragraph's own hanging indent keeps its other lines where they are when it is wider.
        let width = fixed.max(drawn).max(-self.first_indent);
        let indent = self.indent_start + self.first_indent + width;
        let avail = env.box_rect.2 - indent - self.indent_end;
        let spacing = letter_spacing(st, px, false) + width / self.break_scale - shaped;
        // Not finite with extreme sizes or indents.
        if !(avail >= px && avail.is_finite() && spacing.is_finite()) {
            return;
        }
        self.list_indent = Some((width, spacing));
        self.indent_start = indent;
        self.first_indent = -width;
        self.avail = Some(avail);
    }

    /// The advance of the direction mark and the list marker with its gap: as shaped, and as drawn
    /// with horizontal scale and whole-pixel spacing.
    fn lead_advance(&self, lcx: &mut LayoutContext<RunBrush>, fcx: &mut parley::FontContext) -> (f32, f32) {
        let env = self.env;
        let lead = self.text_of(0..self.lead());
        let mut b = lcx.ranged_builder(fcx, lead, 1.0, false);
        for p in style_props(self.first_style(), env.k, &self.fallback, self.si0 as u32, env.small_caps[self.si0], env.vertical) {
            b.push_default(p);
        }
        b.push(StyleProperty::LetterSpacing(0.0), 0..self.prefix.len());
        for (range, size) in self.synthetic_small_caps.iter().filter(|(range, _)| range.end <= lead.len()) {
            b.push(StyleProperty::FontSize(*size), range.clone());
        }
        let mut layout = b.build(lead);
        layout.break_all_lines(None);
        let scale = effective_horizontal_scale(self.first_style());
        let (mut shaped, mut drawn) = (0.0, 0.0);
        for line in layout.lines() {
            for run in line.runs() {
                for cluster in run.visual_clusters() {
                    let advance = cluster.advance() * scale;
                    shaped += cluster.advance();
                    drawn += env.whole_pixel.map_or(advance, |step| (advance / step).round() * step);
                }
            }
        }
        (shaped, drawn)
    }

    /// The width the list marker and its gap take, where the item's other lines hang under its text.
    pub(super) fn list_indent(&self) -> Option<f32> {
        self.list_indent.map(|(width, _)| width)
    }

    /// The upright roman characters of vertical type, which are set one per em: the range in the
    /// paragraph text, tracking (px), em (px) and run of each.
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
                        roman.push((at..at + ch.len_utf8(), st.tracking / 1000.0 * px + self.added_spacing(self.si0).0, px, self.si0));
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
                    let at = base + i..base + i + ch.len_utf8();
                    // An inserted soft hyphen is no character of its own: it takes no em.
                    if upright_roman(ch) && !ch.is_whitespace() && !self.is_soft_hyphen(&at) {
                        roman.push((at, st.tracking / 1000.0 * px + self.added_spacing(ri).0, px, ri));
                    }
                }
            }
        }
        roman
    }

    /// Forgets the points found ending a line without room for their hyphen and the re-breaks
    /// spent on them, for a layout that starts over.
    pub(super) fn forget_tight_lines(&self) {
        self.no_room.borrow_mut().clear();
        self.hyphen_rebreaks.set(MAX_HYPHEN_REBREAKS);
        self.area_budget.set(MAX_AREA_PASSES);
    }

    /// The paragraph shaped again with the hyphenation `hyphens`, less the points a line had no
    /// room to end at.
    pub(super) fn with_hyphens(mut self, mut hyphens: Hyphens) -> Self {
        let no_room = self.no_room.take();
        if !no_room.is_empty() {
            hyphens.points.retain(|p| !no_room.contains(p));
            hyphens.ends.retain(|e| !no_room.contains(&e.0));
        }
        let lead = format!("{}{}", self.prefix, self.marker);
        let ParaText { ptext, synthetic_small_caps, tabs, remap } =
            paragraph_text(self.env, &lead, &(self.start..self.content_end), self.content_end, &hyphens.points);
        (self.ptext, self.synthetic_small_caps, self.tabs, self.remap, self.hyphens) = (ptext, synthetic_small_caps, tabs, remap, hyphens);
        // They are offsets in the paragraph text, which the soft hyphens move.
        self.roman = self.roman_ranges();
        // Each shaping of the paragraph gets the area passes of a first break: hyphenation can't
        // hide text that lays out without it.
        self.area_budget.set(MAX_AREA_PASSES);
        self
    }

    /// Whether paragraph text range `r` is a soft hyphen inserted at a hyphenation point (one
    /// typed in the text covers a layer range of its own).
    pub(super) fn is_soft_hyphen(&self, r: &Range<usize>) -> bool {
        !self.hyphens.points.is_empty() && self.ptext.get(r.clone()) == Some(SOFT_HYPHEN) && self.map_offset(r.start) == self.map_offset(r.end)
    }

    /// Whether paragraph text range `r` is an inserted soft hyphen that ends no line: it takes no
    /// room and draws nothing.
    pub(super) fn is_hidden_soft_hyphen(&self, r: &Range<usize>) -> bool {
        self.is_soft_hyphen(r) && self.hyphens.end_width(self.map_offset(r.start)).is_none()
    }

    /// The lines of `layout` (area type: in `slots`) that end at a hyphenation point, in line
    /// order: the point, the advance of its hyphen (`None` when the font has no hyphen, or when the
    /// line holds nothing but the soft hyphen: its hyphen would draw on no line) and whether the
    /// line has room for it.
    pub(super) fn hyphen_ends(&self, layout: &Layout<RunBrush>, slots: &[Slot]) -> Vec<LineEnd> {
        let (squeezes, rtl) = (self.squeezes(layout), layout.is_rtl());
        layout.lines().enumerate().filter_map(|(li, line)| self.hyphen_end(&line, slots.get(li), rtl, squeezes)).collect()
    }

    /// The hyphenation point `line` ends at (see `hyphen_ends`), if it ends at one. `rtl`: the
    /// paragraph runs right to left. `squeezes`: the line may be squeezed to the minimum spacing.
    fn hyphen_end(&self, line: &parley::Line<'_, RunBrush>, slot: Option<&Slot>, rtl: bool, squeezes: bool) -> Option<LineEnd> {
        let end = line.text_range().end;
        let at = end.saturating_sub(SOFT_HYPHEN.len());
        if !self.is_soft_hyphen(&(at..end)) {
            return None;
        }
        let point = self.map_offset(at);
        if line.text_range().start >= at {
            return Some(LineEnd { at: point, width: None, fits: false });
        }
        let width = line.items().find_map(|item| match item {
            PositionedLayoutItem::GlyphRun(gr) if gr.run().text_range().contains(&at) => {
                let run = gr.run();
                super::hyphen::hyphen_glyph(run.font(), run.normalized_coords(), run.font_size()).map(|g| g.1)
            }
            _ => None,
        });
        // A widened point's line was broken with its hyphen. Another's line has room when its
        // text and the hyphen are no wider than the line may be.
        let fits = self.hyphens.end_width(point).is_some() || {
            let m = line.metrics();
            let room = self.line_room(line, slot, rtl);
            let hyphen = width.unwrap_or(0.0);
            let (text, hyphen) = if squeezes {
                (self.least_width(line) / self.break_scale, hyphen * self.squeezed_hyphen(point))
            } else {
                (m.advance - m.trailing_whitespace, hyphen)
            };
            text + hyphen <= room + HYPHEN_ROOM_SLACK
        };
        Some(LineEnd { at: point, width, fits })
    }

    /// The share of its shaped width that the hyphen at `point` takes of a squeezed line's room, which is divided by the
    /// paragraph's largest horizontal scale.
    fn squeezed_hyphen(&self, point: usize) -> f32 {
        // The hyphen belongs to the letter before it.
        let run = self.env.style_at(point.saturating_sub(1).max(self.start));
        let scale = self.env.styles.get(run).map_or(1.0, effective_horizontal_scale);
        (1.0 + self.least.glyph) * scale / self.break_scale
    }

    /// The width `line` (area type: in `slot`) may be, shaped px, with the mark that hangs off its
    /// start. `rtl`: the paragraph runs right to left.
    fn line_room(&self, line: &parley::Line<'_, RunBrush>, slot: Option<&Slot>, rtl: bool) -> f32 {
        let indent = if line.text_range().start == 0 { self.first_indent } else { 0.0 };
        slot.map(|s| s.width).or(self.avail).map_or(f32::INFINITY, |w| (w - indent) / self.break_scale) + self.leading_hang(line, rtl)
    }

    /// The first line of `layout` that ends at a hyphenation point it may not end at, because its
    /// hyphen has no room or because of the paragraph's limits, and how much narrower to break it.
    /// A line already in `tight` with that much taken off is as narrow as it gets, and one in
    /// `refused` has been moved for the limits before. `no_room` is whether to look for the first
    /// kind.
    fn tight_line(&self, layout: &Layout<RunBrush>, slots: &[Slot], tight: &[(usize, f32)], refused: &[usize], no_room: bool) -> Option<TightLine> {
        let (squeezes, rtl) = (self.squeezes(layout), layout.is_rtl());
        let mut in_row = 0u32;
        for (li, line) in layout.lines().enumerate() {
            let slot = slots.get(li);
            let Some(end) = self.hyphen_end(&line, slot, rtl, squeezes) else {
                in_row = 0;
                continue;
            };
            if refused.len() < MAX_REFUSED_LINES
                && !refused.contains(&li)
                && let Some(before) = self.before_word(&line, end.at, rtl, squeezes)
                && (self.over_limit(in_row) || self.inside_zone(self.line_room(&line, slot, rtl) - before.text + before.hang))
            {
                // Wide enough for the text before the word, and no more.
                let narrower = self.line_room(&line, slot, rtl) - before.with_spaces - HYPHEN_ROOM_SLACK;
                return Some(TightLine { line: li, narrower, no_room: None });
            }
            // A squeezed line needs less room for its hyphen.
            let width = end.width.map(|w| w * if squeezes { self.squeezed_hyphen(end.at) } else { 1.0 });
            if let Some(width) = width.filter(|w| no_room && !end.fits && tight_room(tight, li) < *w) {
                return Some(TightLine { line: li, narrower: width, no_room: Some(end.at) });
            }
            in_row = in_row.saturating_add(1);
        }
        None
    }

    /// Whether a line after `in_row` hyphenated ones may not end in a hyphen.
    fn over_limit(&self, in_row: u32) -> bool {
        self.ps.hyphenate_limit > 0 && in_row >= self.ps.hyphenate_limit
    }

    /// Whether `space` (shaped px), left on a line whose last word isn't hyphenated, is too little
    /// for the word to hyphenate. The reference compares it in document pixels, whatever the
    /// resolution, and not in justified text.
    fn inside_zone(&self, space: f32) -> bool {
        !self.ps.align.is_justified() && space * self.break_scale <= self.ps.hyphenation_zone
    }

    /// The text of `line` before the word it hyphenates at layer offset `at`: up to the last place
    /// the line could break without hyphenating. `None` when there is none, so the word fills the line.
    /// `rtl`: the paragraph runs right to left. `squeezes`: measured at the minimum spacing, as such lines are broken.
    fn before_word(&self, line: &parley::Line<'_, RunBrush>, at: usize, rtl: bool, squeezes: bool) -> Option<BeforeWord> {
        // In text order; a line's runs are in visual order.
        let mut clusters: Vec<(Range<usize>, f32, bool, bool)> =
            line.runs().flat_map(|run| run.clusters().map(|c| (c.text_range(), c.advance(), c.is_space_or_nbsp(), c.is_rtl())).collect::<Vec<_>>()).collect();
        clusters.sort_by_key(|c| c.0.start);
        let least = if squeezes { self.least_ends(line) } else { Vec::new() };
        let (mut width, mut text, mut hang) = (0.0f32, 0.0f32, 0.0f32);
        let mut before = None;
        let mut previous: Option<char> = None;
        // The mark that starts the line hangs there (see `leading_hang`), not at its end too.
        let mut starts = true;
        for (i, (range, advance, space, is_rtl)) in clusters.into_iter().enumerate() {
            if self.map_offset(range.start) >= at {
                break;
            }
            // Not at the line's start, nor between the list marker and the text.
            let drawn = self.text_of(range.clone());
            if let (Some(a), Some(b)) = (previous, drawn.chars().next())
                && range.start > self.lead()
                && super::block::line_may_break(a, b)
            {
                before = Some(BeforeWord { text, with_spaces: width, hang });
            }
            // A hyphenation point is no other place to break.
            previous = drawn.chars().next_back().filter(|_| !self.is_soft_hyphen(&range));
            width = least.get(i).map_or(width + advance, |end| end / self.break_scale);
            let stands = super::hanging::stands(drawn, advance);
            if !space {
                text = width;
                if self.hangs_punctuation() && stands {
                    hang = if is_rtl == rtl && !starts { (advance * self.hang_share(range)).max(0.0) } else { 0.0 };
                }
            }
            starts &= !stands;
        }
        before.filter(|b| b.text > 0.0)
    }

    /// The first word that fills its line and hyphenates there past the limit of hyphens in a row:
    /// the layer text from the line's start to just past the point it ends at.
    pub(super) fn refused_word(&self, layout: &Layout<RunBrush>, slots: &[Slot]) -> Option<Range<usize>> {
        if self.ps.hyphenate_limit == 0 {
            return None;
        }
        let squeezes = self.squeezes(layout);
        let mut in_row = 0u32;
        for (li, line) in layout.lines().enumerate() {
            let Some(end) = self.hyphen_end(&line, slots.get(li), layout.is_rtl(), squeezes) else {
                in_row = 0;
                continue;
            };
            if self.over_limit(in_row) && self.before_word(&line, end.at, layout.is_rtl(), squeezes).is_none() {
                return Some(self.map_offset(line.text_range().start)..end.at + 1);
            }
            in_row = in_row.saturating_add(1);
        }
        None
    }

    /// Whether a soft hyphen inserted at a hyphenation point sits inside a ligature of `layout`.
    /// The shaper skips a soft hyphen when it matches ligatures, so the letters around it still
    /// join: the line can't break there, and the ligature's advance is shared with the soft
    /// hyphen's cluster.
    pub(super) fn hyphens_in_ligatures(&self, layout: &Layout<RunBrush>) -> bool {
        !self.hyphens.points.is_empty()
            && layout.lines().any(|line| {
                line.runs()
                    .any(|run| run.visual_clusters().any(|c| (c.is_ligature_continuation() || c.is_ligature_start()) && self.is_soft_hyphen(&c.text_range())))
            })
    }

    /// Whether a style of the paragraph sets tsume.
    fn has_tsume(&self) -> bool {
        self.env.styles.get(self.si0..self.si_end).is_some_and(|s| s.iter().any(|st| super::tsume::share(st.tsume) > 0.0))
    }

    /// What the paragraph's spacing adds after each character of run `ri`, and to each of its word spaces (px, before
    /// horizontal scale).
    pub(super) fn added_spacing(&self, ri: usize) -> (f32, f32) {
        let space = self.env.space_px.get(ri).copied().unwrap_or(0.0);
        (self.spacing.letter * space, (self.spacing.word - 1.0) * space)
    }

    /// The letter and word spacing of run `ri`, when the paragraph sets them.
    fn spacing_props(&self, ri: usize) -> Option<[StyleProperty<'static, RunBrush>; 2]> {
        let (letter, word) = self.added_spacing(ri);
        let st = &self.env.styles[ri];
        let own = letter_spacing(st, (st.size_pt * self.env.k).max(0.001), self.env.vertical);
        (self.spacing.letter != 0.0 || self.spacing.word != 1.0).then_some([StyleProperty::LetterSpacing(own + letter), StyleProperty::WordSpacing(word)])
    }

    /// Whether a run of the paragraph has letter spacing: its own, tracking, faux bold's widening or tsume. The
    /// shaper starts a new run where letter spacing changes, so such a word is shaped in pieces
    /// around its soft hyphens.
    pub(super) fn is_letter_spaced(&self) -> bool {
        self.spacing.letter != 0.0
            || self.has_tsume()
            || self.env.styles.get(self.si0..self.si_end).is_some_and(|s| s.iter().any(|st| letter_spacing(st, 1.0, self.env.vertical) != 0.0))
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

    /// Shapes the paragraph, each tab widened by its letter spacing in `tab_spacing` (px), the other characters by
    /// theirs in `spacing`.
    fn shape(&self, lcx: &mut LayoutContext<RunBrush>, fcx: &mut parley::FontContext, tab_spacing: &[f32], spacing: &Spacing) -> Layout<RunBrush> {
        let env = self.env;
        let mut b = lcx.ranged_builder(fcx, &self.ptext, 1.0, false);
        // Paragraph-start style as the default (covers the direction mark and empty
        // paragraphs), then every run piece intersecting this paragraph.
        for p in style_props(&env.styles[self.si0], env.k, &self.fallback, self.si0 as u32, env.small_caps[self.si0], env.vertical) {
            b.push_default(p);
        }
        for p in self.spacing_props(self.si0).into_iter().flatten() {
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
        if let Some((_, spacing)) = self.list_indent {
            b.push(StyleProperty::LetterSpacing(spacing), self.lead() - LIST_MARKER_GAP.len_utf8()..self.lead());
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
        // A soft hyphen takes no room, but a hyphen's where it ends a line.
        if !self.hyphens.points.is_empty() {
            for (at, _) in self.ptext.match_indices(SOFT_HYPHEN).filter(|(at, _)| self.is_soft_hyphen(&(*at..at + SOFT_HYPHEN.len()))) {
                let width = self.hyphens.end_width(self.map_offset(at)).unwrap_or(0.0);
                b.push(StyleProperty::LetterSpacing(width), at..at + SOFT_HYPHEN.len());
                if self.split_hyphens {
                    // A feature setting of its own starts a new shaping run at the soft hyphen
                    // (the shaper splits runs where the settings differ); the extra feature
                    // is one no font has, so only the split changes.
                    let ri = env.style_at(self.map_offset(at).saturating_sub(1).max(self.start));
                    let mut feats = feature_list(&env.styles[ri], env.small_caps[ri]);
                    feats.push(HYPHEN_SPLIT_FEATURE.into());
                    b.push(StyleProperty::FontFeatures(FontFeatures::Source(Cow::Owned(feats.join(", ")))), at..at + SOFT_HYPHEN.len());
                }
            }
        }
        for (&at, &spacing) in self.tabs.iter().zip(tab_spacing) {
            b.push(StyleProperty::LetterSpacing(spacing), at..at + 1);
            b.push(StyleProperty::WordSpacing(0.0), at..at + 1);
        }
        for (range, width) in &spacing.tsume {
            b.push(StyleProperty::LetterSpacing(*width), range.clone());
        }
        for ((range, _, _, ri), &spacing) in self.roman.iter().zip(&spacing.roman) {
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
        for p in self.spacing_props(ri).into_iter().flatten() {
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
    ///
    /// Hyphenation: a line that ends at a hyphenation point needs room for the hyphen drawn
    /// there, which the shaped text has only at the points an earlier pass found ending a line.
    /// Parley doesn't show a line while breaking, so a line found without that room is broken
    /// again narrower by its hyphen's advance, which ends it at an earlier point or between
    /// words. The lines before it don't move, so each such line costs one more break. A line whose
    /// word the paragraph's limits keep whole is broken again before that word in the same way.
    fn break_lines(&self, layout: &mut Layout<RunBrush>, flow: &Flow, steps: &mut usize) -> (Vec<Slot>, bool) {
        let mut tight: Vec<(usize, f32)> = Vec::new();
        let mut refused: Vec<usize> = Vec::new();
        // Each break gets the area passes the first one had: these breaks can't hide text.
        let area_budget = self.area_budget.get();
        loop {
            let (slots, full) = self.break_lines_once(layout, flow, &tight, steps);
            let left = self.hyphen_rebreaks.get();
            if self.hyphens.points.is_empty() {
                return (slots, full);
            }
            let Some(TightLine { line, narrower, no_room }) = self.tight_line(layout, &slots, &tight, &refused, left > 0) else {
                return (slots, full);
            };
            tight.retain(|t| t.0 != line);
            tight.push((line, narrower));
            match no_room {
                Some(point) => {
                    self.hyphen_rebreaks.set(left - 1);
                    self.no_room.borrow_mut().push(point);
                }
                None => refused.push(line),
            }
            self.area_budget.set(area_budget);
        }
    }

    /// One break of `layout` into lines, each line in `tight` (its index and an advance, shaped
    /// px) broken that much narrower.
    fn break_lines_once(&self, layout: &mut Layout<RunBrush>, flow: &Flow, tight: &[(usize, f32)], steps: &mut usize) -> (Vec<Slot>, bool) {
        let env = self.env;
        if self.first_indent != 0.0 {
            layout.set_text_indent(self.first_indent / self.break_scale, parley::IndentOptions::default());
        }
        let Some(a) = &env.area else {
            let max = self.avail.map(|a| a / self.break_scale);
            let squeezes = !self.composes_every_line() && self.may_squeeze() && {
                layout.break_all_lines(None);
                self.squeezes(layout)
            };
            match max {
                Some(max) if squeezes => self.break_squeezed(layout, max, tight),
                Some(max) if self.hangs_punctuation() => self.break_hanging(layout, max, tight),
                Some(max) if !tight.is_empty() => break_tight(layout, max, tight),
                // Paragraph text set to the every-line composer weighs all its line breaks
                // together (#13403).
                Some(max) if self.composes_every_line() => {
                    break_every_line(
                        layout,
                        &self.ptext,
                        max,
                        self.first_indent / self.break_scale,
                        self.space_shrink(),
                        self.prefix.len()..self.lead(),
                        steps,
                    );
                }
                _ => layout.break_all_lines(max),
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
        break_area(layout, a, from, m, (self.indent_start, self.indent_end), first_px, self.break_scale, AreaPasses { budget: &self.area_budget, tight })
    }

    /// Whether box text breaks its lines together ([`break_every_line`]): a paragraph set to the
    /// every-line composer. Hyphenated text keeps greedy breaking, and so does text with tabs
    /// (their widths settle after breaking); the single-line composer fills each line as far as it
    /// goes. Text that hangs its punctuation is broken by that, not by the composer. So does justified
    /// text whose desired or minimum word, letter or glyph spacing is not a new paragraph's: the
    /// composer's fixed allowance for tightening word spaces knows nothing of them, so such a
    /// paragraph keeps the breaks and the fit its own minimum gives (`limits`).
    pub(super) fn composes_every_line(&self) -> bool {
        self.avail.is_some()
            && self.env.area.is_none()
            && !self.ps.hyphenate
            && self.ps.every_line_composer
            && self.tabs.is_empty()
            && !self.hangs_punctuation()
            && self.minimum_suits_composer()
    }

    /// How far the every-line composer may tighten a line's word spaces to fit it
    /// ([`super::compose::SPACE_SHRINK`]). Not under horizontal scale, which changes the line's
    /// widths after breaking.
    pub(super) fn space_shrink(&self) -> f64 {
        if self.break_scale == 1.0 { super::compose::SPACE_SHRINK } else { 0.0 }
    }

    /// The widths of the tabs on the broken lines of `layout`.
    fn tab_widths(&self, layout: &Layout<RunBrush>) -> Vec<TabWidth> {
        // The room a list marker is shaped with counts at the paragraph's largest horizontal scale:
        // the pen after it is where the item's text is drawn.
        let short = self.list_indent().map_or(0.0, |width| width * (1.0 - effective_horizontal_scale(self.first_style()) / self.break_scale));
        tab_widths(layout, &self.tabs, self.env.styles, self.indent_start, self.first_indent + short, self.tab_px)
    }

    /// Shapes and breaks the paragraph into lines (and area slots).
    ///
    /// A tab is never wider than a space plus one tab interval, so breaking lines at that width
    /// keeps the expanded tabs inside the box, but can wrap early. Break again with the tab widths
    /// that layout gives until they agree; if they don't settle, keep the safe layout.
    pub(super) fn break_paragraph(
        &self,
        lcx: &mut LayoutContext<RunBrush>,
        fcx: &mut parley::FontContext,
        flow: &Flow,
        steps: &mut usize,
    ) -> (Layout<RunBrush>, Vec<Slot>, bool) {
        let wide = if self.env.wraps { self.tab_px } else { 0.0 };
        let mut spacing = Spacing { roman: self.roman.iter().map(|r| r.1).collect(), tsume: Vec::new() };
        let mut layout = self.shape(lcx, fcx, &vec![wide; self.tabs.len()], &spacing);
        // Only the layout returned counts the points found without room for their hyphen and the
        // re-breaks spent on them: those of a layout thrown away are given back.
        let start = self.tight_state();
        let tsume = self.has_tsume();
        if tsume {
            let starts = self.line_starts(&mut layout);
            // Without a width every character is on a line, also one an area shape has no room for.
            layout.break_all_lines(None);
            spacing.tsume = self.measure_tsume(&layout, &starts);
        } else if !self.roman.is_empty() {
            let _ = self.break_lines(&mut layout, flow, steps);
            self.restore_tight_state(&start);
        }
        if !self.roman.is_empty() || tsume {
            let advances = cluster_advances(&layout, &self.roman);
            spacing.roman = self.roman.iter().zip(&advances).map(|((_, track, em, _), a)| a.map_or(*track, |a| em + track - (a - track))).collect();
            for (roman, (range, ..)) in spacing.roman.iter_mut().zip(&self.roman) {
                *roman -= self.tightened_at(range.start).map_or(0.0, |t| t.cut);
            }
            layout = self.shape(lcx, fcx, &vec![wide; self.tabs.len()], &spacing);
            if tsume {
                layout.break_all_lines(None);
                if self.correct_spacing(&layout, &mut spacing.tsume) {
                    layout = self.shape(lcx, fcx, &vec![wide; self.tabs.len()], &spacing);
                }
            }
        }
        let (mut slots, mut full) = self.break_lines(&mut layout, flow, steps);
        if self.env.wraps && !self.tabs.is_empty() {
            let safe = self.tight_state();
            if let Some((settled, settled_slots, settled_full)) = self.settle_tabs(lcx, fcx, &layout, flow, &spacing, &start) {
                layout = settled;
                slots = settled_slots;
                full = settled_full;
            } else {
                // The safe layout is kept.
                self.restore_tight_state(&safe);
            }
        }
        (layout, slots, full)
    }

    /// The points found without room for their hyphen and the re-breaks left (see `break_lines`).
    fn tight_state(&self) -> (Vec<usize>, usize) {
        (self.no_room.borrow().clone(), self.hyphen_rebreaks.get())
    }

    fn restore_tight_state(&self, (no_room, rebreaks): &(Vec<usize>, usize)) {
        self.no_room.borrow_mut().clone_from(no_room);
        self.hyphen_rebreaks.set(*rebreaks);
    }

    /// Re-breaks until the tab widths the layout gives agree with the ones it was shaped for.
    /// Each break starts from the hyphenation state `start`, as the layout it may replace did:
    /// what a layout found that is not kept is dropped with it.
    fn settle_tabs(
        &self,
        lcx: &mut LayoutContext<RunBrush>,
        fcx: &mut parley::FontContext,
        layout: &Layout<RunBrush>,
        flow: &Flow,
        spacing: &Spacing,
        start: &(Vec<usize>, usize),
    ) -> Option<(Layout<RunBrush>, Vec<Slot>, bool)> {
        let first = self.tab_widths(layout);
        let mut want: Vec<f32> = first.iter().map(|t| t.width).collect();
        for _ in 0..4 {
            let tab_spacing: Vec<f32> = first.iter().zip(&want).map(|(t, w)| w / t.scale - (t.advance - self.tab_px)).collect();
            // A tab in a run at 0 % horizontal scale divides by zero (#17962): shape no further and
            // keep the safe layout, so no non-finite spacing reaches the glyph positions.
            if tab_spacing.iter().any(|s| !s.is_finite()) {
                return None;
            }
            let mut next = self.shape(lcx, fcx, &tab_spacing, spacing);
            self.restore_tight_state(start);
            // A paragraph with tabs keeps greedy breaking (`composes_every_line`): it spends none
            // of the layout's planning steps.
            let (next_slots, next_full) = self.break_lines(&mut next, flow, &mut 0);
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

/// The letter spacing (px) the first shaping of a paragraph gives its characters.
struct Spacing {
    /// Of each of the paragraph's upright roman characters (`Para::roman`).
    roman: Vec<f32>,
    /// Of the words tsume tightens and the spaces between them.
    tsume: Vec<(Range<usize>, f32)>,
}

/// A line to break again narrower (see `Para::tight_line`).
struct TightLine {
    /// Its index in the paragraph.
    line: usize,
    /// The advance to take off its width (shaped px).
    narrower: f32,
    /// The point it ends at, when that is for want of room for the hyphen.
    no_room: Option<usize>,
}

/// The width (shaped px) of a line's text before a word, without and with the spaces after it,
/// and how far the mark it ends with would hang off the line.
struct BeforeWord {
    text: f32,
    with_spaces: f32,
    hang: f32,
}

/// Breaks `layout` into lines `max` wide, each line in `tight` (its index and an advance) that
/// much narrower.
fn break_tight(layout: &mut Layout<RunBrush>, max: f32, tight: &[(usize, f32)]) {
    let mut br = layout.break_lines();
    br.state_mut().set_layout_max_advance(max);
    let mut line = 0;
    while !br.is_done() {
        br.state_mut().set_line_max_advance((max - tight_room(tight, line)).max(0.0));
        if br.break_next().is_none() {
            break;
        }
        // Parley aligns each line within the width it was broken at.
        br.set_prior_line_width(max);
        line += 1;
    }
    br.finish();
}

/// Whether vertical type sets `c` upright when its style doesn't rotate roman text (#9470): the
/// rotating class except half-width katakana and Hangul, which keep their rotated setting.
pub(super) fn upright_roman(c: char) -> bool {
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
