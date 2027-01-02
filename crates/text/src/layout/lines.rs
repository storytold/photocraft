//! Placing one broken line of a paragraph: kerning and tab stops, glyph and cluster positions,
//! decorations, and the line's vertical-type and justification adjustments.

use std::collections::HashMap;
use std::ops::Range;

use parley::{PositionedLayoutItem, Run};
use photocraft_doc::text::{CharStyle, Kerning, TextAlign};
use skrifa::instance::NormalizedCoord;

use super::area::{LineMetrics, line_metrics};
use super::limits::{Char, split, zero_width};
use super::shaping::Para;
use super::style::{effective_horizontal_scale, first_ascent, letter_spacing, squeeze_punctuation, synthetic_bold};
use super::vertical::{VGlyph, VMetrics};
use super::{ClusterInfo, DecorationRect, Flow, GlyphFace, GlyphOrient, LineInfo, PlacedGlyph, RLM, RunBrush, Slot, TextLayout, VClass};

type Line<'a> = parley::Line<'a, RunBrush>;
type GlyphRun<'a> = parley::GlyphRun<'a, RunBrush>;

/// The kerning of a justified line that justification didn't count (#29949), for
/// [`Para::fill_justified_line`] to take back from the word spaces.
struct Kerned<'a> {
    /// What it adds to the line's width, measured before whole-pixel spacing.
    kerning: f32,
    /// The line's kerning before whole-pixel spacing, if that ran.
    exact: Option<&'a [f32]>,
}

/// A cluster of a line in visual order, for kerning.
struct KernSlot {
    /// Index of the run in the paragraph layout.
    run: usize,
    /// Byte offset in the paragraph text.
    start: usize,
    /// Paragraph-text byte range represented by this visual cluster.
    text_range: std::ops::Range<usize>,
    first: Option<u32>,
    last: Option<u32>,
    font: parley::FontData,
    coords: Vec<i16>,
    size: f32,
    /// The letter spacing of the cluster's style (px), tracking included.
    spacing: f32,
    rtl: bool,
    blank: bool,
    /// A space or no-break space that justification may widen (not a tab).
    space: bool,
    /// Draws something: not blank, or a glyphless part of a ligature a box line draws (#5608).
    ink: bool,
    /// Advance along the line (px, horizontal scale included).
    advance: f32,
    /// What horizontal scale adds to the shaped advance (px; negative below 100%).
    growth: f32,
    /// What tsume does to it (px, horizontal scale included).
    tsume: SlotTsume,
    /// The horizontal scale in `advance`.
    scale: f32,
    /// Drawn as part of the ligature of the character before it.
    continues: bool,
    /// A tab, shaped as a space; it advances to the next tab stop.
    tab: bool,
    /// Vertical type, upright glyph (its outline doesn't run along the column).
    upright: bool,
}

/// A character tightened by tsume, against the word spacing it was shaped with (see `tsume`).
#[derive(Clone, Copy, Debug, Default)]
struct SlotTsume {
    /// What its shaped advance lacks of the one it is to have.
    kern: f32,
    /// What tsume took off its advance.
    cut: f32,
    /// How far its glyphs move back.
    before: f32,
    /// The letter spacing the shaper gave the other parts of its ligature, which the glyph's advance lacks (px, without
    /// horizontal scale).
    unseen: f32,
}

/// Where a line sits in its paragraph and on the page.
pub(super) struct LineFrame {
    pub(super) index: usize,
    pub(super) last: bool,
    /// Whether the paragraph's direction is right-to-left: its lines start at their right end.
    pub(super) rtl: bool,
    /// The slot the area breaker gave this line.
    pub(super) slot: Option<Slot>,
    pub(super) baseline: f32,
    pub(super) ascent: f32,
    pub(super) descent: f32,
    /// How far punctuation hangs off the line's left and right ends (px, see [`super::hanging`]).
    pub(super) hang: (f32, f32),
}

/// The clusters of one run, for applying kerning as glyphs are emitted.
struct KernCursor {
    run: usize,
    /// Slot of the cluster each glyph of the run belongs to.
    glyph_slot: Vec<usize>,
    /// Layer-text byte range represented by each glyph, parallel to `glyph_slot`.
    glyph_range: Vec<std::ops::Range<usize>>,
    /// Glyphs emitted so far.
    emitted: usize,
    /// First slot whose kerning isn't applied yet.
    applied: usize,
}

impl KernCursor {
    /// Kerning of the clusters before the next glyph's cluster.
    fn before_glyph(&mut self, kern_px: &[f32], extra: &mut f32) {
        if let Some(&slot) = self.glyph_slot.get(self.emitted) {
            while self.applied < slot {
                *extra += kern_px.get(self.applied).copied().unwrap_or(0.0);
                self.applied += 1;
            }
        }
        self.emitted += 1;
    }

    /// After the run's last glyph: its remaining clusters' kerning follows it.
    fn after_run(&mut self, slots: &[KernSlot], kern_px: &[f32], extra: &mut f32) {
        if self.emitted < self.glyph_slot.len() {
            return;
        }
        let end = slots.iter().rposition(|s| s.run == self.run).map_or(self.applied, |p| p + 1);
        while self.applied < end {
            *extra += kern_px.get(self.applied).copied().unwrap_or(0.0);
            self.applied += 1;
        }
    }
}

/// What is accumulated while a line's glyph runs are emitted.
struct LineState {
    cursors: Vec<KernCursor>,
    seen_runs: Vec<usize>,
    vinfo: Vec<VGlyph>,
    /// How far tsume moves each glyph back.
    trims: Vec<f32>,
    /// Horizontal-scale growth and kerning along the line.
    extra: f32,
    owners: Owners,
    /// Where the list marker's gap ends on the text's side, if it is on this line.
    content_x: Option<f32>,
}

/// The slot (character) each of the line's clusters, glyphs and decoration ends belongs to, in
/// emission order, so justification moves each with its own character: kerning can take a cluster
/// past its neighbours, so where a glyph lies says nothing about whose it is.
#[derive(Default)]
struct Owners {
    clusters: Vec<usize>,
    glyphs: Vec<Option<usize>>,
    /// The first and last slot of the glyph run each decoration underlines.
    decorations: Vec<Option<(usize, usize)>>,
}

/// Fixed facts about the line being emitted.
struct LineCtx<'a> {
    dx: f32,
    baseline: f32,
    slots: &'a [KernSlot],
    kern_px: &'a [f32],
    line_index: usize,
    /// Width factor of the line's glyphs (see [`PlacedGlyph::x_scale`]).
    x_scale: f32,
}

/// What [`Para::fit_to_limits`] did to a line.
struct Fitted {
    /// The width factor of the line's glyphs.
    x_scale: f32,
    /// Whether the line was wider than its room and now fills it.
    squeezed: bool,
    /// Whether its letters or glyphs took a part of the change.
    letters: bool,
}

impl Default for Fitted {
    fn default() -> Self {
        Self { x_scale: 1.0, squeezed: false, letters: false }
    }
}

/// The horizontal extent of one glyph run on the line.
struct RunSpan {
    x0: f32,
    x1: f32,
    style: u32,
}

/// The horizontal scale of each cluster of `run`, in visual order. A shaping run can span styles
/// that differ only in horizontal scale; a ligature's components take the scale of its first
/// component, which its glyph is drawn with.
pub(super) fn cluster_scales(run: &Run<'_, RunBrush>, styles: &[CharStyle]) -> Vec<f32> {
    // Visual order puts a ligature's glyph owner before its components in both directions
    // (an RTL run stores the components first in logical order).
    let mut lig = 1.0;
    run.visual_clusters()
        .map(|c| {
            if !c.is_ligature_continuation() {
                lig = styles.get(c.first_style().brush.0 as usize).map_or(1.0, effective_horizontal_scale);
            }
            lig
        })
        .collect()
}

/// The clusters of `line` in visual order, per run.
fn collect_kern_slots(line: &Line<'_>, para: &Para<'_>) -> Vec<KernSlot> {
    let env = para.env;
    let mut slots: Vec<KernSlot> = Vec::new();
    let mut line_runs: Vec<usize> = Vec::new();
    for item in line.items() {
        let PositionedLayoutItem::GlyphRun(gr) = item else {
            continue;
        };
        let run = gr.run();
        if line_runs.contains(&run.index()) {
            continue;
        }
        line_runs.push(run.index());
        let scales = cluster_scales(run, env.styles);
        let hidden = (!env.wraps).then(|| hidden_clusters(run, para));
        // None yet: a ligature's rest that starts the run has its glyph in another one.
        let mut owner = usize::MAX;
        for (c, &hs) in run.visual_clusters().zip(&scales) {
            let mut gl = c.glyphs();
            let first = gl.next().map(|g| g.id);
            let last = gl.last().map(|g| g.id).or(first);
            let prefix = c.text_range().end <= para.prefix.len();
            let blank = prefix
                || match &hidden {
                    Some(h) => h.binary_search(&c.text_range().start).is_ok(),
                    None => first.is_none() || c.is_space_or_nbsp(),
                };
            slots.push(KernSlot {
                run: run.index(),
                start: c.text_range().start,
                text_range: c.text_range(),
                first,
                last,
                font: run.font().clone(),
                coords: run.normalized_coords().to_vec(),
                size: run.font_size(),
                spacing: env.styles.get(c.first_style().brush.0 as usize).map_or(0.0, |st| letter_spacing(st, run.font_size(), env.vertical)),
                rtl: c.is_rtl(),
                blank,
                // Point text already counts a visible ligature's continuation as drawn.
                ink: !blank || (!prefix && hidden.is_none() && c.is_ligature_continuation() && !c.is_space_or_nbsp()),
                upright: env.vertical && c.first_style().brush.1 != VClass::Rotate as u8,
                space: c.is_space_or_nbsp() && para.tabs.binary_search(&c.text_range().start).is_err(),
                advance: c.advance() * hs,
                growth: c.advance() * (hs - 1.0),
                tsume: para.tightened_at(c.text_range().start).map_or(SlotTsume::default(), |t| SlotTsume {
                    kern: (t.advance - c.advance()) * hs,
                    cut: t.cut * hs,
                    // With whole-pixel spacing the glyphs stay on whole pixels too.
                    before: env.whole_pixel.map_or(t.before * hs, |px| round_to(t.before * hs, px)),
                    unseen: if c.is_ligature_start() { c.advance() - c.glyphs().map(|g| g.advance).sum::<f32>() } else { 0.0 },
                }),
                scale: hs,
                continues: c.is_ligature_continuation(),
                tab: para.tabs.binary_search(&c.text_range().start).is_ok(),
            });
            if c.is_ligature_continuation() && para.tightened_at(c.text_range().start).is_some() {
                if let Some(owner) = slots.get_mut(owner) {
                    owner.tsume.unseen += c.advance();
                }
            } else {
                owner = slots.len().saturating_sub(1);
            }
        }
    }
    slots
}

