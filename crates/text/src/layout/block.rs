//! Dynamic Text, Block layout: chooses where a box's lines break and sizes every line to span the
//! box, then lays each one out as ordinary type of that size.
//!
//! Nothing is stored for it: the layer keeps its text, its own sizes and [`DynamicText`], and the
//! lines are worked out whenever the layer is laid out, so typing or resizing the box refits it.

use std::collections::HashMap;

use icu_properties::{
    CodePointMapData,
    props::{GraphemeClusterBreak, LineBreak},
};
use photocraft_doc::text::{DynamicLayout, DynamicText, ListStyle, ParagraphRun, TextAlign, TextDirection, TextRun};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::{FontRef, MetadataProvider};

use super::style::ascender_height;
use super::{
    CharStyle, ClusterInfo, FORCED_LINE_BREAK, FontDb, GlyphFace, GlyphOrient, Layouter, Orientation, ParagraphStyle, Range, TextLayer, TextLayout, TextShape,
    cell_at, run_index_at, running_starts, split_paragraphs,
};

/// Sizes a line may take (pt), the range of the type size field.
const MIN_PT: f32 = 0.1;
const MAX_PT: f32 = 1296.0;
/// Longer text, or text with more paragraphs and forced breaks, is laid out as ordinary box type:
/// a fitted poster has a few lines, and every line costs a layout of its own.
const MAX_TEXT: usize = 32 * 1024;
const MAX_LINES: usize = 1024;
/// Up to this many words the breaks are balanced; a longer text fills its lines greedily.
const MAX_BALANCED_WORDS: usize = 256;
/// Most words on one line of a balanced break.
const MAX_LINE_WORDS: usize = 64;
/// Line widths tried between the longest word and the longest paragraph.
const WIDTH_STEPS: u16 = 32;
/// Layouts of each line: sizes with an optical size axis, or whole-pixel spacing, don't grow in
/// proportion, so a measured width corrects the size.
const PASSES: usize = 3;
/// A line is done once it is this close to its width (px).
const WIDTH_EPS: f32 = 0.05;
/// How far the block may reach past the box and still fit (px).
const HEIGHT_EPS: f32 = 0.5;
/// Shortest line a break may make, as a share of the width aimed at (a paragraph's last line and
/// a lone word excepted).
const MIN_LINE_SHARE: f32 = 0.35;
/// Widths of neighbouring lines earn contrast up to this ratio.
const MAX_CONTRAST: f32 = 3.0;
/// The gap between a line and the next one's ascenders at 0 % line spacing, as a share of the
/// line's height. Measured on the reference application.
const BASE_GAP: f32 = 0.11;

/// What a line takes up across its direction (px).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Extent {
    /// From the line's top (its ascenders; a column's right edge) to its baseline.
    top: f32,
    /// From its baseline to where the gap to the next line starts: 0 for horizontal type, whose
    /// descenders reach into the gap, half the width of a column.
    below: f32,
    /// From its baseline to the lowest ink, which ends the block.
    bottom: f32,
    /// The height line spacing is a share of.
    height: f32,
}

impl Extent {
    fn max(self, o: Self) -> Self {
        Self { top: self.top.max(o.top), below: self.below.max(o.below), bottom: self.bottom.max(o.bottom), height: self.height.max(o.height) }
    }

    fn scaled(self, s: f32) -> Self {
        Self { top: self.top * s, below: self.below * s, bottom: self.bottom * s, height: self.height * s }
    }
}

/// The box to fill, in line space: `x` and `width` along the lines, `y` and `height` across them.
#[derive(Clone, Copy, Debug)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// Whether the Block layout draws `t`; any other layer is laid out as ordinary type.
pub(crate) fn fits_block(t: &TextLayer) -> bool {
    Frame::of(t).is_some() && line_count(&t.text) <= MAX_LINES
}

/// The lines `text` has at least: its paragraphs and the breaks inside them.
fn line_count(text: &str) -> usize {
    split_paragraphs(text).len() + text.matches(hard_break).count()
}

/// A character that ends a line inside a paragraph: the forced line break, and Unicode's own.
fn hard_break(c: char) -> bool {
    c == FORCED_LINE_BREAK || matches!(CodePointMapData::<LineBreak>::new().get(c), LineBreak::MandatoryBreak | LineBreak::NextLine)
}

