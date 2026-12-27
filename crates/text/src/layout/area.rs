use photocraft_doc::text::{FontBaseline, LeadingReference};

use super::{CharStyle, Env, Layout, ParagraphStyle, PositionedLayoutItem, RunBrush, Slot};

/// A line's ascent, descent and leading (px); for area type, the largest over a paragraph.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LineMetrics {
    pub(super) ascent: f32,
    pub(super) descent: f32,
    pub(super) leading: f32,
    /// How far above the baseline Top-to-Top leading takes the line's top to be (see
    /// [`super::style::leading_top`]). Only set for a layer that uses it ([`super::Env::top_to_top`]).
    pub(super) top: f32,
    /// The leading a Top-to-Top line below this one keeps from its top: `leading`, except that auto
    /// leading counts from the type size of superscript, not its drawn size (measured, #31473).
    pub(super) below: f32,
}

/// Most line-breaking passes area type makes for one paragraph, over all its plans for one
/// hyphenation (each span left empty for a word that doesn't fit costs a pass); each hyphenation
/// pass of the paragraph starts the count again, and a break for a hyphen's room doesn't count.
/// Past it, words overflow their spans.
pub(super) const MAX_AREA_PASSES: usize = 32;

/// What bounds and narrows the passes of [`break_area`].
#[derive(Clone, Copy)]
pub(super) struct AreaPasses<'a> {
    /// Passes left, shared by the paragraph's calls for one hyphenation.
    pub(super) budget: &'a std::cell::Cell<usize>,
    /// Lines broken narrower than their span, for the hyphen that ends them: each line's index
    /// and the advance (shaped px) taken off.
    pub(super) tight: &'a [(usize, f32)],
}

/// The advance taken off line `line`'s width by `tight` (each a line's index and an advance).
pub(super) fn tight_room(tight: &[(usize, f32)], line: usize) -> f32 {
    tight.iter().find(|t| t.0 == line).map_or(0.0, |t| t.1)
}

/// Most rows one area paragraph is planned on.
const MAX_AREA_ROWS: usize = 4096;

#[cfg(test)]
thread_local! {
    /// Area line-breaking passes made on this thread, for tests.
    pub(crate) static AREA_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rows an area paragraph's lines go on: baselines from `next` down, one leading apart,
/// each with its spans left to right. They don't depend on the text, so they are found once
/// (lazily) and shared by every pass.
struct AreaRows<'a> {
    area: &'a crate::area::AreaShape,
    m: LineMetrics,
    min_width: f32,
    /// Where the search for the next row starts.
    next: f32,
    rows: Vec<(f32, Vec<(f32, f32)>)>,
    done: bool,
}

impl AreaRows<'_> {
    /// Row `i`: its baseline and spans; `None` past the shape.
    fn get(&mut self, i: usize) -> Option<&(f32, Vec<(f32, f32)>)> {
        while self.rows.len() <= i && !self.done {
            match self.area.next_row(self.next, self.m.ascent, self.m.descent, self.min_width) {
                Some((b, spans)) if self.rows.len() < MAX_AREA_ROWS => {
                    self.next = b + self.m.leading;
                    self.rows.push((b, spans));
                }
                _ => self.done = true,
            }
        }
        self.rows.get(i)
    }

    /// The first span, from span `span` of row `row` on, that leaves at least `width` once
    /// `inset` (the paragraph's indents) is taken off: its row and span.
    fn first_fit(&mut self, row: usize, span: usize, width: f32, inset: f32) -> Option<(usize, usize)> {
        let (mut r, mut first) = (row, span);
        while let Some((_, spans)) = self.get(r) {
            if let Some(j) = spans.iter().skip(first).position(|&(x0, x1)| x1 - x0 - inset + 0.5 >= width) {
                return Some((r, first + j));
            }
            r += 1;
            first = 0;
        }
        None
    }
}

/// A line wider than the span it fell in, that a later span can hold: the line's index in the
/// paragraph, where its text starts, and its width.
#[derive(Clone, Copy, Debug)]
struct Need {
    line: usize,
    start: usize,
    width: f32,
}