/// The part of a line between what hangs off its ends, in pixels.
#[derive(Clone, Copy)]
struct LineSpan {
    /// The whitespace hanging left of the text (right-to-left lines).
    lead: f32,
    /// The width the text takes, with horizontal scale and kerning.
    width: f32,
    /// The kerning in `width`, which line breaking doesn't count.
    kerning: f32,
}

impl LineSpan {
    /// The span of the slots that don't hang.
    fn new(slots: &[KernSlot], kern_px: &[f32], hangs: &[bool]) -> Self {
        let mut span = Self { lead: 0.0, width: 0.0, kerning: 0.0 };
        // Without ink, a left-to-right line's whitespace follows its start instead of leading up to it.
        let mut started = !slots.iter().any(|s| s.ink || s.rtl);
        for ((s, &kern), &hangs) in slots.iter().zip(kern_px).zip(hangs) {
            if !hangs {
                started = true;
                span.width += s.advance + kern;
                span.kerning += kern;
            } else if !started {
                span.lead += s.advance + kern;
            }
        }
        // An extreme horizontal scale overflows the widths; the line start stays finite.
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        Self { lead: finite(span.lead), width: finite(span.width), kerning: finite(span.kerning) }
    }
}

/// Which slots hang off the line: the whitespace that ends its text, where it sits at an end of the
/// line. A left-to-right line's is on the right; a right-to-left line's is on the left, or on the
/// right after a left-to-right word. Between inked characters (a right-to-left line that wraps
/// after a left-to-right word following right-to-left text) it is part of the line. Measured from
/// the slots, since parley looks for it at the wrong end of a right-to-left run (#29473).
fn hanging_slots(slots: &[KernSlot]) -> Vec<bool> {
    let ink_end = slots.iter().filter(|s| s.ink).map(|s| s.text_range.end).max().unwrap_or(0);
    let first = slots.iter().position(|s| s.ink).unwrap_or(slots.len());
    let last = slots.iter().rposition(|s| s.ink).unwrap_or(0);
    slots.iter().enumerate().map(|(j, s)| !s.ink && s.text_range.start >= ink_end && (j < first || j > last)).collect()
}

/// Format characters that join or separate their neighbours and have no ink of their own.
pub(crate) fn invisible_joiner(ch: char) -> bool {
    matches!(ch, '\u{200C}' | '\u{200D}' | '\u{2060}')
}

/// Point text: the starts, in ascending order, of the clusters of `run` that draw nothing, so a
/// line ending in them hangs them like trailing spaces (#12326). These are spaces, invisible
/// joiners and clusters without glyphs, except that a ligature continuation follows the cluster
/// that starts its ligature: a joiner shaped into the ligature of a visible glyph keeps that
/// glyph's advance inside the line.
fn hidden_clusters(run: &Run<'_, RunBrush>, para: &Para<'_>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start_hidden = false;
    for c in run.clusters() {
        let range = c.text_range();
        let hidden = if c.is_ligature_continuation() {
            start_hidden
        } else {
            start_hidden = c.glyphs().next().is_none() || c.is_space_or_nbsp() || para.text_of(range.clone()).chars().all(invisible_joiner);
            start_hidden
        };
        if hidden {
            out.push(range.start);
        }
    }
    out.sort_unstable();
    out
}

/// Both characters of a pair kern optically: a mode change splits shaping runs, which ends
/// automatic kerning, as with Metrics.
fn optical_pair(st: &CharStyle, next: &CharStyle, a: &KernSlot, b: &KernSlot) -> bool {
    st.kerning == Kerning::Optical
        && next.kerning == Kerning::Optical
        && st.kern == 0.0
        && next.kern == 0.0
        && !a.rtl
        && !b.rtl
        && !a.blank
        && !b.blank
        && !a.upright
        && !b.upright
        && a.font.data.id() == b.font.data.id()
        && a.font.index == b.font.index
        && a.coords == b.coords
        && (a.size - b.size).abs() < 1e-3
}

/// Optical kerning between two adjacent clusters (font units, with the size adjustment), if the
/// font has the pair.
fn optical_kern(optical: &mut crate::optical::Cache, st: &CharStyle, a: &KernSlot, b: &KernSlot) -> Option<f32> {
    let (l, r) = (a.last?, b.first?);
    let coords: Vec<NormalizedCoord> = a.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
    let k = optical.pair(a.font.data.id(), a.font.data.as_ref(), a.font.index, &coords, l, r)?;
    Some(k + crate::optical::size_adjust(st.size_pt))
}

/// One kerning cursor per run on `line`.
fn kern_cursors(line: &Line<'_>, slots: &[KernSlot]) -> Vec<KernCursor> {
    let mut cursors: Vec<KernCursor> = Vec::new();
    for item in line.items() {
        let PositionedLayoutItem::GlyphRun(gr) = item else {
            continue;
        };
        let run = gr.run();
        if cursors.iter().any(|c| c.run == run.index()) {
            continue;
        }
        let base = slots.iter().position(|s| s.run == run.index()).unwrap_or(0);
        let (glyph_slot, glyph_range) = glyph_mapping(run, base, slots);
        cursors.push(KernCursor { run: run.index(), glyph_slot, glyph_range, emitted: 0, applied: base });
    }
    cursors
}

/// For each glyph of `run`, the slot of its cluster (the run's clusters start at slot `base`).
fn glyph_mapping(run: &Run<'_, RunBrush>, base: usize, slots: &[KernSlot]) -> (Vec<usize>, Vec<std::ops::Range<usize>>) {
    let mut g2s = Vec::new();
    let mut ranges = Vec::new();
    for (ci, c) in run.visual_clusters().enumerate() {
        let range = slots.get(base + ci).map(|s| s.text_range.clone()).unwrap_or_else(|| c.text_range());
        for _ in c.glyphs() {
            g2s.push(base + ci);
            ranges.push(range.clone());
        }
    }
    (g2s, ranges)
}

/// How justification moves a line's clusters, by slot: the shift and growth of each slot's cluster.
struct Stretch<'a> {
    owners: &'a Owners,
    by_slot: Vec<(f32, f32)>,
}

impl<'a> Stretch<'a> {
    /// Cluster `i` of the line (in `owners.clusters` order) moves by `shift[i]` and grows by
    /// `grow[i]`.
    fn new(owners: &'a Owners, shift: &[f32], grow: &[f32]) -> Self {
        let mut by_slot = vec![(0.0, 0.0); owners.clusters.iter().max().map_or(0, |&slot| slot + 1)];
        for ((&slot, &dx), &dw) in owners.clusters.iter().zip(shift).zip(grow) {
            by_slot[slot] = (dx, dw);
        }
        Self { owners, by_slot }
    }

    /// The shift and growth of the cluster of `slot`; nothing for a glyph without one (the
    /// direction mark, which starts the line).
    fn of(&self, slot: Option<usize>) -> (f32, f32) {
        slot.and_then(|slot| self.by_slot.get(slot)).copied().unwrap_or_default()
    }

    /// Moves the line's glyphs with their clusters, and its underlines' and strikethroughs' ends
    /// with the first and last cluster they run under. In vertical type decorations are stored in
    /// text space already, with the line's direction in y.
    fn apply(&self, glyphs: &mut [PlacedGlyph], decorations: &mut [DecorationRect], vertical: bool) {
        for (g, &slot) in glyphs.iter_mut().zip(&self.owners.glyphs) {
            g.x += self.of(slot).0;
        }
        for (d, &ends) in decorations.iter_mut().zip(&self.owners.decorations) {
            let Some((first, last)) = ends else { continue };
            let (start, (shift, grow)) = (self.of(Some(first)).0, self.of(Some(last)));
            if vertical {
                (d.y0, d.y1) = (d.y0 + start, d.y1 + shift + grow);
            } else {
                (d.x0, d.x1) = (d.x0 + start, d.x1 + shift + grow);
            }
        }
    }
}

/// `v` to the nearest whole number of steps of `px`.
fn round_to(v: f32, px: f32) -> f32 {
    let rounded = (v / px).round() * px;
    if rounded.is_finite() { rounded } else { v }
}

/// Rounds the pen position after each character `keep` selects in `range` to a whole number of
/// steps of `px`, through the character's kerning (exact on entry), so each stays within half a
/// step of its exact place and the rounding never accumulates. The last of them ends at its exact
/// place or, with a `limit`, at its rounded place capped at `limit`; no character before it rounds
/// past the character after it, so a narrow last character gets no negative advance.
fn round_pen_positions(slots: &[KernSlot], kern_px: &mut [f32], range: Range<usize>, px: f32, keep: impl Fn(&KernSlot) -> bool, limit: Option<f32>) {
    let picked: Vec<(usize, f32)> = range
        .filter_map(|j| {
            let s = slots.get(j).filter(|s| keep(s))?;
            let spacing = s.advance + kern_px.get(j)?;
            spacing.is_finite().then_some((j, spacing))
        })
        .collect();
    let mut exact_pen = 0.0f32;
    let mut pens: Vec<f32> = picked
        .iter()
        .map(|&(_, spacing)| {
            exact_pen += spacing;
            round_to(exact_pen, px)
        })
        .collect();
    let Some(last) = pens.last_mut() else { return };
    *last = match limit {
        Some(limit) => last.min(limit),
        None => exact_pen,
    };
    let mut after: Option<(f32, f32)> = None;
    for (pen, &(_, spacing)) in pens.iter_mut().zip(&picked).rev() {
        if let Some((next_pen, next_spacing)) = after
            && next_spacing >= 0.0
        {
            *pen = pen.min(next_pen);
        }
        after = Some((*pen, spacing));
    }
    let mut before = 0.0f32;
    for (&(j, spacing), &pen) in picked.iter().zip(&pens) {
        if let Some(kern) = kern_px.get_mut(j) {
            *kern += pen - before - spacing;
        }
        before = pen;
    }
}