impl Frame {
    /// The box of a layer the Block layout applies to: its text box, or the rectangle around its
    /// shape. `None` for any other layer, which is laid out as ordinary type.
    fn of(t: &TextLayer) -> Option<Self> {
        if t.dynamic.is_none_or(|d| d.layout != DynamicLayout::Block) || t.text.is_empty() || t.text.len() > MAX_TEXT {
            return None;
        }
        let vertical = t.orientation == Orientation::Vertical;
        let frame = match &t.shape {
            // The first column stands at the box's right edge.
            TextShape::Box { x, y, width, height } if vertical => Self { x: *y, y: -(x + width), width: *height, height: *width },
            TextShape::Box { x, y, width, height } => Self { x: *x, y: *y, width: *width, height: *height },
            TextShape::Area { path } => {
                let [x0, y0, x1, y1] = crate::area::AreaShape::new(path, vertical)?.bounds;
                Self { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
            }
            TextShape::Point | TextShape::Path { .. } => return None,
        };
        let finite = [frame.x, frame.y, frame.width, frame.height].iter().all(|v| v.is_finite());
        finite.then(|| Self { width: frame.width.max(1.0), height: frame.height.max(1.0), ..frame })
    }
}

/// A word: text that stays on one line.
#[derive(Debug)]
struct Word {
    start: usize,
    /// Width of the spaces before it, and its own (px).
    lead: f32,
    width: f32,
    extent: Extent,
}

/// Text between two paragraph or forced line breaks; it starts on a line of its own.
#[derive(Debug)]
struct Segment {
    start: usize,
    end: usize,
    words: Vec<Word>,
    paragraph: usize,
    /// Whether it starts its paragraph.
    first: bool,
    /// The extent of its line when it has no words.
    empty: Extent,
}

/// Words `first..end` of a segment on one line.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    segment: usize,
    first: usize,
    end: usize,
}

/// A paragraph's style, its number in its list and its direction.
struct Paragraph {
    style: ParagraphStyle,
    number: u32,
    rtl: bool,
}

/// A layer's text split into segments, with what laying a line out needs.
struct Block<'a> {
    layer: &'a TextLayer,
    dynamic: DynamicText,
    k: f32,
    runs: Vec<TextRun>,
    run_starts: Vec<usize>,
    paragraphs: Vec<Paragraph>,
    segments: Vec<Segment>,
}

/// One line laid out on its own, and the scale of its type.
struct Placed {
    layout: TextLayout,
    scale: f32,
}

impl Placed {
    fn width(&self) -> f32 {
        self.layout.lines.first().map_or(0.0, |l| l.x1 - l.x0)
    }
}

impl Layouter {
    /// The Block layout of a Dynamic Text layer; `None` when it is ordinary type.
    pub(super) fn layout_block(&mut self, fonts: &mut FontDb, t: &TextLayer, dpi: f32) -> Option<TextLayout> {
        let frame = Frame::of(t)?;
        let block = self.measure_block(fonts, t, dpi)?;
        let rows = block.choose_rows(frame);
        Some(self.place_rows(fonts, &block, &rows, frame, dpi).0)
    }

    /// How far a Block layer's text reaches across its lines (px) when it keeps its line breaks,
    /// spans the box and has the spacing `dynamic`, however tall the box is. `None` when the
    /// layer is ordinary type.
    pub(crate) fn block_extent(&mut self, fonts: &mut FontDb, t: &TextLayer, dynamic: DynamicText, dpi: f32) -> Option<f32> {
        let frame = Frame::of(t)?;
        let mut block = self.measure_block(fonts, t, dpi)?;
        let rows = block.choose_rows(frame);
        block.dynamic = dynamic.normalized();
        Some(self.place_rows(fonts, &block, &rows, Frame { height: f32::MAX, ..frame }, dpi).1)
    }