/// Breaks one paragraph of area type a line at a time, each line as wide as the next span the
/// shape leaves (rows from `from` down, spans left to right). Returns each line's slot and
/// whether text was left over because the shape ran out (hidden, like box overflow).
///
/// A span too narrow for the word that would start it (the narrow top of an ellipse) is left
/// empty and the word goes to the first later span that holds it, as Photoshop does. A word no
/// later span holds but another span of the shape would means the shape is full: it and the rest are
/// hidden. Only a word no span holds overflows its span. Parley doesn't report a line's
/// trailing whitespace while breaking, so overflowing lines are found after a pass and the
/// paragraph broken again; `passes.budget` (shared by the paragraph's calls for one hyphenation,
/// and refilled for each hyphenation pass) bounds the passes.
///
/// Horizontal scale applies after shaping, so each line breaks at its span width divided by
/// `scale`; widths compared with spans are the scaled ones.
#[allow(clippy::too_many_arguments)]
pub(super) fn break_area(
    layout: &mut Layout<RunBrush>,
    area: &crate::area::AreaShape,
    from: f32,
    m: LineMetrics,
    indents: (f32, f32),
    min_width: f32,
    scale: f32,
    passes: AreaPasses<'_>,
) -> (Vec<Slot>, bool) {
    let AreaPasses { budget, tight } = passes;
    let inset = indents.0 + indents.1;
    let mut rows = AreaRows { area, m, min_width, next: from, rows: Vec::new(), done: false };
    // Every row of the shape from its top, whatever paragraph came before (found lazily).
    let mut shape_rows = AreaRows { area, m, min_width, next: area.bounds[1], rows: Vec::new(), done: false };
    let mut needs: Vec<Need> = Vec::new();
    loop {
        let (slots, overflow) = break_area_pass(layout, &mut rows, inset, scale, &needs, tight);
        budget.set(budget.get().saturating_sub(1));
        // Each line's text start and scaled width without its trailing whitespace.
        let lines: Vec<(usize, f32)> = layout
            .lines()
            .map(|l| {
                let lm = l.metrics();
                (l.text_range().start, (lm.advance - lm.trailing_whitespace) * scale)
            })
            .collect();
        // A line still wider than its span that some span of the shape would hold: the shape ran
        // out of room for it (the narrow bottom of a full bubble). It and the rest are hidden, as
        // overflow; only a word no span holds overflows its span.
        let mut ran_out = |slots: Vec<Slot>, overflow: bool| match lines
            .iter()
            .zip(&slots)
            .position(|(&(_, width), s)| width > s.width + 0.5 && shape_rows.first_fit(0, 0, width, inset).is_some())
        {
            Some(li) => (slots.into_iter().take(li).collect(), true),
            None => (slots, overflow),
        };
        if budget.get() == 0 {
            return ran_out(slots, overflow);
        }
        // A line that now starts elsewhere (an earlier line changed) no longer needs its span.
        let kept = needs.len();
        needs.retain(|n| lines.get(n.line).is_some_and(|l| l.0 == n.start));
        if needs.len() != kept {
            continue;
        }
        let mut new = None;
        for (li, (&(start, width), s)) in lines.iter().zip(&slots).enumerate() {
            if width > s.width + 0.5 && !needs.iter().any(|n| n.line == li) && rows.first_fit(s.row, s.span + 1, width, inset).is_some() {
                new = Some(Need { line: li, start, width });
                break;
            }
        }
        if let Some(n) = new {
            needs.push(n);
            continue;
        }
        return ran_out(slots, overflow);
    }
}

/// One pass of [`break_area`]: each line in the next span, skipping spans too narrow for a
/// line in `needs` when a later span holds it, and each line in `tight` broken narrower.
fn break_area_pass(
    layout: &mut Layout<RunBrush>,
    rows: &mut AreaRows<'_>,
    inset: f32,
    scale: f32,
    needs: &[Need],
    tight: &[(usize, f32)],
) -> (Vec<Slot>, bool) {
    #[cfg(test)]
    AREA_PASSES.with(|c| c.set(c.get() + 1));
    let mut slots: Vec<Slot> = Vec::new();
    let mut br = layout.break_lines();
    // Per-line widths below are never wider than this, as parley requires.
    br.state_mut().set_layout_max_advance(f32::INFINITY);
    let (mut row, mut span) = (0, 0);
    let mut overflow = false;
    while !br.is_done() {
        let Some((baseline, spans)) = rows.get(row) else {
            overflow = true;
            break;
        };
        let baseline = *baseline;
        let Some(&(x0, x1)) = spans.get(span) else {
            row += 1;
            span = 0;
            continue;
        };
        let width = (x1 - x0 - inset).max(1.0);
        // A line known to be too wide here moves on to the first span that holds it.
        if let Some(w) = needs.iter().find(|n| n.line == slots.len()).map(|n| n.width)
            && w > width + 0.5
            && let Some((r, j)) = rows.first_fit(row, span + 1, w, inset)
        {
            (row, span) = (r, j);
            continue;
        }
        br.state_mut().set_line_max_advance((width / scale - tight_room(tight, slots.len())).max(0.0));
        if br.break_next().is_none() {
            break;
        }
        // Parley aligns each line within the width it was broken at.
        br.set_prior_line_width(width / scale);
        slots.push(Slot { baseline, x: x0, width, row, span });
        span += 1;
    }
    br.finish();
    (slots, overflow)
}