/// How a line's spacing is rounded with fractional widths off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rounding {
    /// Each character's spacing on its own.
    Spacing,
    /// A line justified to fill its width: its word spaces take the rounding back.
    FillsWidth,
    /// Each character's pen position, between tabs: the line ends at its exact extent.
    Positions,
}

/// Translates a line's placed clusters, glyphs and decorations along the line axis.
fn shift_line(out: &mut TextLayout, (c0, g0, d0): (usize, usize, usize), vertical: bool, shift: f32) {
    for c in &mut out.clusters[c0..] {
        c.x += shift;
    }
    for g in &mut out.glyphs[g0..] {
        g.x += shift;
    }
    for d in &mut out.decorations[d0..] {
        if vertical {
            d.y0 += shift;
            d.y1 += shift;
        } else {
            d.x0 += shift;
            d.x1 += shift;
        }
    }
}

/// Whether the field behind the line's last tab holds nothing but the mark that hangs off the line's
/// end (`lead`, `trail`: see [`justify_last`]): there is nothing to spread then, and the text before
/// the tab stays. `ids` are the slots in visual order; `rtl`: the line runs right to left.
fn only_a_mark_behind_tab(ids: &[usize], slots: &[KernSlot], hangs: &[bool], (lead, trail): (usize, usize), rtl: bool) -> bool {
    let tab = |i: &&usize| slots[**i].tab && !hangs[**i];
    let shown = |i: &&usize| tab(i) || slots[**i].ink;
    if rtl {
        lead > 0 && ids.iter().skip(lead).find(shown).as_ref().is_some_and(tab)
    } else {
        trail > 0 && ids.iter().rev().skip(trail).find(shown).as_ref().is_some_and(tab)
    }
}

/// Justify All on the final line. Only the field after the last non-hanging tab can
/// expand. Use the same hanging whitespace as the line measure, even on an RTL line.
/// A field with no space and at most one visible letter or ligature has nothing to spread:
/// nothing moves, and the line ends short of the edge. The `lead` and `trail` clusters at the left
/// and right ends, a hanging mark and what stands outside it, stay next to their letter.
fn justify_last(
    out: &mut TextLayout,
    (c0, g0, d0): (usize, usize, usize),
    owners: &Owners,
    vertical: bool,
    slack: f32,
    px: Option<f32>,
    (slots, hangs, (lead, trail)): (&[KernSlot], &[bool], (usize, usize)),
) -> f32 {
    if slack <= 0.0 || !slack.is_finite() {
        return 0.0;
    }
    let ids = &owners.clusters;
    let Some(last_ink) = ids[..ids.len().saturating_sub(trail)].iter().rposition(|&i| slots[i].ink && !slots[i].tab) else { return 0.0 };
    // The cluster each cluster moves with: a glyphless drawn cluster is a ligature component,
    // which follows its owner in visual order in both directions, and a zero-width one (a
    // zero-width space) is no letter of its own, so it follows the cluster before it. None
    // follows across the start of the final field: that would make it part of the tab.
    let start = ids[..last_ink].iter().rposition(|&i| slots[i].tab && !hangs[i]).map_or(0, |i| i + 1);
    let zero_width = |i: usize| slots[i].advance <= 0.0;
    let mut head: Vec<usize> = Vec::with_capacity(ids.len());
    for (j, &i) in ids.iter().enumerate() {
        let follows = slots[i].ink && (slots[i].first.is_none() || zero_width(i));
        head.push(if j > 0 && j != start && follows { head[j - 1] } else { j });
    }
    let last = head[last_ink];
    // Leading spaces share the slack with interior spaces, including no-break spaces.
    let space: Vec<bool> = ids.iter().enumerate().map(|(j, &i)| j >= start && slots[i].space && !hangs[i]).collect();
    if space.contains(&true) {
        return widen_spaces(out, (c0, g0, d0), owners, vertical, slack, &space);
    }

    // Spread letters only from the first ink in this field to its last. Keep shifts
    // indexed by the entire line so glyphs and decorations follow their owners.
    // A ligature's components move with their owner, so its glyph and the box edge agree.
    let from = start.max(lead);
    let first = from + ids.get(from..=last).unwrap_or_default().iter().position(|&i| slots[i].ink && !zero_width(i)).unwrap_or(0);
    if first >= last {
        return 0.0;
    }
    let mut gaps = 0usize;
    let mut rank = vec![0usize; ids.len()];
    for j in first..=last {
        if head[j] == j && j > first {
            gaps += 1;
        }
        rank[j] = gaps;
    }
    let step = slack / gaps as f32;
    let shift: Vec<f32> = (0..ids.len())
        .map(|j| {
            if head[j] >= last {
                return slack;
            }
            let dx = if j < first { 0.0 } else { step * rank[j] as f32 };
            px.map_or(dx, |px| round_to(dx, px).min(slack))
        })
        .collect();
    let grow: Vec<f32> = shift.windows(2).map(|w| w[1] - w[0]).chain([0.0]).collect();
    for ((c, dx), g) in out.clusters[c0..].iter_mut().zip(&shift).zip(&grow) {
        c.x += dx;
        c.advance += g;
    }
    Stretch::new(owners, &shift, &grow).apply(&mut out.glyphs[g0..], &mut out.decorations[d0..], vertical);
    slack
}

/// Distributes `slack` over the word spaces of the line from `c0` (and its glyphs from `g0`, its
/// decorations from `d0`) between its first and last ink, as Photoshop justifies (its letter
/// spacing range is 0, so only word spaces grow); returns what was added to the line's length:
/// nothing when the line has no such space. Spaces after the line's last tab grow alone, so the
/// text behind each tab stays on its stop; without one there, the spaces before the tab grow.
/// `text` is the layer text the clusters' ranges index.
fn justify_spaces(out: &mut TextLayout, (c0, g0, d0): (usize, usize, usize), owners: &Owners, vertical: bool, slack: f32, text: &str) -> f32 {
    if slack <= 0.0 || !slack.is_finite() {
        return 0.0;
    }
    let blank = |c: &ClusterInfo| text.get(c.range.clone()).is_none_or(|t| t.chars().all(|ch| ch.is_whitespace() || ch.is_control()));
    let clusters = &out.clusters[c0..];
    let (Some(first), Some(last)) = (clusters.iter().position(|c| !blank(c)), clusters.iter().rposition(|c| !blank(c))) else { return 0.0 };
    let is = |c: &ClusterInfo, ch: &str| text.get(c.range.clone()) == Some(ch);
    let mut space: Vec<bool> = clusters.iter().enumerate().map(|(i, c)| i > first && i < last && is(c, " ")).collect();
    // Growing a space before a tab moves the text behind it off its stop.
    if let Some(tab) = clusters[..last].iter().rposition(|c| is(c, "\t")) {
        let field = clusters[tab..].iter().position(|c| !blank(c)).map_or(last, |i| tab + i);
        if space[field..].contains(&true) {
            space[..field].fill(false);
        }
    }
    widen_spaces(out, (c0, g0, d0), owners, vertical, slack, &space)
}

fn widen_spaces(out: &mut TextLayout, (c0, g0, d0): (usize, usize, usize), owners: &Owners, vertical: bool, slack: f32, space: &[bool]) -> f32 {
    let n = space.iter().filter(|s| **s).count();
    if n == 0 {
        return 0.0;
    }
    let step = slack / n as f32;
    // Each cluster moves by the growth of the spaces before it.
    let mut shift = Vec::with_capacity(space.len());
    let mut grown = 0.0;
    for &s in space {
        shift.push(grown);
        if s {
            grown += step;
        }
    }
    let grow: Vec<f32> = space.iter().map(|&s| if s { step } else { 0.0 }).collect();
    for ((c, &dx), &s) in out.clusters[c0..].iter_mut().zip(&shift).zip(space) {
        c.x += dx;
        if s {
            c.advance += step;
        }
    }
    Stretch::new(owners, &shift, &grow).apply(&mut out.glyphs[g0..], &mut out.decorations[d0..], vertical);
    slack
}

/// Line space → text space (90° clockwise); upright glyphs centred on the column.
fn rotate_to_text_space(glyphs: &mut [PlacedGlyph], vinfo: &[VGlyph], baseline: f32) {
    for (g, v) in glyphs.iter_mut().zip(vinfo) {
        let (u, cross) = (g.x, g.y);
        g.line_center = Some(u + v.trim + v.advance / 2.0);
        if v.upright {
            // Tsume tightens the column, not the character's width across it.
            g.x = -baseline - (v.advance + v.cut) * 0.5;
            g.y = u + v.origin;
            g.orient = GlyphOrient::Upright;
        } else {
            g.x = -(cross + v.centre);
            g.y = u;
            g.orient = GlyphOrient::Rotated;
        }
    }
}

/// How far right of the column's centre line the last upright letter placed on the current line has
/// its middle (px). The line's glyphs so far are the last of `out`, with their data in `vinfo`.
fn last_letter_middle(out: &TextLayout, vinfo: &[VGlyph], styles: &[CharStyle]) -> f32 {
    let last = out.glyphs.iter().rev().zip(vinfo.iter().rev()).filter(|(_, v)| v.upright).find_map(|(g, v)| {
        let f = out.faces.get(g.face as usize)?;
        // A mark on the letter has no width of its own. Tsume tightens the column, not the letter across it.
        let own = VMetrics::new(&f.font, &f.coords, f.size_px).advance_width(g.id).filter(|own| *own > 0.0)?;
        Some(own * styles.get(g.style as usize).map_or(1.0, effective_horizontal_scale) - (v.advance + v.cut))
    });
    last.map_or(0.0, |over| over * 0.5)
}

/// Underline and strikethrough rects of one run.
fn push_decorations(out: &mut TextLayout, vertical: bool, gr: &GlyphRun<'_>, baseline: f32, shift: f32, span: &RunSpan) {
    let rm = gr.run().metrics();
    let (x0, x1, si) = (span.x0, span.x1, span.style);
    if vertical {
        // Underline to the right of the column, strikethrough through its centre
        // (stored directly in text space).
        let half = gr.run().font_size() * 0.5;
        let mut push = |v0: f32, v1: f32| out.decorations.push(DecorationRect { x0: -v1, y0: x0, x1: -v0, y1: x1, style: si });
        if gr.style().underline.is_some() {
            let v1 = baseline - half;
            push(v1 - rm.underline_size.max(1.0), v1);
        }
        if gr.style().strikethrough.is_some() {
            let sz = rm.strikethrough_size.max(1.0);
            push(baseline - sz * 0.5, baseline + sz * 0.5);
        }
        return;
    }
    if gr.style().underline.is_some() {
        let y0 = baseline - rm.underline_offset - shift;
        out.decorations.push(DecorationRect { x0, y0, x1, y1: y0 + rm.underline_size.max(1.0), style: si });
    }
    if gr.style().strikethrough.is_some() {
        let y0 = baseline - rm.strikethrough_offset - shift;
        out.decorations.push(DecorationRect { x0, y0, x1, y1: y0 + rm.strikethrough_size.max(1.0), style: si });
    }
}