    /// Splits the text into words measured at the layer's own sizes.
    fn measure_block<'a>(&mut self, fonts: &mut FontDb, t: &'a TextLayer, dpi: f32) -> Option<Block<'a>> {
        let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
        let mut runs = t.char_runs();
        for run in &mut runs {
            let s = &mut run.style;
            s.size_pt = if s.size_pt.is_finite() { s.size_pt.clamp(MIN_PT, MAX_PT) } else { CharStyle::default().size_pt };
        }
        let run_starts = running_starts(runs.iter().map(|r| r.len));
        let ranges = split_paragraphs(&t.text);
        if line_count(&t.text) > MAX_LINES {
            return None;
        }
        let point = TextLayer { text: t.text.clone(), runs: runs.clone(), paragraphs: t.paragraphs.clone(), ..line_layer(t) };
        let measured = self.layout(fonts, &point, dpi);
        let words = Words::new(&t.text, &measured);
        let mut segments = Vec::new();
        for (paragraph, range) in ranges.iter().enumerate() {
            let mut start = range.start;
            let text = paragraph_text(&t.text, range);
            for (i, (at, brk)) in text.match_indices(hard_break).chain([(text.len(), "")]).enumerate() {
                let end = range.start + at;
                segments.push(Segment { start, end, words: words.of(start..end), paragraph, first: i == 0, empty: words.empty_line(start) });
                start = end + brk.len();
            }
        }

        let paras = t.paragraph_runs();
        let para_starts = running_starts(paras.iter().map(|p| p.len));
        let styles: Vec<ParagraphStyle> =
            ranges.iter().map(|r| paras.get(run_index_at(&para_starts, r.start)).map(|p| p.style.clone()).unwrap_or_default()).collect();
        let numbers = photocraft_doc::text::list_numbers(&styles.iter().collect::<Vec<_>>());
        let paragraphs = styles.into_iter().zip(numbers).zip(&ranges).map(|((style, number), range)| {
            // The whole paragraph decides, not the words that land on a line.
            let rtl = match style.direction {
                TextDirection::Ltr => false,
                TextDirection::Rtl => true,
                TextDirection::Auto => t.orientation == Orientation::Horizontal && crate::digits::starts_rtl(paragraph_text(&t.text, range)),
            };
            Paragraph { style, number, rtl }
        });
        Some(Block { layer: t, dynamic: t.dynamic?.normalized(), k, runs, run_starts, paragraphs: paragraphs.collect(), segments })
    }

    /// Lays `rows` out at the sizes that fill `frame`, stacked from its top; also returns how far
    /// they reach across the lines.
    fn place_rows(&mut self, fonts: &mut FontDb, block: &Block<'_>, rows: &[Row], frame: Frame, dpi: f32) -> (TextLayout, f32) {
        // From the words' widths first, then from the widths the lines came out with.
        let mut scales: Vec<f32> = rows.iter().map(|&r| block.scale(r, block.width(r, block.dynamic.word_spacing), frame)).collect();
        let extents: Vec<Extent> = rows.iter().zip(&scales).map(|(&r, &s)| block.extent(r).scaled(s)).collect();
        let mut shrink = block.shrink(rows, &extents, frame);
        let mut placed: Vec<Placed> = Vec::new();
        for pass in 0..PASSES {
            placed = rows.iter().zip(&scales).map(|(&r, &s)| self.lay_row(fonts, block, r, s * shrink, dpi)).collect();
            if pass + 1 == PASSES {
                break;
            }
            for ((scale, p), &row) in scales.iter_mut().zip(&placed).zip(rows) {
                *scale = block.scale(row, p.width() / p.scale, frame);
            }
            let extents: Vec<Extent> = placed.iter().zip(&scales).zip(rows).map(|((p, s), &r)| block.placed_extent(r, p).scaled(s / p.scale)).collect();
            shrink = block.shrink(rows, &extents, frame);
            if placed.iter().zip(&scales).all(|(p, s)| ((s * shrink / p.scale - 1.0) * p.width()).abs() <= WIDTH_EPS) {
                break;
            }
        }
        let extents: Vec<Extent> = rows.iter().zip(&placed).map(|(&r, p)| block.placed_extent(r, p)).collect();
        let (baselines, height) = block.stack(rows, &extents, shrink);
        let mut out = TextLayout { px_per_pt: block.k, vertical: block.vertical(), ..Default::default() };
        for ((&row, p), baseline) in rows.iter().zip(placed).zip(baselines) {
            let (x, width) = block.span(row, frame);
            // A line narrower than its width (the block was shrunk, or it is empty) keeps to the
            // side its paragraph is aligned to.
            let free = width - p.width();
            let paragraph = block.paragraph(row);
            let x = match paragraph.style.align {
                TextAlign::Center | TextAlign::JustifyCenter => x + free / 2.0,
                TextAlign::Right | TextAlign::JustifyRight => x + free,
                TextAlign::JustifyLeft | TextAlign::JustifyAll if paragraph.rtl => x + free,
                _ => x,
            };
            out.fitted.extend(p.layout.styles.iter().map(|_| p.scale));
            append(&mut out, p.layout, block.segments[row.segment].paragraph, block.range(row).start, (x, frame.y + baseline));
        }
        (out, height)
    }

    /// One row as a layer of its own, its type scaled by `scale`.
    fn lay_row(&mut self, fonts: &mut FontDb, block: &Block<'_>, row: Row, scale: f32, dpi: f32) -> Placed {
        let range = block.range(row);
        let mut runs: Vec<TextRun> = block.runs_in(&range).map(|(len, style)| TextRun { len, style: scaled(style, scale) }).collect();
        if runs.is_empty() {
            let style = block.runs.get(run_index_at(&block.run_starts, range.start)).map(|r| scaled(&r.style, scale)).unwrap_or_default();
            runs.push(TextRun { len: 0, style });
        }
        let paragraph = block.paragraph(row);
        let list = paragraph.style.list.clone().filter(|_| block.starts_paragraph(row)).map(|l| ListStyle { start: paragraph.number, ..l });
        let direction = if paragraph.rtl { TextDirection::Rtl } else { TextDirection::Ltr };
        let style = ParagraphStyle { direction, list, ..Default::default() };
        let text = block.layer.text.get(range).unwrap_or("").to_string();
        let mut layer = TextLayer { paragraphs: vec![ParagraphRun { len: text.len(), style }], text, runs, ..line_layer(block.layer) };
        layer.sync_summary();
        let mut layout = self.layout(fonts, &layer, dpi);
        widen_spaces(&mut layout, &layer.text, block.dynamic.word_spacing);
        Placed { layout, scale }
    }
}