/// One laid-out line's ascent, descent and leading, as the line loop stacks it. `fallback` is
/// the paragraph's first style, used for a line with no glyph runs; `own` the style such a line has
/// itself, for its Top-to-Top leading.
pub(super) fn line_metrics(
    line: &parley::Line<'_, RunBrush>,
    styles: &[CharStyle],
    ps: &ParagraphStyle,
    k: f32,
    (fallback, own): (&CharStyle, &CharStyle),
    env: &Env<'_>,
) -> LineMetrics {
    let vertical = env.vertical;
    let first_px = fallback.size_pt * k;
    let m = line.metrics();
    // Largest leading among the glyph runs, and half the largest em (a vertical column's half width).
    let mut leading = 0.0f32;
    let (mut half, mut below) = (0.0f32, 0.0f32);
    let top_to_top = ps.leading_reference == LeadingReference::TopToTop;
    // What Top-to-Top leading counts a style by: columns by the size they are drawn at.
    let type_px = |st: &CharStyle| if vertical { st.size_pt * k } else { super::style::type_size(st) * k };
    for item in line.items() {
        if let PositionedLayoutItem::GlyphRun(gr) = item {
            let px = gr.run().font_size();
            half = half.max(px * 0.5);
            let st = styles.get(gr.style().brush.0 as usize);
            let stated = st.and_then(|st| st.leading_pt).map(|l| l * k);
            leading = leading.max(stated.unwrap_or(ps.auto_leading * px));
            // Only measured for superscript of horizontal type.
            let superscript = top_to_top && !vertical && st.is_some_and(|st| st.baseline == FontBaseline::Superscript);
            below = below.max(stated.unwrap_or(ps.auto_leading * if superscript { px / super::style::SCRIPT_SIZE } else { px }));
        }
    }
    if leading == 0.0 {
        leading = fallback.leading_pt.map_or(ps.auto_leading * first_px, |l| l * k);
    }
    if half == 0.0 {
        below = own.leading_pt.map_or(ps.auto_leading * type_px(own), |l| l * k);
    }
    let (ascent, descent) = if vertical {
        let empty_px = if top_to_top { type_px(own) } else { first_px };
        let h = if half > 0.0 { half } else { empty_px * 0.5 };
        (h, h)
    } else if m.ascent > 0.0 || m.descent > 0.0 {
        (m.ascent, m.descent)
    } else {
        (first_px * 0.8, first_px * 0.2)
    };
    let top = match (env.top_to_top, vertical) {
        (false, _) => 0.0,
        // A column's leading runs from right edge to right edge, as wide as it is drawn: the first
        // one touches the box with that width.
        (true, true) => ascent,
        (true, false) => super::style::leading_top(line, styles, k).unwrap_or(type_px(own) * super::style::DEFAULT_TOP_EM),
    };
    LineMetrics { ascent, descent, leading, top, below }
}

/// Largest ascent, descent and leading over the lines of a broken paragraph, by
/// [`line_metrics`], so an area paragraph's rows are planned with the metrics it is stacked with.
pub(super) fn area_metrics(layout: &Layout<RunBrush>, para: &super::shaping::Para<'_>) -> LineMetrics {
    let metrics = |(i, line): (usize, parley::Line<'_, RunBrush>)| {
        let mut m = para.metrics(&line, i, layout.len());
        // An empty last line's own style is not the step of the rows above it.
        if i > 0 && !line.items().any(|item| matches!(item, PositionedLayoutItem::GlyphRun(_))) {
            m.below = 0.0;
        }
        m
    };
    let m = layout.lines().enumerate().map(metrics).fold(LineMetrics::default(), |a, b| LineMetrics {
        ascent: a.ascent.max(b.ascent),
        descent: a.descent.max(b.descent),
        leading: a.leading.max(b.leading),
        top: a.top.max(b.top),
        below: a.below.max(b.below),
    });
    // The rows of a shape are one leading apart, whichever the paragraph goes by.
    LineMetrics { leading: if para.ps.leading_reference == LeadingReference::TopToTop { m.below } else { m.leading }, ..m }
}