impl Para<'_> {
    /// Kerning after each cluster (px): manual kerning plus optical pair kerning. Applied after
    /// shaping (like horizontal scale) in line space, so it moves the following glyphs, carets and
    /// the line extent; in vertical type that is along the column. Optical kerning measures
    /// horizontal outlines, so it applies to rotated (Latin) glyphs only there.
    fn kerning(&self, optical: &mut crate::optical::Cache, slots: &[KernSlot]) -> Vec<f32> {
        let env = self.env;
        let mut kern_px: Vec<f32> = vec![0.0; slots.len()];
        for j in 0..slots.len().saturating_sub(1) {
            let a = &slots[j];
            // A hyphenation point's soft hyphen isn't a character: the pair is the letters around it.
            let Some(b) = slots[j + 1..].iter().find(|s| !self.is_hidden_soft_hyphen(&s.text_range)) else {
                continue;
            };
            // No kerning after the direction mark or the list marker: they aren't the text's.
            if a.start < self.lead() || self.is_soft_hyphen(&a.text_range) {
                continue;
            }
            let st = &env.styles[env.style_at(self.map_offset(a.start))];
            let next = &env.styles[env.style_at(self.map_offset(b.start))];
            let mut units = if st.kern.is_finite() { st.kern } else { 0.0 };
            // The drawn hyphen isn't the glyph shaped for the soft hyphen: no optical pair with it.
            if optical_pair(st, next, a, b) && !self.is_soft_hyphen(&b.text_range) {
                units += optical_kern(optical, st, a, b).unwrap_or(0.0);
            }
            kern_px[j] = units / 1000.0 * a.size;
        }
        self.hold_list_indent(slots, &mut kern_px);
        kern_px
    }

    /// Makes the list marker and its gap exactly as wide as the item's other lines are indented,
    /// whatever horizontal scale and rounding did to them, so all its text starts at the same place.
    fn hold_list_indent(&self, slots: &[KernSlot], kern_px: &mut [f32]) {
        let Some(indent) = self.list_indent() else { return };
        let in_lead = |s: &KernSlot| s.text_range.end <= self.lead();
        let Some(gap) = slots.iter().rposition(in_lead) else { return };
        let width: f32 = slots.iter().zip(kern_px.iter()).filter(|(s, _)| in_lead(s)).map(|(s, kern)| s.advance + kern).sum();
        if let Some(kern) = kern_px.get_mut(gap).filter(|_| width.is_finite()) {
            *kern += indent - width;
        }
    }

    /// Whether whole-pixel spacing rounds the spacing of `s`, on a line whose last ink ends at text
    /// offset `ink_end`: not a tab, the direction mark or the line's trailing whitespace.
    fn rounds(&self, s: &KernSlot, ink_end: usize) -> bool {
        !(s.tab || s.start < self.prefix.len() || (!s.ink && s.text_range.start >= ink_end))
    }

    /// Fractional widths off (#5608): each character's spacing along the line (its advance with
    /// tracking and horizontal scale, plus its kerning) becomes a whole number of document pixels
    /// (steps of `px` text-space pixels), by adding the rounding to its kerning, so carets,
    /// alignment and the line's extent follow. The line's trailing whitespace (after its last ink
    /// in the text, which a right-to-left line shows before that ink) is outside its extent and
    /// keeps its exact advance. On a line justified to fill its width ([`Rounding::FillsWidth`]),
    /// the word spaces between its ink, which justification sizes, take back what rounding added
    /// to its characters, so the line fills that width and no more. A tab stop absorbs everything
    /// before it (the tab's own kerning is set by [`Self::apply_tab_stops`], which picks such a
    /// line's stops from its unrounded pen), so only the rounding after the line's last tab is
    /// taken back, by the word spaces after it. A line with no such word space (one word), or
    /// whose word spaces would lose more than half their width to the take-back, rounds its
    /// characters' pen positions instead (its word spaces included), so each stays within half a
    /// pixel of its exact place and the rounding never accumulates; its last character then ends
    /// at the line's exact extent, inside its box. [`Rounding::Positions`] does that for the whole
    /// line, between its tabs. `recovery` is what [`Self::fill_justified_line`] will take from the
    /// word spaces for kerning added after justification (#29949), out of the `stretch` Parley gave
    /// each slot: the word spaces must keep half their width and their natural width after that
    /// too, or the line rounds pen positions.
    fn whole_pixel_spacing(&self, slots: &[KernSlot], kern_px: &mut [f32], px: f32, rounding: Rounding, recovery: f32, stretch: &[f32]) {
        let (Some(first_ink), Some(last_ink)) = (slots.iter().position(|s| s.ink), slots.iter().rposition(|s| s.ink)) else { return };
        let ink_end = slots.iter().filter(|s| s.ink).map(|s| s.text_range.end).max().unwrap_or(0);
        let rounds = |s: &KernSlot| self.rounds(s, ink_end);
        if rounding == Rounding::Positions {
            let mut start = 0;
            for end in slots.iter().enumerate().filter_map(|(j, s)| s.tab.then_some(j)).chain([slots.len()]) {
                round_pen_positions(slots, kern_px, start..end, px, rounds, None);
                start = end + 1;
            }
            return;
        }
        let fills_width = rounding == Rounding::FillsWidth;
        let after_tab = slots.iter().rposition(|s| s.tab).map_or(0, |t| t + 1);
        let word_space: Vec<bool> = slots
            .iter()
            .enumerate()
            .map(|(j, s)| fills_width && !s.ink && !s.tab && j > first_ink && j < last_ink && j >= after_tab && s.start >= self.prefix.len())
            .collect();
        let spaces = word_space.iter().filter(|&&space| space).count();
        let mut back = 0.0f32;
        if spaces > 0 {
            // What rounding each spacing adds after the last tab, for the word spaces to take back.
            let added: f32 = slots
                .iter()
                .zip(kern_px.iter())
                .zip(&word_space)
                .skip(after_tab)
                .filter(|((s, _), space)| !**space && rounds(s))
                .map(|((s, kern), _)| s.advance + kern)
                .filter(|spacing| spacing.is_finite())
                .map(|spacing| round_to(spacing, px) - spacing)
                .sum();
            back = added / spaces as f32;
        }
        let open = if spaces > 0 { back + recovery.max(0.0) / spaces as f32 } else { back };
        // A space narrower than its natural width after the take-back and the recovery has too
        // little stretch for both.
        let share = if spaces > 0 { recovery.max(0.0) / spaces as f32 } else { 0.0 };
        let squeezed = slots.iter().zip(kern_px.iter()).zip(&word_space).enumerate().any(|(j, ((s, kern), space))| {
            let exact = s.advance + kern;
            let short = share > 0.0 && stretch.get(j).is_some_and(|stretch| stretch - back - share < px);
            *space && (exact - open < exact.max(0.0) * 0.5 || short)
        });
        // One word filling its width, or word spaces too narrow for the take-back: round pen
        // positions after the last tab, not each spacing.
        let by_position = fills_width && (spaces == 0 || squeezed);
        let each = if by_position { after_tab } else { slots.len() };
        for ((s, kern), &space) in slots.iter().zip(kern_px.iter_mut()).zip(&word_space).take(each) {
            let spacing = s.advance + *kern;
            if !space && rounds(s) && spacing.is_finite() {
                *kern += round_to(spacing, px) - spacing;
            }
        }
        if by_position {
            round_pen_positions(slots, kern_px, after_tab..slots.len(), px, rounds, None);
        } else {
            for (kern, _) in kern_px.iter_mut().zip(&word_space).filter(|(_, space)| **space) {
                *kern -= back;
            }
        }
    }

    /// Tabs: the "kerning" after a tab takes the pen to the next stop, measured from the anchor or
    /// the box edge as if the line were left-aligned (alignment then moves the whole line).
    /// Returns the tab width and horizontal-scale growth in the line's trailing whitespace, which
    /// is outside its extent. With `exact_kern` (the line's kerning before whole-pixel spacing),
    /// each stop is the one the unrounded pen reaches, so rounding before a tab never carries it
    /// on to the following stop and past the line's width. Where rounding each spacing took the
    /// pen past that stop, the text since the previous tab rounds its pen positions instead, up to
    /// the stop, so the tab's advance stays non-negative.
    fn apply_tab_stops(&self, slots: &[KernSlot], kern_px: &mut [f32], exact_kern: Option<&[f32]>, line_index: usize) -> (f32, f32) {
        let mut pos = self.indent_start + if line_index == 0 { self.first_indent } else { 0.0 };
        let mut exact_pos = pos;
        // The first slot since the last tab, and the pen there.
        let (mut since_tab, mut since_pos) = (0, pos);
        let ink_end = slots.iter().filter(|s| s.ink).map(|s| s.text_range.end).max().unwrap_or(0);
        let mut trailing_tabs = 0.0f32;
        let mut trailing_growth = 0.0f32;
        // Whether every slot after `j` is blank, from one reverse scan rather than one per slot.
        let last_inked = slots.iter().rposition(|n| n.ink);
        for (j, s) in slots.iter().enumerate() {
            let rest_blank = last_inked.is_none_or(|k| k <= j);
            if !s.ink && rest_blank {
                trailing_growth += s.growth;
            }
            if s.tab {
                let stop = super::next_tab_stop(exact_pos, self.tab_px);
                if let (Some(exact), Some(px)) = (exact_kern, self.env.whole_pixel)
                    && pos > stop
                {
                    let rounds = |s: &KernSlot| self.rounds(s, ink_end);
                    let mut other = 0.0f32;
                    for ((slot, kern), &exact) in slots.iter().zip(kern_px.iter_mut()).zip(exact).take(j).skip(since_tab) {
                        if rounds(slot) {
                            *kern = exact;
                        } else {
                            other += slot.advance + *kern;
                        }
                    }
                    round_pen_positions(slots, kern_px, since_tab..j, px, rounds, Some(stop - since_pos - other));
                    pos = since_pos + (since_tab..j).map(|i| slots[i].advance + kern_px.get(i).copied().unwrap_or(0.0)).sum::<f32>();
                }
                kern_px[j] = stop - pos - s.advance;
                if rest_blank {
                    trailing_tabs += kern_px[j];
                }
            }
            let kern = kern_px.get(j).copied().unwrap_or(0.0);
            pos += s.advance + kern;
            if s.tab {
                (since_tab, since_pos) = (j + 1, pos);
            }
            exact_pos = match exact_kern {
                Some(exact) if !s.tab => exact_pos + s.advance + exact.get(j).copied().unwrap_or(0.0),
                _ => pos,
            };
        }
        (trailing_tabs, trailing_growth)
    }

    /// Where the line's text (what doesn't hang off it) starts along its extent: box and area lines
    /// at their box or span edge, point and legacy unbounded path lines around the anchor. Explicit
    /// path ranges align center/right lines within their available span instead of around that
    /// anchor. `width` is the text's width, `kerning` the part of it that is kerning.
    fn line_start(&self, f: &LineFrame, width: f32, kerning: f32) -> f32 {
        let first = if f.index == 0 { self.first_indent } else { 0.0 };
        if !self.env.wraps {
            let span = self.env.path_range.unwrap_or(0.0);
            // A paragraph's first line starts the first-line indent in from its start edge, as on
            // box lines: left-to-right, a left-aligned line moves right by all of it and a centred
            // one by half; right-to-left, the start is the right end, so a right-aligned line
            // moves left by all of it, a centred one by half, and a left-aligned one stays
            // (#11111).
            return match (self.ps.align, f.rtl) {
                (TextAlign::Center | TextAlign::JustifyCenter, false) => (span + first - width) / 2.0,
                (TextAlign::Center | TextAlign::JustifyCenter, true) => (span - first - width) / 2.0,
                (TextAlign::Right | TextAlign::JustifyRight, false) => span - width,
                (TextAlign::Right | TextAlign::JustifyRight, true) => span - first - width,
                (_, false) => self.indent_start + first,
                (_, true) => self.indent_start,
            };
        }
        let left = self.line_left(f);
        // The justify-last-line slack is of the whole width, past any first-line indent.
        let slack = self.line_avail(f).unwrap_or(0.0) - width;
        match self.ps.align {
            TextAlign::JustifyCenter if f.last => return left + slack * 0.5,
            TextAlign::JustifyRight if f.last => return left + slack,
            _ => {}
        }
        let free = slack - first;
        // The line starts at the left of its room, or at the right when it runs right to left.
        let start = if f.rtl { 1.0 } else { 0.0 };
        // A line wider than its room keeps its start edge. Line breaking doesn't count kerning, so
        // a line that fits without it stays aligned, however wide it kerns.
        let fits = free >= -1e-3 || free + kerning >= -1e-3;
        let factor = match self.ps.align {
            TextAlign::Left if fits => 0.0,
            TextAlign::Center if fits => 0.5,
            TextAlign::Right if fits => 1.0,
            _ => start,
        };
        left + if f.rtl { 0.0 } else { first } + free * factor
    }

    /// The left edge of the room a box or area line has.
    fn line_left(&self, f: &LineFrame) -> f32 {
        f.slot.map_or(self.line_origin, |s| s.x) + self.indent_start
    }

    /// What Parley added to each word space of the line, by slot (px). It widens the first spaces of
    /// the line in reading order and leaves the rest at their natural width: the last one, which
    /// wraps the line, and in right-to-left text, where the order runs against the slots, the ones
    /// at the left. Count the hanging space in the total advance. A space is taken as stretched by
    /// how much it exceeds the narrowest space of the same character, size, scale and letter
    /// spacing. A space with no other of its kind on the line has nothing to compare with: it gets
    /// an equal share of what Parley added, which is no more than a widened space received. When
    /// all spaces are alike, all of them took that share.
    fn stretched_spaces(&self, line: &Line<'_>, slots: &[KernSlot]) -> Vec<f32> {
        let mut stretch = vec![0.0; slots.len()];
        let spaces: Vec<usize> = (0..slots.len()).filter(|&j| slots[j].space).collect();
        let added = slots.iter().map(|s| s.advance - s.growth).sum::<f32>() - line.metrics().advance;
        if spaces.is_empty() || !added.is_finite() || added <= 0.0 {
            return stretch;
        }
        let share = added / spaces.len() as f32;
        let kind = |s: &KernSlot| (self.text_of(s.text_range.clone()), s.size.to_bits(), s.scale.to_bits(), s.spacing.to_bits());
        // The narrowest advance of each kind of space and how many there are.
        let mut kinds: HashMap<_, (f32, usize)> = HashMap::new();
        for &j in &spaces {
            let (narrowest, count) = kinds.entry(kind(&slots[j])).or_insert((f32::MAX, 0));
            *narrowest = narrowest.min(slots[j].advance);
            *count += 1;
        }
        for &j in &spaces {
            let (narrowest, count) = kinds[&kind(&slots[j])];
            stretch[j] = if count == 1 { share * slots[j].scale } else { (slots[j].advance - narrowest).max(0.0) };
        }
        if stretch.iter().sum::<f32>() <= 1e-3 {
            for &j in &spaces {
                stretch[j] = share * slots[j].scale;
            }
        }
        stretch
    }

    /// Sizes the spaces between the words of a justified line so that it fills its room. Parley
    /// justified it to the box width divided by the paragraph's largest horizontal scale, so where
    /// the scaled glyphs are narrower it stops short of the box; on a right-to-left line it may
    /// have widened the hanging space too. Kerning added after justification can instead push
    /// the text past the edge. A tab before the text's end keeps its stop: only the spaces after
    /// it change.
    fn fill_justified_line(&self, line: &Line<'_>, f: &LineFrame, slots: &[KernSlot], kern_px: &mut [f32], hangs: &[bool], kerned: Kerned<'_>) {
        let Kerned { kerning, exact } = kerned;
        if f.last || matches!(line.break_reason(), parley::BreakReason::None | parley::BreakReason::Explicit) {
            return;
        }
        if kerning <= 0.0 && !f.rtl && self.break_scale == 1.0 && slots.iter().all(|s| s.growth == 0.0) {
            return;
        }
        let (Some(first), Some(last)) = (slots.iter().position(|s| s.ink), slots.iter().rposition(|s| s.ink)) else { return };
        let from = slots.iter().take(last).rposition(|s| s.tab).map_or(first, |t| t.max(first));
        let spaces: Vec<usize> = (from..last).filter(|&j| slots.get(j).is_some_and(|s| s.space)).collect();
        let rest = self.justify_avail(f) - LineSpan::new(slots, kern_px, hangs).width;
        if spaces.is_empty() || !rest.is_finite() {
            return;
        }
        let change = if f.rtl && rest < 0.0 { rest.max(-self.overfill(line, slots, hangs, &spaces)) } else { rest.max(0.0) };
        let step = change / spaces.len() as f32;
        // Take back only the stretch that kerning displaced (#29949). Share it in
        // proportion to what each space gained, also when the scales differ.
        let excess = (change - rest).min(kerning);
        let stretch = if excess > 0.0 { self.stretched_spaces(line, slots) } else { Vec::new() };
        // What is left of a space's stretch: whole-pixel spacing may have taken some back already.
        let spare = |j: usize, k: f32| {
            let rounded = exact.and_then(|e| e.get(j)).map_or(0.0, |e| k - e);
            (stretch.get(j).copied().unwrap_or(0.0) + rounded + step).min(slots[j].advance + k + step).max(0.0)
        };
        let total: f32 = spaces.iter().map(|&j| spare(j, kern_px[j])).sum();
        let take = if excess > 0.0 && total > 0.0 && total.is_finite() { (excess / total).min(1.0) } else { 0.0 };
        for j in spaces {
            if let Some(k) = kern_px.get_mut(j) {
                *k += if take > 0.0 { step - take * spare(j, *k) } else { step };
            }
        }
    }

    /// Fits a justified line to its room within the paragraph's minimum and maximum spacing, through `kern_px`: a line
    /// that is wider than its room at the desired spacing (`Para::break_squeezed` put one more word on it) is squeezed,
    /// one that `fills` its room gives its letters and glyphs a part of the stretch. Parley has justified the line by
    /// its word spaces already; a stretch that only they take stays as it is, and so does a line of one word.
    fn fit_to_limits(&self, line: &Line<'_>, f: &LineFrame, slots: &[KernSlot], kern_px: &mut [f32], hangs: &[bool], fills: bool) -> Fitted {
        let kept = Fitted::default();
        // The line's own text, without its list marker.
        let visible = |s: &KernSlot| {
            let hyphen = || self.is_soft_hyphen(&s.text_range) && !self.is_hidden_soft_hyphen(&s.text_range);
            s.ink && s.start >= self.lead() && (!zero_width(self.text_of(s.text_range.clone())) || hyphen())
        };
        let (Some(first), Some(last)) = (slots.iter().position(visible), slots.iter().rposition(visible)) else { return kept };
        let is_space = |j: usize, s: &KernSlot| s.space && j > first && j < last;
        let inside = || slots.iter().enumerate().filter(|&(j, _)| hangs.get(j) == Some(&false));
        let spaces = inside().filter(|(j, s)| is_space(*j, s)).count();
        // What parley added to each space, also those before the text (before horizontal scale).
        let m = line.metrics();
        let added = inside().map(|(_, s)| s.advance - s.growth).sum::<f32>() - (m.advance - m.trailing_whitespace);
        let widened_spaces = inside().filter(|(_, s)| s.space).count();
        let added = if widened_spaces > 0 && added > 0.0 { added / widened_spaces as f32 } else { 0.0 };
        let widened = |s: &KernSlot| if s.space { added * s.scale } else { 0.0 };
        let natural: f32 = inside().map(|(_, s)| s.advance - widened(s)).sum();
        let kerning: f32 = inside().filter_map(|(j, _)| kern_px.get(j)).sum();
        let room = self.justify_avail(f);
        let change = room - natural - kerning;
        // Line breaking doesn't count kerning. It can bring a line that was to be squeezed back inside its room, which
        // parley then left unjustified; a line that only kerning takes past its room stays as it is.
        let too_wide = natural > room + 0.01;
        let squeezed = too_wide && change < 0.0;
        let reach = if squeezed { self.least } else { self.most };
        let keeps = if squeezed {
            !self.env.is_box || reach.is_zero()
        } else {
            !fills || spaces == 0 || change < 0.0 || (!too_wide && reach.letter == 0.0 && reach.glyph == 0.0)
        };
        if keeps || !change.is_finite() {
            return kept;
        }
        // The most each character may change: as a word space, by its letter spacing and by its width.
        let mut limits: Vec<[f32; 3]> = slots
            .iter()
            .enumerate()
            .map(|(j, s)| {
                if j < first || hangs.get(j) != Some(&false) || self.is_hidden_soft_hyphen(&s.text_range) {
                    return [0.0; 3];
                }
                let joined = slots.get(j + 1).is_some_and(|next| next.run == s.run && next.continues);
                let advance = if s.scale == 0.0 { 0.0 } else { (s.advance + s.tsume.kern - widened(s)) / s.scale };
                let [word, letter, glyph] = self.changes(&reach, &Char { start: s.start, end: s.text_range.end, space: is_space(j, s), joined, advance });
                [word * s.scale, if j < last { letter * s.scale } else { 0.0 }, glyph * s.scale]
            })
            .collect();
        let sum = |limits: &[[f32; 3]]| limits.iter().fold([0.0f32; 3], |t, l| [t[0] + l[0], t[1] + l[1], t[2] + l[2]]);
        // Text that may not break can be wider than any squeeze makes room for: it stays as it is. Kerning comes on top
        // of the limits.
        let spare = kerning.abs() + 0.5;
        if squeezed && -change > sum(&limits).iter().sum::<f32>().abs() + spare {
            return kept;
        }
        if squeezed {
            // Kerning can leave a word space less than the minimum takes: it gives no more than it has. Without kerning
            // it gives all of its minimum, which line breaking counted on, also where that alone is below nothing.
            for (_, (s, (limit, kern))) in slots.iter().zip(limits.iter_mut().zip(kern_px.iter())).enumerate().filter(|(j, (s, _))| is_space(*j, s)) {
                let natural = s.advance - widened(s);
                let floor = (natural + limit.iter().sum::<f32>()).min(0.0);
                let mut own = (natural + kern - floor).max(0.0);
                for change in limit {
                    *change = change.max(-own);
                    own += change.min(0.0);
                }
            }
        }
        let (used, left) = split(change, sum(&limits));
        let taken = |limit: &[f32; 3]| limit.iter().zip(used).map(|(limit, used)| limit * used).sum::<f32>();
        // What much kerning adds comes off the word spaces by what each still has, so none gets narrower than nothing.
        let still =
            |j: usize, s: &KernSlot, kern: f32, limit: &[f32; 3]| if is_space(j, s) { (s.advance - widened(s) + kern + taken(limit)).max(0.0) } else { 0.0 };
        let spare: f32 = inside().filter_map(|(j, s)| Some(still(j, s, *kern_px.get(j)?, limits.get(j)?))).sum();
        let narrower = if left < 0.0 && spare > 0.0 { (left / spare).max(-1.0) } else { 0.0 };
        let wider = if left > 0.0 && spaces > 0 { left / spaces as f32 } else { 0.0 };
        for (j, (s, (kern, limit))) in slots.iter().zip(kern_px.iter_mut().zip(&limits)).enumerate() {
            let rest = if is_space(j, s) { wider + narrower * still(j, s, *kern, limit) } else { 0.0 };
            *kern += taken(limit) + rest;
            if hangs.get(j) == Some(&false) {
                *kern -= widened(s);
            }
        }
        Fitted { x_scale: 1.0 + reach.glyph * used[2], squeezed, letters: used[1] != 0.0 || used[2] != 0.0 }
    }

    /// How much too wide parley's justification made a right-to-left line, at most. It fills the
    /// line as if the whitespace at the right end of its visually first run hung off it, but that
    /// whitespace can be inside the line: the space it wraps at after a left-to-right word, or
    /// leading spaces. Nothing when `spaces` has no other word space for parley to have widened.
    fn overfill(&self, line: &Line<'_>, slots: &[KernSlot], hangs: &[bool], spaces: &[usize]) -> f32 {
        let run = slots.first().map(|s| s.run);
        let end = slots.iter().position(|s| Some(s.run) != run).unwrap_or(slots.len());
        let start = slots.iter().take(end).rposition(|s| !s.blank).map_or(0, |j| j + 1);
        let inside = start < end && hangs.get(end - 1) == Some(&false);
        let counted = line.metrics().trailing_whitespace * self.break_scale;
        if inside && counted.is_finite() && spaces.iter().any(|j| !(start..end).contains(j)) { counted.max(0.0) } else { 0.0 }
    }

    /// Path text: the unscaled advance of the line's trailing whitespace (`parley`'s measure), which
    /// is outside its extent, with the trailing clusters that draw nothing but that Parley does not
    /// count as whitespace, such as a space followed by an invisible joiner (#12326). Lines with
    /// right-to-left clusters keep Parley's measure: it hangs their whitespace on the left through
    /// the line offset.
    fn trailing_blank(slots: &[KernSlot], parley: f32) -> f32 {
        if slots.iter().any(|s| s.rtl) {
            return parley;
        }
        let ink_end = slots.iter().filter(|s| !s.blank).map(|s| s.text_range.end).max().unwrap_or(0);
        let hung: f32 = slots.iter().filter(|s| s.blank && s.text_range.start >= ink_end).map(|s| s.advance - s.growth).sum();
        hung.max(parley)
    }

    /// The width the line may fill: its area slot's, else the box's.
    fn line_avail(&self, f: &LineFrame) -> Option<f32> {
        f.slot.map(|s| s.width).or(self.avail)
    }

    /// The length a justified line `f` fills: its available width, less the first-line indent on
    /// a paragraph's first line, which starts that far in, and with the punctuation that hangs off it.
    fn justify_avail(&self, f: &LineFrame) -> f32 {
        self.line_avail(f).unwrap_or(0.0) + f.hang.0 + f.hang.1 - if f.index == 0 { self.first_indent } else { 0.0 }
    }

    /// Where line `index` of `nlines` goes, advancing `flow` past it; `None` if a box clips it.
    pub(super) fn frame_line(&self, line: &Line<'_>, index: usize, nlines: usize, rtl: bool, slot: Option<Slot>, flow: &mut Flow) -> Option<LineFrame> {
        let env = self.env;
        let LineMetrics { ascent, descent, leading } = line_metrics(line, env.styles, &self.ps, env.k, self.first_style(), env.vertical);
        let (box_x, box_y, box_w, box_h) = env.box_rect;
        let baseline = match (slot, flow.prev_baseline) {
            (Some(s), _) => s.baseline,
            // The first column's right edge touches the box's right edge.
            // (In vertical type the ascent is half the column width.)
            (None, None) if env.is_box && env.vertical => -(box_x + box_w) + ascent,
            // The top of the tallest ascender (height of 'd') touches the box top, not the
            // font's hhea ascent. See `first_line_height` for a font without a 'd'.
            (None, None) if env.is_box => box_y + first_ascent(line).unwrap_or(ascent),
            (None, None) => 0.0,
            (None, Some(b)) => b + leading + flow.pending_space,
        };
        flow.pending_space = 0.0;
        // Photoshop keeps a horizontal line whose baseline is inside the box and lets
        // its descenders hang below the bottom edge (#1317: three 35 pt lines in a
        // 91.3 pt box, the last baseline at 88). Requiring the descent to fit dropped
        // that line.
        // Photoshop keeps a horizontal line whose baseline is inside the box and lets its
        // descenders hang below the bottom edge (#1317: three 35 pt lines in a 91.3 pt box, the
        // last baseline at 88). Requiring the descent to fit dropped that line.
        let overflow = if env.vertical { baseline + descent > -box_x + 0.5 } else { baseline > box_y + box_h + 0.5 };
        if env.is_box && overflow {
            return None;
        }
        flow.prev_baseline = Some(baseline);
        Some(LineFrame { index, last: index + 1 == nlines, rtl, slot, baseline, ascent, descent, hang: (0.0, 0.0) })
    }

    /// How far the marks at the left and right ends of `line` hang outside the text edge (px): the
    /// spacing in `kern_px` after a mark is part of it, that before it is the letter's.
    fn punctuation_hang(&self, line: &Line<'_>, f: &LineFrame, slots: &[KernSlot], kern_px: &[f32], hangs: &[bool]) -> (f32, f32) {
        if !self.hangs_punctuation() {
            return (0.0, 0.0);
        }
        // What stands at an edge: not trailing whitespace, nor our own characters without width.
        let shown = |j: &usize| {
            slots.get(*j).zip(hangs.get(*j)).is_some_and(|(s, &trailing)| {
                !trailing
                    && super::hanging::stands(self.text_of(s.text_range.clone()), s.advance)
                    && s.start >= self.prefix.len()
                    && !self.is_hidden_soft_hyphen(&s.text_range)
            })
        };
        let first = (0..slots.len()).find(shown);
        let last = (0..slots.len()).rfind(shown);
        let hang = |j: Option<usize>| {
            let Some((s, kern)) = j.and_then(|j| slots.get(j).zip(kern_px.get(j))) else { return 0.0 };
            // A mark set against the paragraph's direction gets no room from line breaking.
            if s.rtl != f.rtl {
                return 0.0;
            }
            let hang = ((s.advance + kern) * self.hang_share(s.text_range.clone())).max(0.0);
            self.env.whole_pixel.map_or(hang, |px| round_to(hang, px))
        };
        let (mut left, mut right) = (hang(first), hang(last));
        if first == last {
            // A mark alone on its line hangs off the edge `line_start` sets the line against.
            match self.ps.align {
                TextAlign::Center => (left, right) = (0.0, 0.0),
                TextAlign::JustifyCenter if f.last => (left, right) = (0.0, 0.0),
                TextAlign::Left => right = 0.0,
                TextAlign::Right => left = 0.0,
                TextAlign::JustifyRight if f.last => left = 0.0,
                _ => *(if f.rtl { &mut left } else { &mut right }) = 0.0,
            }
        }
        if !self.hangs_leading_mark() || line.break_reason() == parley::BreakReason::Emergency {
            *(if f.rtl { &mut right } else { &mut left }) = 0.0;
        }
        (left, right)
    }

    /// Appends one line's clusters, glyphs, decorations and `LineInfo` to `out`. `limits`: its spacing may move to the
    /// paragraph's minimum and maximum (`Para::fits_to_limits`).
    pub(super) fn place_line(&self, optical: &mut crate::optical::Cache, out: &mut TextLayout, line: &Line<'_>, f: &LineFrame, limits: bool) {
        let env = self.env;
        let m = *line.metrics();
        let slots = collect_kern_slots(line, self);
        let mut kern_px = self.kerning(optical, &slots);
        for (kern, slot) in kern_px.iter_mut().zip(&slots) {
            *kern += slot.tsume.kern;
        }
        let hangs = hanging_slots(&slots);
        let f = &LineFrame { hang: self.punctuation_hang(line, f, &slots, &kern_px, &hangs), ..*f };
        let justified = matches!(self.ps.align, TextAlign::JustifyLeft | TextAlign::JustifyCenter | TextAlign::JustifyRight | TextAlign::JustifyAll);
        // Justified lines fill their width, except a paragraph's last unless it is Justify All.
        let fills_width = env.wraps && justified && (!f.last || self.ps.align == TextAlign::JustifyAll);
        // Measure the kerning before rounding and tab stops also write to kern_px. A
        // tab absorbs the spacing before it. The list marker has its own fixed indent.
        let kerning = if fills_width && !f.last {
            slots
                .iter()
                .zip(&hangs)
                .zip(&kern_px)
                .rev()
                .filter(|&((_, hang), _)| !hang)
                .take_while(|((s, _), _)| !s.tab)
                .filter(|((s, _), _)| s.start >= self.lead())
                .map(|(_, k)| k)
                .sum()
        } else {
            0.0
        };
        let Fitted { x_scale, squeezed, letters } =
            if limits { self.fit_to_limits(line, f, &slots, &mut kern_px, &hangs, fills_width) } else { Fitted::default() };
        let fills_width = fills_width || squeezed;
        let (mut exact_kern, mut unjustified) = (None, None);
        if let Some(px) = env.whole_pixel {
            if fills_width {
                exact_kern = Some(kern_px.clone());
            } else if env.wraps {
                unjustified = Some((kern_px.clone(), px));
            }
            // Rounding each spacing would lose a letter's share below half a pixel to the word spaces.
            let rounding = match (fills_width, letters) {
                (_, true) => Rounding::Positions,
                (true, false) => Rounding::FillsWidth,
                (false, false) => Rounding::Spacing,
            };
            // Only the stretch the word spaces received can be taken back from them.
            let stretch = if kerning > 0.0 { self.stretched_spaces(line, &slots) } else { Vec::new() };
            let recoverable = kerning.min(stretch.iter().zip(&hangs).filter(|(_, hang)| !**hang).map(|(stretch, _)| stretch).sum());
            self.whole_pixel_spacing(&slots, &mut kern_px, px, rounding, recoverable, &stretch);
            self.hold_list_indent(&slots, &mut kern_px);
        }
        let (trailing_tabs, trailing_growth) = self.apply_tab_stops(&slots, &mut kern_px, exact_kern.as_deref(), f.index);
        if let Some((exact, px)) = unjustified {
            // The line was broken on its exact advances: where rounding each spacing outgrows the
            // width it was wrapped to, round pen positions so it ends at its exact extent.
            // What a mark takes up changed with the spacing, so the room is measured with its new hang.
            let rounded = LineFrame { hang: self.punctuation_hang(line, f, &slots, &kern_px, &hangs), ..*f };
            if LineSpan::new(&slots, &kern_px, &hangs).width > self.justify_avail(&rounded) + 1e-3 {
                kern_px.clone_from(&exact);
                self.whole_pixel_spacing(&slots, &mut kern_px, px, Rounding::Positions, 0.0, &[]);
                // Rounding the pen after the marker would take its width off the item's indent.
                self.hold_list_indent(&slots, &mut kern_px);
                self.apply_tab_stops(&slots, &mut kern_px, Some(&exact), f.index);
            }
        }
        // Rounding the spacing changed what a mark takes up.
        let f = &LineFrame { hang: self.punctuation_hang(line, f, &slots, &kern_px, &hangs), ..*f };
        if env.wraps && justified {
            self.fill_justified_line(line, f, &slots, &mut kern_px, &hangs, Kerned { kerning, exact: exact_kern.as_deref() });
        }
        let span = LineSpan::new(&slots, &kern_px, &hangs);
        // Text on a path keeps parley's measure of its trailing whitespace, and without an end to
        // the path it is aligned without the growth.
        let (lead, width, placed) = if env.on_path {
            let adv = m.advance - Self::trailing_blank(&slots, m.trailing_whitespace);
            let kerned = adv + kern_px.iter().sum::<f32>() - trailing_tabs;
            let width = kerned + slots.iter().map(|s| s.growth).sum::<f32>() - trailing_growth;
            (0.0, width, if env.path_range.is_some() { width } else { kerned })
        } else {
            (span.lead, span.width, span.width)
        };
        // The text between the hanging marks is what is aligned.
        let x0 = self.line_start(f, placed - f.hang.0 - f.hang.1, span.kerning) - f.hang.0;
        let dx = x0 - lead - m.offset;
        let lc = LineCtx { dx, baseline: f.baseline, slots: &slots, kern_px: &kern_px, line_index: out.lines.len(), x_scale };
        let (g0, c0, d0) = (out.glyphs.len(), out.clusters.len(), out.decorations.len());
        let mut state = LineState {
            cursors: kern_cursors(line, &slots),
            seen_runs: Vec::new(),
            vinfo: Vec::new(),
            trims: Vec::new(),
            extra: 0.0,
            owners: Owners::default(),
            content_x: None,
        };
        for item in line.items() {
            if let PositionedLayoutItem::GlyphRun(gr) = item {
                self.emit_run(out, &lc, &mut state, &gr);
            }
        }
        // What is added after this point, over `width`; an extreme horizontal scale has no such sum.
        let emitted = state.extra;
        let added = |extra: f32| if (extra - emitted).is_finite() { extra - emitted } else { 0.0 };
        if env.vertical {
            let tsume: Vec<f32> = state.owners.clusters.iter().map(|&slot| slots.get(slot).map_or(0.0, |s| s.tsume.cut)).collect();
            state.extra -= squeeze_punctuation(env.text, &mut out.clusters[c0..], &mut out.glyphs[g0..], env.whole_pixel, &tsume);
        }
        for (glyph, trim) in out.glyphs[g0..].iter_mut().zip(&state.trims) {
            glyph.x -= trim;
        }
        let extra_before = state.extra;
        let slack = self.justify_avail(f) - (width + added(state.extra));
        if env.wraps && f.last && self.ps.align == TextAlign::JustifyAll {
            let at = (c0, g0, d0);
            let mark = |c: &ClusterInfo| env.text.get(c.range.clone()).is_some_and(|t| super::hanging::hang_share(t) > 0.0);
            let placed = &out.clusters[c0..];
            let held = (
                if f.hang.0 > 0.0 { placed.iter().position(mark).map_or(0, |i| i + 1) } else { 0 },
                if f.hang.1 > 0.0 { placed.iter().rposition(mark).map_or(0, |i| placed.len() - i) } else { 0 },
            );
            if !only_a_mark_behind_tab(&state.owners.clusters, &slots, &hangs, held, f.rtl) {
                state.extra += justify_last(out, at, &state.owners, env.vertical, slack, env.whole_pixel, (&slots, &hangs, held));
            }
        }
        // A line a forced line break (Shift+Return) ends is justified like the paragraph's other
        // lines, as in Photoshop; parley leaves a line ending in a newline unjustified.
        if env.wraps && justified && !f.last && self.text_of(line.text_range()).ends_with('\n') {
            state.extra += justify_spaces(out, (c0, g0, d0), &state.owners, env.vertical, slack, env.text);
        }
        let justified_added = state.extra - extra_before;
        self.follow_justified_text(&mut out.glyphs[g0..], &mut out.decorations[d0..], &state.owners, &slots, env.vertical, justified_added);
        // Parley start-aligns lines it leaves unjustified, placing an RTL line at the right edge;
        // once justification stretches it, pull its start back to the box's left edge so it fills
        // the box instead of overflowing past the right edge.
        let rtl_shift = if f.rtl && justified_added > 0.0 {
            let shift = self.line_left(f) - f.hang.0 - x0;
            shift_line(out, (c0, g0, d0), env.vertical, shift);
            shift
        } else {
            0.0
        };
        if env.vertical {
            rotate_to_text_space(&mut out.glyphs[g0..], &state.vinfo, f.baseline);
        }
        let lr = line.text_range();
        let x0 = x0 + rtl_shift;
        out.lines.push(LineInfo {
            range: self.map_offset(lr.start)..self.map_offset(lr.end).min(self.content_end),
            baseline: f.baseline,
            x0,
            x1: x0 + width + added(state.extra),
            ascent: f.ascent,
            descent: f.descent,
            paragraph: self.index,
            empty_caret_x: if self.start == self.content_end { state.content_x } else { None },
        });
    }

    /// Emits one glyph run of the line: its face, clusters (once per shaping run), glyphs and
    /// decorations.
    fn emit_run(&self, out: &mut TextLayout, lc: &LineCtx<'_>, state: &mut LineState, gr: &GlyphRun<'_>) {
        let env = self.env;
        let run = gr.run();
        let si = gr.style().brush.0;
        let st = &env.styles[si as usize];
        let hs = effective_horizontal_scale(st);
        let synth = run.synthesis();
        let face = out.faces.len() as u32;
        out.faces.push(GlyphFace {
            font: run.font().clone(),
            coords: run.normalized_coords().to_vec(),
            size_px: run.font_size(),
            embolden: synthetic_bold(synth.embolden(), st.weight, run.font_attrs().weight.value()),
            skew_deg: synth.skew().unwrap_or(0.0),
        });
        let run_x0 = lc.dx + gr.offset() + state.extra;
        if !state.seen_runs.contains(&run.index()) {
            state.seen_runs.push(run.index());
            if let Some(x) = self.push_clusters(out, lc, run, run_x0, &mut state.owners.clusters) {
                state.content_x = Some(x);
            }
        }
        let first_glyph = state.owners.glyphs.len();
        self.push_glyphs(out, lc, state, gr, face, hs);
        let span = RunSpan { x0: run_x0, x1: lc.dx + gr.offset() + gr.advance() + state.extra, style: si };
        let d = out.decorations.len();
        push_decorations(out, env.vertical, gr, lc.baseline, st.baseline_shift_pt * env.k, &span);
        // The run's decorations reach from its first glyph's character to its last's, and on over
        // the characters a ligature took in without a glyph of their own.
        let glyph_slots = &state.owners.glyphs[first_glyph..];
        let cursor = state.cursors.iter().find(|c| c.run == run.index());
        let last = glyph_slots.iter().flatten().last().map(|&slot| {
            let mut slot = slot;
            while lc.slots.get(slot + 1).is_some_and(|s| s.run == run.index()) && cursor.is_some_and(|c| !c.glyph_slot.contains(&(slot + 1))) {
                slot += 1;
            }
            slot
        });
        let ends = glyph_slots.iter().flatten().next().copied().zip(last);
        state.owners.decorations.extend(std::iter::repeat_n(ends, out.decorations.len() - d));
    }

    /// Moves a right-to-left list marker by `added`, what justification added to the line: the
    /// marker sits after the text's visual end, which moved that far. Left to right it stays
    /// before the text, which starts where it did. The ends of the underlines and strikethroughs
    /// that end or start under the marker move with it; `Stretch` moved the others already.
    fn follow_justified_text(
        &self,
        glyphs: &mut [PlacedGlyph],
        decorations: &mut [DecorationRect],
        owners: &Owners,
        slots: &[KernSlot],
        vertical: bool,
        added: f32,
    ) {
        if self.lead() == self.prefix.len() || self.prefix != RLM || added <= 0.0 || !added.is_finite() {
            return;
        }
        // The direction mark ends the line beyond the marker: it moves too, so a decoration that
        // reaches it still ends past the marker.
        let marker = 0..self.lead();
        let in_marker = |slot: usize| slots.get(slot).is_some_and(|s| marker.contains(&s.start));
        for (g, slot) in glyphs.iter_mut().zip(&owners.glyphs) {
            if slot.is_some_and(in_marker) {
                g.x += added;
            }
        }
        for (d, &ends) in decorations.iter_mut().zip(&owners.decorations) {
            let Some((first, last)) = ends else { continue };
            let (start, end) = if vertical { (&mut d.y0, &mut d.y1) } else { (&mut d.x0, &mut d.x1) };
            if in_marker(first) {
                *start += added;
            }
            if in_marker(last) {
                *end += added;
            }
        }
    }

    /// The caret clusters of a shaping run, with kerning and horizontal scale in their advances.
    /// Returns where the list marker's gap ends on the text's side, if it is in this run.
    fn push_clusters(&self, out: &mut TextLayout, lc: &LineCtx<'_>, run: &Run<'_, RunBrush>, run_x0: f32, owners: &mut Vec<usize>) -> Option<f32> {
        let mut content_x = None;
        let mut cx = run_x0;
        let base = lc.slots.iter().position(|s| s.run == run.index()).unwrap_or(0);
        let scales = cluster_scales(run, self.env.styles);
        for (ci, (c, &hs)) in run.visual_clusters().zip(&scales).enumerate() {
            let a = c.advance() * hs + lc.kern_px.get(base + ci).copied().unwrap_or(0.0);
            let r = c.text_range();
            // The text starts where the marker's gap ends: right of it left to right, left of it
            // right to left.
            if r.end == self.lead() && r.end > self.prefix.len() {
                content_x = Some(if c.is_rtl() { cx } else { cx + a });
            }
            if self.is_soft_hyphen(&r) {
                // The hyphen drawn where it ends the line belongs to the letter before it.
                let at = self.map_offset(r.start);
                if self.hyphens.end_width(at).is_some()
                    && let Some(owner) = out.clusters.last_mut().filter(|o| o.line == lc.line_index && o.range.end == at)
                {
                    owner.advance += a;
                }
            } else if r.end > self.lead() || self.lead() == 0 {
                out.clusters.push(ClusterInfo {
                    range: self.map_offset(r.start)..self.map_offset(r.end),
                    x: cx,
                    advance: a,
                    line: lc.line_index,
                    rtl: c.is_rtl(),
                });
                owners.push(base + ci);
            }
            cx += a;
        }
        content_x
    }

    /// The glyphs of one run, with the kerning of the clusters before each.
    fn push_glyphs(&self, out: &mut TextLayout, lc: &LineCtx<'_>, state: &mut LineState, gr: &GlyphRun<'_>, face: u32, hs: f32) {
        let run = gr.run();
        let rm = run.metrics();
        let vm = if self.env.vertical { Some(VMetrics::new(run.font(), run.normalized_coords(), run.font_size())) } else { None };
        let class = gr.style().brush.1;
        // Glyphs of the run's own characters (not substituted by `vert`).
        let plain: Vec<u32> = match (&vm, class) {
            (Some(v), 2) => self.text_of(run.text_range()).chars().filter_map(|c| v.cmap(c)).collect(),
            _ => Vec::new(),
        };
        let mut pen = gr.offset();
        // The character the last glyph belongs to, and the width of its glyphs so far.
        let mut drawn = (None, 0.0f32);
        let mut cursor = state.cursors.iter_mut().find(|c| c.run == run.index());
        for g in gr.glyphs() {
            let source_range = cursor.as_deref().and_then(|c| c.glyph_range.get(c.emitted)).cloned().unwrap_or_default();
            // Read before `before_glyph` moves the cursor; recorded only if the glyph is drawn.
            let own = cursor.as_deref().and_then(|c| c.glyph_slot.get(c.emitted)).copied();
            let mut slot = own;
            let mut tsume = slot.and_then(|slot| lc.slots.get(slot)).map_or(SlotTsume::default(), |s| s.tsume);
            // The shaper puts a character's letter spacing on its last glyph.
            if slot.is_some() && cursor.as_deref().and_then(|c| c.glyph_slot.get(c.emitted + 1)).copied() == slot {
                tsume = SlotTsume { before: tsume.before, ..Default::default() };
            }
            if let Some(c) = cursor.as_deref_mut() {
                c.before_glyph(lc.kern_px, &mut state.extra);
            }
            let mut id = g.id;
            let mut range = self.map_offset(source_range.start)..self.map_offset(source_range.end);
            let is_hyphen = self.is_soft_hyphen(&source_range);
            if is_hyphen {
                // A soft hyphen draws a hyphen where it ends the line, and nothing elsewhere. The
                // hyphen belongs to the character before it: it moves with that cluster when the
                // line is stretched, as the soft hyphen's own slot has no cluster.
                let hyphen =
                    self.hyphens.end_width(range.start).and_then(|_| super::hyphen::hyphen_glyph(run.font(), run.normalized_coords(), run.font_size()));
                // The line's clusters are the last ones of `out.clusters`, one owner slot each.
                let line_start = out.clusters.len().saturating_sub(state.owners.clusters.len());
                let owner = out
                    .clusters
                    .iter()
                    .enumerate()
                    .rev()
                    .take_while(|(_, c)| c.line == lc.line_index)
                    .find(|(_, c)| c.range.end == range.start)
                    .map(|(i, c)| (c.range.clone(), i.checked_sub(line_start).and_then(|i| state.owners.clusters.get(i)).copied()));
                match (hyphen, owner) {
                    (Some((gid, _)), Some((owner, owner_slot))) => {
                        (id, range) = (gid, owner);
                        slot = owner_slot;
                    }
                    _ => {
                        state.extra += g.advance * (hs - 1.0);
                        pen += g.advance;
                        continue;
                    }
                }
            }
            // Under upright letters the hyphen is turned, its stroke centred under the last letter.
            // Letters turned along the column share their baseline with it. A hyphen set upright
            // after such a letter (its own class is the soft hyphen's, not the letter's, as with a
            // turned halfwidth letter in an upright run) turns with the letter too.
            let owner_turned = is_hyphen && state.vinfo.last().is_some_and(|v| !v.upright);
            let turned = if is_hyphen && class == VClass::Upright as u8 && !owner_turned {
                vm.as_ref().map(|v| (v, last_letter_middle(out, &state.vinfo, self.env.styles)))
            } else {
                None
            };
            let turned = turned.map(|(v, letter)| {
                let stretch = self.env.styles.get(gr.style().brush.0 as usize).map_or(1.0, |s| s.vertical_scale);
                v.ink_middle(id).unwrap_or(0.0) * if stretch > 0.0 { stretch } else { 1.0 } - letter
            });
            // The list marker keeps its width. A character's kerning holds what the factor changes its whole width by;
            // between its glyphs, such as a letter and its accent, the factor applies here.
            let x_scale = if source_range.start < self.lead() { 1.0 } else { lc.x_scale };
            if own.is_none() || drawn.0 != own {
                drawn = (own, 0.0);
            }
            // The shaper's offset of an accent from its letter is as wide as the glyphs are drawn.
            let offset = g.x * hs;
            let within = (drawn.1 + offset) * (x_scale - 1.0);
            drawn.1 += g.advance * hs;
            out.glyphs.push(PlacedGlyph {
                face,
                id,
                x: lc.dx + pen + offset + within + state.extra,
                y: lc.baseline + g.y,
                style: gr.style().brush.0,
                orient: GlyphOrient::Horizontal,
                x_scale,
                line_center: None,
            });
            out.glyph_ranges.push(range);
            state.owners.glyphs.push(slot);
            // Glyph scaling stretches what tsume left of the blank before the ink, too.
            let trim = tsume.before * x_scale;
            state.trims.push(self.env.whole_pixel.map_or(trim, |px| round_to(trim, px)));
            if let Some(v) = &vm {
                let upright = turned.is_none() && !owner_turned && (class == 1 || (class == 2 && !plain.contains(&g.id)));
                state.vinfo.push(VGlyph {
                    upright,
                    advance: g.advance * hs + tsume.kern,
                    cut: tsume.cut,
                    trim: tsume.before,
                    origin: if upright { v.origin(g.id) } else { 0.0 },
                    // Rotated text is centred on the column: its baseline sits
                    // (ascent − descent) / 2 from the centre line.
                    centre: turned.unwrap_or((rm.ascent - rm.descent) * 0.5),
                });
            }
            // The runs after this one start where the glyphs' advances end, so what those lack goes with the line.
            state.extra += g.advance * (hs - 1.0) + tsume.unseen * hs;
            pen += g.advance;
        }
        if let Some(c) = cursor {
            c.after_run(lc.slots, lc.kern_px, &mut state.extra);
        }
    }
}