/// A paragraph's text without its break.
fn paragraph_text<'a>(text: &'a str, range: &Range<usize>) -> &'a str {
    text.get(range.clone()).unwrap_or("").trim_end_matches(['\r', '\n'])
}

/// Empty point text with the settings of `t` that every line of it shares.
fn line_layer(t: &TextLayer) -> TextLayer {
    TextLayer {
        font_family: t.font_family.clone(),
        color: t.color,
        transform: t.transform,
        orientation: t.orientation,
        antialias: t.antialias,
        fractional_widths: t.fractional_widths,
        ..Default::default()
    }
}

/// `s` with its lengths scaled; its other measures are shares of the size.
fn scaled(s: &CharStyle, scale: f32) -> CharStyle {
    let shift = s.baseline_shift_pt * scale;
    CharStyle {
        // A block shrunk to its box may go below the size field's range.
        size_pt: (s.size_pt * scale).clamp(MIN_PT / 100.0, MAX_PT),
        leading_pt: None,
        baseline_shift_pt: if shift.is_finite() { shift } else { 0.0 },
        ..s.clone()
    }
}

impl Block<'_> {
    fn vertical(&self) -> bool {
        self.layer.orientation == Orientation::Vertical
    }

    fn paragraph(&self, row: Row) -> &Paragraph {
        &self.paragraphs[self.segments[row.segment].paragraph]
    }

    fn starts_paragraph(&self, row: Row) -> bool {
        self.segments[row.segment].first && row.first == 0
    }

    /// The row's text. The spaces it breaks at stay at its end, where they are not drawn.
    fn range(&self, row: Row) -> Range<usize> {
        let s = &self.segments[row.segment];
        let word = |i: usize| s.words.get(i).map_or(s.end, |w| w.start);
        (if row.first == 0 { s.start } else { word(row.first) })..word(row.end)
    }

    /// The styles of the characters in `range`, each with how many bytes of it it covers.
    fn runs_in(&self, range: &Range<usize>) -> impl Iterator<Item = (usize, &CharStyle)> {
        let from = run_index_at(&self.run_starts, range.start);
        let runs = self.runs.iter().zip(&self.run_starts).skip(from).take_while(|(_, s)| **s < range.end);
        runs.filter_map(|(r, &s)| Some(((s + r.len).min(range.end).checked_sub(s.max(range.start))?, &r.style))).filter(|(len, _)| *len > 0)
    }

    fn words(&self, row: Row) -> &[Word] {
        self.segments[row.segment].words.get(row.first..row.end).unwrap_or(&[])
    }

    /// The row's width at the layer's own sizes, with word spaces `spacing` times as wide.
    fn width(&self, row: Row, spacing: f32) -> f32 {
        // Spaces before a segment's first word are drawn, the ones a line breaks at are not.
        let lead = |i: usize, w: &Word| match i {
            0 if row.first == 0 => w.lead,
            0 => 0.0,
            _ => w.lead * spacing,
        };
        self.words(row).iter().enumerate().map(|(i, w)| w.width + lead(i, w)).sum()
    }

    /// The row's extent at the layer's own sizes.
    fn extent(&self, row: Row) -> Extent {
        self.words(row).iter().map(|w| w.extent).reduce(Extent::max).unwrap_or(self.segments[row.segment].empty)
    }

    /// The extent of a row as it was laid out.
    fn placed_extent(&self, row: Row, p: &Placed) -> Extent {
        layout_extent(&p.layout).unwrap_or_else(|| self.extent(row).scaled(p.scale))
    }

    fn px(&self, pt: f32) -> f32 {
        if pt.is_finite() { pt * self.k } else { 0.0 }
    }

    /// Where the row starts and how wide it may be: the frame less the paragraph's indents.
    fn span(&self, row: Row, frame: Frame) -> (f32, f32) {
        let Paragraph { style, rtl, .. } = self.paragraph(row);
        let first = if self.starts_paragraph(row) { self.px(style.first_line_indent_pt) } else { 0.0 };
        let (start, end) = (self.px(style.start_indent_pt) + first, self.px(style.end_indent_pt));
        (frame.x + if *rtl { end } else { start }, (frame.width - start - end).max(1.0))
    }

    /// The scale at which a row `natural` px wide spans its width. A row without words keeps its
    /// size.
    fn scale(&self, row: Row, natural: f32, frame: Frame) -> f32 {
        if self.words(row).is_empty() || natural <= 0.0 || !natural.is_finite() {
            return 1.0;
        }
        let size = self.runs_in(&self.range(row)).map(|(_, s)| s.size_pt).fold(MIN_PT, f32::max);
        (self.span(row, frame).1 / natural).clamp(MIN_PT / size, MAX_PT / size)
    }

    /// Each row's baseline below the frame's top, and how far down the rows reach. `spacing`
    /// scales the space around paragraphs.
    fn stack(&self, rows: &[Row], extents: &[Extent], spacing: f32) -> (Vec<f32>, f32) {
        let gap = self.dynamic.line_spacing + if self.vertical() { 0.0 } else { BASE_GAP };
        let mut baselines = Vec::with_capacity(rows.len());
        let (mut at, mut bottom) = (0.0f32, 0.0f32);
        let mut above: Option<(Row, Extent)> = None;
        for (&row, &e) in rows.iter().zip(extents) {
            at += e.top;
            if let Some((last, prev)) = above {
                at += prev.below + gap * prev.height;
                if self.starts_paragraph(row) {
                    at += spacing * (self.px(self.paragraph(last).style.space_after_pt) + self.px(self.paragraph(row).style.space_before_pt));
                }
            }
            baselines.push(at);
            bottom = bottom.max(at + e.bottom);
            above = Some((row, e));
        }
        (baselines, bottom)
    }

    /// What all rows are scaled by so the block is no taller than the frame: at most 1.
    fn shrink(&self, rows: &[Row], extents: &[Extent], frame: Frame) -> f32 {
        let height = self.stack(rows, extents, 1.0).1;
        if height > frame.height + HEIGHT_EPS { frame.height / height } else { 1.0 }
    }

    /// The rows to fill `frame` with: of the breaks for [`WIDTH_STEPS`] line widths, the ones that
    /// make the tallest block the frame holds; when even the widest lines are too tall, those,
    /// which [`Self::shrink`] then makes smaller. Breaks into more than [`MAX_LINES`] rows are not
    /// tried, as the text itself may not have more lines. The breaks tried depend on the text alone, so a
    /// box sized to its block gets the same ones again.
    fn choose_rows(&self, frame: Frame) -> Vec<Row> {
        let widest_word = self.segments.iter().flat_map(|s| &s.words).map(|w| w.width).fold(1e-3f32, f32::max);
        let whole = |(segment, s): (usize, &Segment)| self.width(Row { segment, first: 0, end: s.words.len() }, 1.0);
        let widest = self.segments.iter().enumerate().map(whole).fold(widest_word, f32::max);
        let height = |rows: &[Row]| {
            let extents: Vec<Extent> = rows.iter().map(|&r| self.extent(r).scaled(self.scale(r, self.width(r, self.dynamic.word_spacing), frame))).collect();
            self.stack(rows, &extents, 1.0).1
        };
        let mut best = self.breaks(widest);
        let mut best_height = height(&best);
        if best_height > frame.height + HEIGHT_EPS || widest <= widest_word {
            return best;
        }
        let mut tried = best.clone();
        for step in 0..WIDTH_STEPS {
            let rows = self.breaks(widest_word * (widest / widest_word).powf(f32::from(step) / f32::from(WIDTH_STEPS)));
            // The rows are laid out one by one: breaks that make more than the line limit are not tried.
            if rows == tried || rows.len() > MAX_LINES {
                continue;
            }
            let h = height(&rows);
            if h <= frame.height + HEIGHT_EPS && h > best_height {
                (best, best_height) = (rows.clone(), h);
            }
            tried = rows;
        }
        best
    }

    /// Rows of about width `w` at the layer's own sizes, none wider unless it is a single word.
    fn breaks(&self, w: f32) -> Vec<Row> {
        // A line exactly as wide as `w` fits, whatever the sum of its words rounds to.
        let w = w * 1.0001;
        let words: usize = self.segments.iter().map(|s| s.words.len()).sum();
        let mut rows = Vec::new();
        for (segment, s) in self.segments.iter().enumerate() {
            let ends = if words > MAX_BALANCED_WORDS { greedy_breaks(s, w) } else { balanced_breaks(s, w) };
            let mut first = 0;
            for end in ends {
                rows.push(Row { segment, first, end });
                first = end;
            }
        }
        rows
    }
}

/// Fills each line up to `w`; returns where the lines end. Linear in the words.
fn greedy_breaks(s: &Segment, w: f32) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut width = 0.0f32;
    for (i, word) in s.words.iter().enumerate() {
        if i > 0 && width + word.lead + word.width > w {
            ends.push(i);
            width = word.width;
        } else {
            width += word.lead + word.width;
        }
    }
    ends.push(s.words.len());
    ends
}

/// Lines no wider than `w` that are close to it and alternate longer and shorter, so the block
/// mixes large and small lines; returns where the lines end. A line reaches at least
/// [`MIN_LINE_SHARE`] of `w`, except the last one and a full one; when no break of the text keeps
/// to that, any line of one word may be shorter.
///
/// The cheapest chain of lines by dynamic programming over (line end, words on the line): each
/// line costs ln²(width / w), and a change of width from one line to the next earns |ln ratio|.
fn balanced_breaks(s: &Segment, w: f32) -> Vec<usize> {
    const D: usize = MAX_LINE_WORDS;
    let n = s.words.len();
    if n == 0 {
        return vec![0];
    }
    // Where each word starts and ends on one endless line.
    let mut spans = Vec::with_capacity(n);
    let mut at = 0.0f32;
    for word in &s.words {
        spans.push((at + word.lead, at + word.lead + word.width));
        at += word.lead + word.width;
    }
    let width = |i: usize, j: usize| (spans[j - 1].1 - if i == 0 { 0.0 } else { spans[i].0 }).max(1e-3);
    if n > D && width(0, n) * (D as f32) < w * n as f32 {
        // Lines this wide take more words than the program tries.
        return greedy_breaks(s, w);
    }
    let most = MAX_CONTRAST.ln();
    let chain = |lone: bool| -> Option<Vec<usize>> {
        // The cheapest cost of the words up to `j` with a last line of `d` words, the number of
        // words on the line before it (0: none), and ln(width / w) of the last line.
        let cell = |j: usize, d: usize| j * D + d - 1;
        let mut best: Vec<Option<(f32, usize, f32)>> = vec![None; (n + 1) * D];
        for j in 1..=n {
            for d in 1..=D.min(j) {
                let i = j - d;
                let v = width(i, j);
                if d > 1 && v > w {
                    break;
                }
                if !(j == n || d == D || v >= MIN_LINE_SHARE * w || (lone && d == 1)) {
                    continue;
                }
                let ln = (v / w).ln();
                let own = ln * ln;
                best[cell(j, d)] = if i == 0 {
                    Some((own, 0, ln))
                } else {
                    let before = best[cell(i, 1)..].iter().take(D.min(i)).zip(1..);
                    before.filter_map(|(b, p)| b.map(|(c, _, above)| (c + own - (above - ln).abs().min(most), p, ln))).min_by(|a, b| a.0.total_cmp(&b.0))
                };
            }
        }
        let (mut d, _) = (1..=D.min(n)).filter_map(|d| best[cell(n, d)].map(|(c, ..)| (d, c))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        let mut ends = Vec::new();
        let mut j = n;
        while d > 0 {
            ends.push(j);
            let before = best[cell(j, d)].map_or(0, |(_, p, _)| p);
            j -= d;
            d = before;
        }
        ends.reverse();
        Some(ends)
    };
    chain(false).or_else(|| chain(true)).unwrap_or_else(|| greedy_breaks(s, w))
}

/// Finds the words of a layer in its layout as point text.
struct Words<'a> {
    text: &'a str,
    layout: &'a TextLayout,
    /// The clusters by where they start.
    clusters: Vec<&'a ClusterInfo>,
    /// The extent of the glyphs drawn for the text starting at each offset.
    extents: HashMap<usize, Extent>,
}

impl<'a> Words<'a> {
    fn new(text: &'a str, layout: &'a TextLayout) -> Self {
        let mut clusters: Vec<_> = layout.clusters.iter().collect();
        clusters.sort_by_key(|c| c.range.start);
        let mut extents: HashMap<usize, Extent> = HashMap::new();
        for (e, range) in glyph_extents(layout).zip(&layout.glyph_ranges) {
            extents.entry(range.start).and_modify(|a| *a = a.max(e)).or_insert(e);
        }
        Self { text, layout, clusters, extents }
    }

    fn of(&self, range: Range<usize>) -> Vec<Word> {
        let mut words: Vec<Word> = Vec::new();
        let mut spaces = 0.0;
        let mut open = false;
        let from = self.clusters.partition_point(|c| c.range.start < range.start);
        for c in self.clusters[from..].iter().take_while(|c| c.range.start < range.end) {
            let piece = self.text.get(c.range.clone()).unwrap_or("");
            let advance = if c.advance.is_finite() { c.advance } else { 0.0 };
            // Tate-chu-yoko characters stay together, their spaces included.
            let cell = cell_at(&self.layout.cells, c.range.start);
            let in_cell = cell.is_some() && cell_at(&self.layout.cells, c.range.end) == cell;
            let after_cell = cell.is_some() && open && c.range.start.checked_sub(1).is_some_and(|b| cell_at(&self.layout.cells, b) == cell);
            if !in_cell && !piece.is_empty() && piece.chars().all(breaking_space) {
                spaces += advance;
                open = false;
                continue;
            }
            let extent = self.extents.get(&c.range.start).copied().unwrap_or_default();
            let before = self.text.get(..c.range.start).and_then(|t| t.chars().next_back());
            let next = piece.chars().next();
            // A mark the shaper split from its space can't start a line.
            let glued = after_cell || next.is_some_and(extends) || (open && !before.zip(next).is_some_and(|(a, b)| breaks_between(a, b)));
            match words.last_mut() {
                Some(w) if glued => {
                    w.width += spaces + advance;
                    w.extent = w.extent.max(extent);
                }
                _ => words.push(Word { start: c.range.start, lead: spaces, width: advance, extent }),
            }
            spaces = 0.0;
            open = true;
        }
        words
    }

    /// The extent of the line at `start` when it has no words.
    fn empty_line(&self, start: usize) -> Extent {
        let i = self.layout.lines.partition_point(|l| l.range.end < start);
        let Some(l) = self.layout.lines.get(i) else { return Extent::default() };
        let (ascent, descent) = (l.ascent.max(0.0), l.descent.max(0.0));
        if self.layout.vertical {
            Extent { top: ascent, below: descent, bottom: descent, height: ascent + descent }
        } else {
            Extent { top: ascent * 0.8, below: 0.0, bottom: 0.0, height: ascent + descent }
        }
    }
}

/// The extent of a line laid out on its own; `None` without glyphs.
fn layout_extent(l: &TextLayout) -> Option<Extent> {
    glyph_extents(l).reduce(Extent::max)
}

/// The extent of each glyph of `l`.
fn glyph_extents(l: &TextLayout) -> impl Iterator<Item = Extent> {
    let faces: Vec<Extent> = l.faces.iter().map(|f| face_extent(f, l.vertical)).collect();
    l.glyphs.iter().map(move |g| {
        let face = faces.get(g.face as usize).copied().unwrap_or_default();
        let e = Extent { bottom: glyph_bottom(l, g.face, g.id), ..face };
        // Vertical scale stretches the drawn glyph, not the face. An upright glyph in a column stretches along it.
        let stretch = l.styles.get(g.style as usize).map_or(1.0, |s| s.vertical_scale);
        let across = (g.orient == GlyphOrient::Rotated || !l.vertical) && stretch.is_finite() && stretch > 0.0;
        let e = if across { e.scaled(stretch) } else { e };
        // Baseline shift draws it further up (in a column, further right).
        let shift = l.run_shift(g.style as usize);
        Extent { top: (e.top + shift).max(0.0), below: if l.vertical { (e.below - shift).max(0.0) } else { 0.0 }, bottom: (e.bottom - shift).max(0.0), ..e }
    })
}

fn font_of(f: &GlyphFace) -> Option<(FontRef<'_>, Vec<NormalizedCoord>)> {
    let font = FontRef::from_index(f.font.data.as_ref(), f.font.index).ok()?;
    Some((font, f.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect()))
}

/// What type of this face and size takes up, its ink below the baseline aside.
fn face_extent(f: &GlyphFace, vertical: bool) -> Extent {
    let em = f.size_px;
    if vertical {
        return Extent { top: em / 2.0, below: em / 2.0, bottom: em / 2.0, height: em };
    }
    let Some((font, coords)) = font_of(f) else { return Extent { top: em * 0.75, height: em, ..Default::default() } };
    let m = font.metrics(Size::new(em), LocationRef::new(&coords));
    Extent { top: ascender_height(&font, &coords, em), height: m.ascent - m.descent, ..Default::default() }
}

/// How far a glyph reaches past its baseline towards the next line (px).
fn glyph_bottom(l: &TextLayout, face: u32, id: u32) -> f32 {
    let Some(f) = l.faces.get(face as usize) else { return 0.0 };
    if l.vertical {
        return f.size_px / 2.0;
    }
    let Some((font, coords)) = font_of(f) else { return 0.0 };
    let bounds = font.glyph_metrics(Size::new(f.size_px), LocationRef::new(&coords)).bounds(skrifa::GlyphId::new(id));
    bounds.map_or(0.0, |b| (-b.y_min).max(0.0))
}

/// Whitespace a line may break after. A no-break space stays inside its word.
fn breaking_space(c: char) -> bool {
    c.is_whitespace() && matches!(CodePointMapData::<LineBreak>::new().get(c), LineBreak::Space | LineBreak::BreakAfter)
}

/// Whether `c` belongs to the character before it.
fn extends(c: char) -> bool {
    use GraphemeClusterBreak as G;
    matches!(CodePointMapData::<G>::new().get(c), G::Extend | G::SpacingMark | G::ZWJ)
}

/// Whether an ordinary line may break between `a` and `b`: after spaces, hyphens and dashes, and as
/// [`breaks_between`] does.
pub(super) fn line_may_break(a: char, b: char) -> bool {
    use LineBreak as L;
    let after = matches!(CodePointMapData::<L>::new().get(a), L::Hyphen | L::BreakAfter | L::BreakBoth | L::ZWSpace);
    !b.is_whitespace() && (breaking_space(a) || (after && b.is_alphabetic()) || breaks_between(a, b))
}

/// Whether a line may break between two characters without a space: around ideographs and kana,
/// but not after an opening bracket or before closing punctuation.
fn breaks_between(a: char, b: char) -> bool {
    use LineBreak as L;
    let class = |c: char| CodePointMapData::<L>::new().get(c);
    let (a, b) = (class(a), class(b));
    let starts = matches!(b, L::Ideographic) && !matches!(a, L::OpenPunctuation | L::Quotation | L::Glue | L::WordJoiner | L::PrefixNumeric | L::ZWJ);
    let ends = matches!(a, L::Ideographic | L::ConditionalJapaneseStarter | L::Nonstarter | L::ClosePunctuation)
        && matches!(b, L::Alphabetic | L::Numeric | L::OpenPunctuation | L::HebrewLetter | L::H2 | L::H3);
    starts || ends
}

/// Makes the word spaces inside a line `spacing` times as wide, moving what follows them.
fn widen_spaces(l: &mut TextLayout, text: &str, spacing: f32) {
    if spacing == 1.0 {
        return;
    }
    // Only between the line's words: not before the first one or after the last.
    let inked = |c: &&ClusterInfo| text.get(c.range.clone()).is_some_and(|t| !t.chars().all(char::is_whitespace));
    let (first, last) = l.clusters.iter().filter(inked).fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.x), b.max(c.x)));
    let widens =
        |c: &ClusterInfo| matches!(text.get(c.range.clone()), Some(" " | "\u{a0}")) && c.x > first && c.x < last && cell_at(&l.cells, c.range.start).is_none();
    // The middle of each space, and how far it moves what comes after it.
    let mut spaces: Vec<(f32, f32)> = l.clusters.iter().filter(|c| widens(c)).map(|c| (c.x + c.advance / 2.0, c.advance * (spacing - 1.0))).collect();
    spaces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut sum = 0.0;
    for s in &mut spaces {
        sum += s.1;
        s.1 = sum;
    }
    let shift = |x: f32| spaces.partition_point(|s| s.0 < x).checked_sub(1).and_then(|i| spaces.get(i)).map_or(0.0, |s| s.1);
    // A glyph moves with its character: kerning can draw it over the space beside it.
    let moved: HashMap<usize, f32> = l.clusters.iter().map(|c| (c.range.start, shift(c.x))).collect();
    for (g, range) in l.glyphs.iter_mut().zip(&l.glyph_ranges) {
        let along = if l.vertical { &mut g.y } else { &mut g.x };
        let dx = moved.get(&range.start).copied().unwrap_or_else(|| shift(*along));
        *along += dx;
        if let Some(c) = &mut g.line_center {
            *c += dx;
        }
    }
    for d in &mut l.decorations {
        let (from, to) = if l.vertical { (&mut d.y0, &mut d.y1) } else { (&mut d.x0, &mut d.x1) };
        *from += shift(*from);
        *to += shift(*to);
    }
    for c in &mut l.clusters {
        if widens(c) {
            c.advance *= spacing;
        }
        c.x += moved.get(&c.range.start).copied().unwrap_or(0.0);
    }
    if let Some(line) = l.lines.first_mut() {
        line.x1 += sum;
    }
}

/// Adds a line laid out on its own to `out`: its text starts at `offset` of the layer's, and the
/// line at `(x, baseline)` in line space.
fn append(out: &mut TextLayout, l: TextLayout, paragraph: usize, offset: usize, (x, baseline): (f32, f32)) {
    let (dx, dy) = l.lines.first().map_or((x, baseline), |i| (x - i.x0, baseline - i.baseline));
    let (tx, ty) = l.to_text(dx, dy);
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let (faces, styles, lines) = (count(out.faces.len()), count(out.styles.len()), out.lines.len());
    let shifted = |r: Range<usize>| r.start + offset..r.end + offset;
    out.glyphs.extend(l.glyphs.into_iter().map(|mut g| {
        g.face = g.face.saturating_add(faces);
        g.style = g.style.saturating_add(styles);
        g.x += tx;
        g.y += ty;
        g.line_center = g.line_center.map(|c| c + dx);
        g
    }));
    out.decorations.extend(l.decorations.into_iter().map(|mut d| {
        d.style = d.style.saturating_add(styles);
        (d.x0, d.x1, d.y0, d.y1) = (d.x0 + tx, d.x1 + tx, d.y0 + ty, d.y1 + ty);
        d
    }));
    out.clusters.extend(l.clusters.into_iter().map(|c| ClusterInfo { range: shifted(c.range), x: c.x + dx, line: c.line + lines, ..c }));
    out.lines.extend(l.lines.into_iter().map(|mut i| {
        i.range = shifted(i.range);
        (i.x0, i.x1, i.baseline) = (i.x0 + dx, i.x1 + dx, i.baseline + dy);
        i.paragraph = paragraph;
        i.empty_caret_x = i.empty_caret_x.map(|c| c + dx);
        i
    }));
    out.faces.extend(l.faces);
    out.glyph_ranges.extend(l.glyph_ranges.into_iter().map(shifted));
    out.cells.extend(l.cells.into_iter().map(shifted));
    out.styles.extend(l.styles);
    out.run_starts.extend(l.run_starts.into_iter().map(|s| s + offset));
}
