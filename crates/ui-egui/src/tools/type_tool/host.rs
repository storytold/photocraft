//! The edited type layer as the framework text editor's host.

use std::ops::Range;

use craft::behavior::kurbo::Point;
use craft::text::ui::editor::{
    AltDeleteKeys, CaretAffinity, CaretLine, CaretStop, CharToggle, EditKind, HostLine, HostRun, StyleKey, TabKeys, TextEditorHost, TextReplacement,
    TextSelection, word_boundary,
};
use photocraft_doc::LayerId;
use photocraft_doc::text::ParagraphStyle;
use photocraft_engine::type_cmds::leading_step_base;
use photocraft_text::warp::{Placement, Warp};

use super::editing::{align_paragraphs, color_selected, kern_pair, selected_styles, start_list, step_char_metric, toggle_char_style, toggle_hyphenate};
use super::layout::{deform, doc_point, doc_point_on_line, hit_at, is_vertical, layout};
use super::{Affine, Arc, PhotocraftApp, TextLayer, TextLayout, byte_of, byte_range, insertion_style, text_layer};

/// A type layer's text, layout and formatting for one editing session. Geometry is in document units.
pub(crate) struct LayerHost<'a> {
    app: &'a mut PhotocraftApp,
    layer: LayerId,
    copied: bool,
    /// The canvas editor draws through this host: a hidden highlight (`edit_marks`) gives no quads.
    draws_marks: bool,
}

impl<'a> LayerHost<'a> {
    /// The host of `layer` in the active document.
    pub(crate) fn new(app: &'a mut PhotocraftApp, layer: LayerId) -> Self {
        Self { app, layer, copied: false, draws_marks: false }
    }

    /// The host the canvas editor draws the open edit through.
    pub(super) fn for_editor(app: &'a mut PhotocraftApp, layer: LayerId) -> Self {
        Self { draws_marks: true, ..Self::new(app, layer) }
    }

    pub(super) fn app(&mut self) -> &mut PhotocraftApp {
        self.app
    }

    /// The shared editor queues plain text for egui after calling copy_html. Publish that
    /// copy once, with ownership tracking, or leave egui's plain copy intact on failure.
    pub(super) fn finish_copy(&mut self, ctx: &egui::Context) {
        if !self.copied {
            return;
        }
        let Some(clip) = &self.app.ui.styled_text_clipboard else { return };
        let Some(clipboard) = self.app.services.type_clipboard.as_mut() else { return };
        let queued = ctx.output(|out| matches!(out.commands.last(), Some(egui::OutputCommand::CopyText(text)) if text == &clip.text));
        if queued && clipboard.copy(&clip.text) {
            ctx.output_mut(|out| out.commands.pop());
            // The shell no longer sees CopyText, so invalidate the Paste menu here.
            crate::menus::clipboard_text_may_be_newer(self.app);
        } else {
            self.app.ui.styled_text_clipboard = None;
        }
    }

    /// PhotoCraft's measured horizontal selection shortcuts take 1/5 pt, rather than the shared editor's 2/10.
    /// Keep its existing behavior for mixed values of the edited metric, vertical text and a bare caret.
    fn point_metric_step(&self, selection: TextSelection, by: f32, uniform: fn(&TextLayer, Range<usize>) -> bool) -> f32 {
        let Some(text) = self.app.session.active().and_then(|st| text_layer(&st.doc, self.layer)) else { return by };
        let range = selection.range();
        if range.is_empty() || is_vertical(self.app, self.layer) || !uniform(text, range) { by } else { by * 0.5 }
    }

    /// The underline segments of each of `ranges` (character ranges in text order, not overlapping), from one layout
    /// and one pass over its clusters: the same segments `underline_segments` gives for each range alone.
    pub(super) fn underline_segments_of(&mut self, ranges: &[Range<usize>]) -> Vec<Vec<[Point; 2]>> {
        let mut out = vec![Vec::new(); ranges.len()];
        let Some(g) = self.laid_out() else { return out };
        let bytes = byte_ranges(&g.text, ranges);
        // The extent of the clusters each range covers on each line, keyed by range and line.
        let mut extents: std::collections::BTreeMap<(usize, usize), (f32, f32)> = std::collections::BTreeMap::new();
        for c in &g.l.clusters {
            let at = bytes.partition_point(|&(a, _)| a <= c.range.start);
            let Some(index) = at.checked_sub(1).filter(|&i| c.range.end <= bytes[i].1) else { continue };
            let e = extents.entry((index, c.line)).or_insert((f32::MAX, f32::MIN));
            *e = (e.0.min(c.x), e.1.max(c.x + c.advance));
        }
        for ((index, li), (x0, x1)) in extents {
            let (a, b) = bytes[index];
            let Some(ln) = g.l.lines.get(li) else { continue };
            if x0 >= x1 {
                continue;
            }
            let y = ln.baseline - g.l.range_shift(a.max(ln.range.start)..b.min(ln.range.end)) + ln.descent * 0.5;
            // On a path or warped the run is cut into short pieces so the line bends with it; glyphs past the path's end are not
            // drawn, so neither is the underline under them.
            let n = if g.warp.is_some() { ((x1 - x0) / 4.0).ceil().clamp(1.0, 512.0) as usize } else { 1 };
            for i in 0..n {
                let (p, q) = (x0 + (x1 - x0) * i as f32 / n as f32, x0 + (x1 - x0) * (i + 1) as f32 / n as f32);
                if g.warp.as_ref().is_some_and(|w| w.place_glyph_at(f64::from(p + q) / 2.0, f64::from(ln.baseline)) == Placement::Hidden) {
                    continue;
                }
                out[index].push([g.at_on_line(p, y, ln.baseline), g.at_on_line(q, y, ln.baseline)]);
            }
        }
        out
    }

    fn laid_out(&mut self) -> Option<Laid> {
        let (l, aff, text) = layout(self.app, self.layer)?;
        let warp = deform(self.app, self.layer, &l);
        Some(Laid { l, aff, text, warp })
    }
}

/// Leading steps from the explicit value or from the character size times that paragraph's auto factor.
/// A character run can cross a paragraph boundary, so compare the selected intersections in byte order.
fn uniform_leading(text: &TextLayer, range: Range<usize>) -> bool {
    let (a, b) = byte_range(&text.text, range.start, range.end);
    let mut paragraphs = text.paragraph_runs().into_iter();
    let mut paragraph_end = 0;
    let mut auto = ParagraphStyle::default().auto_leading;
    let mut char_end = 0;
    let mut first = None;
    for run in text.char_runs() {
        let mut start = char_end.max(a);
        char_end += run.len;
        let end = char_end.min(b);
        while start < end {
            if run.style.leading_pt.is_some() {
                start = end;
            } else {
                while paragraph_end <= start {
                    let Some(paragraph) = paragraphs.next() else { return false };
                    paragraph_end += paragraph.len;
                    auto = paragraph.style.auto_leading;
                }
                start = end.min(paragraph_end);
            }
            let leading = leading_step_base(&run.style, auto);
            if leading != *first.get_or_insert(leading) {
                return false;
            }
        }
        if char_end >= b {
            break;
        }
    }
    first.is_some()
}

/// Baseline shift starts from the selected characters' shifts, independent of leading and paragraph settings.
fn uniform_baseline_shift(text: &TextLayer, range: Range<usize>) -> bool {
    let mut shifts = selected_styles(text, range.start, range.end).into_iter().map(|style| {
        let shift = style.baseline_shift_pt;
        if shift.is_finite() { shift } else { 0.0 }
    });
    shifts.next().is_some_and(|first| shifts.all(|shift| shift == first))
}

/// The layer's layout with what maps its line space to the document.
/// Character ranges of `text` in text order as byte ranges, from one pass over the text.
fn byte_ranges(text: &str, ranges: &[Range<usize>]) -> Vec<(usize, usize)> {
    let mut offsets = text.char_indices().map(|(b, _)| b).chain(std::iter::once(text.len()));
    let (mut char_at, mut byte_at) = (0usize, offsets.next().unwrap_or(text.len()));
    let mut to_byte = |c: usize| {
        if c < char_at {
            return byte_of(text, c);
        }
        while char_at < c {
            let Some(b) = offsets.next() else { return text.len() };
            (char_at, byte_at) = (char_at + 1, b);
        }
        byte_at
    };
    ranges
        .iter()
        .map(|r| {
            let a = to_byte(r.start);
            (a, to_byte(r.end))
        })
        .collect()
}

struct Laid {
    l: Arc<TextLayout>,
    aff: Affine,
    text: String,
    warp: Option<Warp>,
}

impl Laid {
    /// A line-space point in document units.
    fn at(&self, x: f32, y: f32) -> Point {
        let p = doc_point(&self.l, &self.aff, self.warp.as_ref(), x, y);
        Point::new(p.x, p.y)
    }

    /// [`Laid::at`] for a point of the line whose baseline is at `baseline` (line space).
    fn at_on_line(&self, x: f32, y: f32, baseline: f32) -> Point {
        let p = doc_point_on_line(&self.l, &self.aff, self.warp.as_ref(), x, y, baseline);
        Point::new(p.x, p.y)
    }
}

/// The chars before byte `byte` of `text`.
fn chars_before(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < byte).count()
}

/// The line that ends at byte `byte` where a soft wrap continues the text on the next line: the line an upstream caret
/// at `byte` belongs to. `None` away from a soft wrap, where both sides of the caret are one line.
fn wrap_line(l: &TextLayout, byte: usize) -> Option<usize> {
    l.lines.windows(2).position(|pair| pair[0].range.end == byte && pair[1].range.start == byte)
}

/// A line's text without its break, and its chars in `text`.
fn line_chars<'t>(text: &'t str, bytes: &Range<usize>) -> (&'t str, Range<usize>) {
    let line = text.get(bytes.clone()).unwrap_or("").trim_end_matches(['\n', '\r']);
    let start = chars_before(text, bytes.start);
    (line, start..start + line.chars().count())
}

/// The measured forward stop skips one space between two words. Other boundaries use the editor's rules.
fn next_word_start(text: &str, offset: usize) -> Option<usize> {
    const BREAKS: [char; 3] = [' ', '\n', '\r'];
    let (before, after) = text.split_at(byte_of(text, offset));
    let prefix = before.rsplit(BREAKS).next()?;
    let suffix = after.split(BREAKS).next()?;
    let next = after[suffix.len()..].strip_prefix(' ')?.split(BREAKS).next()?;
    if (prefix.is_empty() && suffix.is_empty()) || next.is_empty() || !prefix.chars().chain(suffix.chars()).chain(next.chars()).all(char::is_alphanumeric) {
        return None;
    }
    Some(offset + suffix.chars().count() + 1)
}

/// The characters a word delete takes from the caret at `at` to the word stop at `stop`: a paragraph break is a stop of
/// its own, so the delete ends before one, or takes only the break the caret is beside.
fn word_delete_range(text: &str, at: usize, stop: usize) -> Range<usize> {
    let is_break = |c: char| matches!(c, '\n' | '\r');
    let (before, after) = text.split_at(byte_of(text, at));
    if stop > at {
        let to_break = after.chars().position(is_break).map_or(stop, |n| at + n.max(1));
        at..stop.min(to_break)
    } else {
        let to_break = before.chars().rev().position(is_break).map_or(stop, |n| at - n.max(1));
        stop.max(to_break)..at
    }
}

/// Whether this line contains a complete nonempty paragraph, including in clipped or wrapped text.
fn whole_paragraph_line(text: &str, range: &Range<usize>) -> bool {
    !range.is_empty()
        && (range.start == 0 || matches!(text.as_bytes().get(range.start - 1), Some(b'\r' | b'\n')))
        && matches!(text.as_bytes().get(range.end), None | Some(b'\r' | b'\n'))
}

impl TabKeys for LayerHost<'_> {
    fn tab(&mut self, _: TextSelection, _: bool) -> Option<TextSelection> {
        // Use the editor's default text actions: Tab inserts a character and Shift+Tab does nothing.
        None
    }
}

impl AltDeleteKeys for LayerHost<'_> {
    fn alt_delete(&mut self, selection: TextSelection, forward: bool) -> Option<TextSelection> {
        let at = selection.caret;
        // With text selected the keys colour it instead of deleting a word (#28595).
        if !selection.range().is_empty() {
            return self.color_selection(selection, false);
        }
        let stop = self.caret_stop(at, CaretStop::Word, forward).unwrap_or_else(|| word_boundary(self.text(), at, forward));
        let range = word_delete_range(self.text(), at, stop);
        if range.is_empty() {
            return None;
        }
        self.replace(range, "", EditKind::Deleted).map(|done| done.selection)
    }
}

impl TextEditorHost for LayerHost<'_> {
    fn plain_page_keys_move_caret(&self) -> bool {
        // Only point type was measured; paragraph text keeps the shared editor's paging.
        self.app
            .session
            .active()
            .and_then(|st| text_layer(&st.doc, self.layer))
            .is_none_or(|text| !matches!(text.shape, photocraft_doc::text::TextShape::Point))
    }

    fn tab_keys(&mut self) -> Option<&mut dyn TabKeys> {
        Some(self)
    }

    fn alt_delete_keys(&mut self) -> Option<&mut dyn AltDeleteKeys> {
        // On the Mac they stay the shared editor's word deletes.
        if self.app.ctx().os() == egui::os::OperatingSystem::Mac { None } else { Some(self) }
    }

    fn text(&self) -> &str {
        self.app.session.active().and_then(|st| text_layer(&st.doc, self.layer)).map_or("", |t| t.text.as_str())
    }

    fn copy_html(&mut self, selection: TextSelection) -> Option<String> {
        // Side channel for #18251: keep the selection's character runs beside the plain clipboard text.
        self.copied = true;
        insertion_style::remember_selection(self.app, selection);
        None
    }

    fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) -> Option<TextReplacement> {
        // A free transform in progress commits before the text changes under it.
        crate::type_transform::finish(self.app);
        // The engine inserts the whole text, its line breaks as `\n`; the caret goes after it.
        let end = range.start + insertion_style::stored_chars(text);
        if !insertion_style::replace(self.app, range.start, range.end, text, kind) {
            return None;
        }
        // A typed space that makes the paragraph a list item (#17396) takes the typed characters away, also when it
        // ends text that arrived in one event (an input-method commit).
        if kind == EditKind::Typed
            && text.ends_with(' ')
            && let Some(at) = start_list(self.app, end)
        {
            return Some(TextReplacement::new(at..at, TextSelection::caret_at(at)));
        }
        Some(TextReplacement::new(range.start..end, TextSelection::caret_at(end)))
    }

    fn hit(&mut self, at: Point) -> (usize, usize) {
        hit_at(self.app, self.layer, at.x, at.y)
    }

    fn caret(&mut self, offset: usize, affinity: CaretAffinity) -> Option<CaretLine> {
        let g = self.laid_out()?;
        let byte = byte_of(&g.text, offset);
        let upstream = (affinity == CaretAffinity::Upstream).then(|| wrap_line(&g.l, byte)).flatten();
        let pending_shift = insertion_style::pending(self.app)
            .filter(|p| p.layer == self.layer.0 && p.caret == offset && p.baseline_shift_explicit)
            .map(|p| g.l.typing_shift(byte, upstream.is_some(), p.style.baseline_shift_pt, p.size_explicit.then_some(p.style.size_pt)));
        let shift = || pending_shift.unwrap_or_else(|| g.l.caret_shift(byte));
        let (x, top, bot, line) = if g.l.lines.is_empty() {
            let shift = pending_shift.unwrap_or(0.0);
            (0.0, -(12.0 * g.l.px_per_pt.max(1.0)) - shift, 3.0 - shift, None)
        } else if let Some(ln) = upstream.and_then(|i| g.l.lines.get(i)) {
            // At a soft wrap the offset ends this line and starts the next: an upstream caret is at this one's end.
            let baseline = ln.baseline - pending_shift.unwrap_or_else(|| g.l.range_shift(byte.saturating_sub(1)..byte));
            (ln.x1, baseline - ln.ascent, baseline + ln.descent, upstream)
        } else {
            let (x, top, bot) = g.l.caret_with_shift(byte, shift());
            (x, top, bot, g.l.caret_line(byte))
        };
        // The caret's ends go on the half of a path its line is on, as the line's glyphs do.
        let baseline = line.and_then(|i| g.l.lines.get(i)).map_or(top, |ln| ln.baseline);
        Some(CaretLine::new(g.at_on_line(x, top, baseline), g.at_on_line(x, bot, baseline)))
    }

    fn selection_quads(&mut self, range: Range<usize>) -> Vec<[Point; 4]> {
        if self.draws_marks && super::edit_marks::highlight_hidden(self.app, range.start, range.end) {
            return Vec::new();
        }
        let Some(g) = self.laid_out() else { return Vec::new() };
        let (a, b) = (byte_of(&g.text, range.start), byte_of(&g.text, range.end));
        let mut out = Vec::new();
        if a >= b {
            return out;
        }
        for (li, ln) in g.l.lines.iter().enumerate() {
            let xs: Vec<(f32, f32)> =
                g.l.clusters.iter().filter(|c| c.line == li && c.range.start >= a && c.range.end <= b).map(|c| (c.x, c.x + c.advance)).collect();
            let (mut x0, mut x1) = xs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), (p, q)| (lo.min(*p), hi.max(*q)));
            // A selected line break shows as a small sliver past the line end.
            let mut sliver = None;
            if b > ln.range.end && a <= ln.range.end {
                let end = ln.x1 + (ln.ascent + ln.descent) * 0.25;
                x1 = x1.max(end);
                x0 = x0.min(ln.x1);
                sliver = Some((ln.x1, end));
            }
            let baseline = ln.baseline - g.l.range_shift(a.max(ln.range.start)..b.min(ln.range.end));
            let (top, bot) = (baseline - ln.ascent, baseline + ln.descent);
            let quad = |p: f32, q: f32| {
                [g.at_on_line(p, top, ln.baseline), g.at_on_line(q, top, ln.baseline), g.at_on_line(q, bot, ln.baseline), g.at_on_line(p, bot, ln.baseline)]
            };
            if let Some(w) = &g.warp {
                // On a path or warped each glyph bends on its own; glyphs past the path's end are not drawn, so neither is their highlight.
                for (p, q) in xs.into_iter().filter(|&(p, q)| w.place_glyph_at(f64::from(p + q) / 2.0, f64::from(ln.baseline)) != Placement::Hidden) {
                    out.push(quad(p, q));
                }
                // The break has no glyph of its own: its sliver bends with the line, so a selected break or empty line shows.
                if let Some((p, q)) = sliver.filter(|&(p, q)| w.place_glyph_at(f64::from(p + q) / 2.0, f64::from(ln.baseline)) != Placement::Hidden) {
                    out.push(quad(p, q));
                }
            } else if x0 < x1 {
                out.push(quad(x0, x1));
            }
        }
        out
    }

    fn underline_segments(&mut self, range: Range<usize>) -> Vec<[Point; 2]> {
        self.underline_segments_of(&[range]).into_iter().flatten().collect()
    }

    fn lines(&mut self) -> Vec<HostLine> {
        let Some(g) = self.laid_out() else { return Vec::new() };
        let mut out = Vec::with_capacity(g.l.lines.len());
        for (li, ln) in g.l.lines.iter().enumerate() {
            let (line_text, chars) = line_chars(&g.text, &ln.range);
            let (top, bot) = (ln.baseline - ln.ascent, ln.baseline + ln.descent);
            let corners = [
                g.at_on_line(ln.x0, top, ln.baseline),
                g.at_on_line(ln.x1, top, ln.baseline),
                g.at_on_line(ln.x1, bot, ln.baseline),
                g.at_on_line(ln.x0, bot, ln.baseline),
            ];
            // `HostLine::rect` is an `egui::Rect` in document units.
            let rect = egui::Rect::from_min_max(
                egui::pos2(corners.iter().map(|p| p.x).fold(f64::MAX, f64::min) as f32, corners.iter().map(|p| p.y).fold(f64::MAX, f64::min) as f32),
                egui::pos2(corners.iter().map(|p| p.x).fold(f64::MIN, f64::max) as f32, corners.iter().map(|p| p.y).fold(f64::MIN, f64::max) as f32),
            );
            let origin = g.at(ln.x0, ln.baseline);
            let step = g.at(ln.x0 + 1.0, ln.baseline);
            let unit = (step.x - origin.x).hypot(step.y - origin.y) as f32;
            let mut groups: Vec<(bool, Vec<_>)> = Vec::new();
            for c in g.l.clusters.iter().filter(|c| c.line == li) {
                match groups.last_mut() {
                    Some((rtl, members)) if *rtl == c.rtl => members.push(c),
                    _ => groups.push((c.rtl, vec![c])),
                }
            }
            let runs = groups
                .into_iter()
                .map(|(rtl, members)| {
                    let lo = members.iter().map(|c| c.range.start).min().unwrap_or(ln.range.start);
                    let hi = members.iter().map(|c| c.range.end).max().unwrap_or(lo);
                    let (mut positions, mut widths) = (Vec::new(), Vec::new());
                    for c in &members {
                        let n = g.text.get(c.range.clone()).map_or(1, |s| s.chars().count().max(1));
                        for k in 0..n {
                            positions.push((c.x - ln.x0 + c.advance * k as f32 / n as f32) * unit);
                            widths.push(c.advance / n as f32 * unit);
                        }
                    }
                    let rel = |at: usize| at.saturating_sub(ln.range.start).min(line_text.len());
                    HostRun::new(rel(lo)..rel(hi), rtl, positions, widths)
                })
                .collect();
            out.push(HostLine::new(line_text.to_owned(), chars, rect, origin.y as f32, runs));
        }
        out
    }

    fn line_range(&mut self, line: usize) -> Range<usize> {
        let Some(g) = self.laid_out() else { return 0..0 };
        g.l.lines.get(line).map_or(0..0, |ln| line_chars(&g.text, &ln.range).1)
    }

    fn line_step(&mut self, offset: usize, affinity: CaretAffinity, lines: i32) -> (usize, CaretAffinity) {
        let Some((l, _, text)) = layout(self.app, self.layer) else { return (offset, affinity) };
        let byte = byte_of(&text, offset);
        // The position along the line stays that of the start caret over every step. An upstream caret at a soft wrap
        // sits at the end of the line before the wrap, and its steps start from that line.
        let (x, from) = match (affinity == CaretAffinity::Upstream).then(|| wrap_line(&l, byte)).flatten().and_then(|i| l.lines.get(i)) {
            Some(ln) => (ln.x1, chars_before(&text, ln.range.start)),
            None => (l.caret(byte).0, offset),
        };
        let at = (0..lines.unsigned_abs()).fold(from, |at, _| photocraft_text::line_step(&l, &text, at, x, lines.signum()));
        (at, CaretAffinity::Downstream)
    }

    fn line_edge(&mut self, offset: usize, affinity: CaretAffinity, end: bool) -> (usize, CaretAffinity) {
        let Some((l, _, text)) = layout(self.app, self.layer) else { return (offset, affinity) };
        // An upstream caret at a soft wrap belongs to the line ending there.
        let from = match (affinity == CaretAffinity::Upstream).then(|| wrap_line(&l, byte_of(&text, offset))).flatten().and_then(|i| l.lines.get(i)) {
            Some(ln) => chars_before(&text, ln.range.start),
            None => offset,
        };
        let at = photocraft_text::line_edge(&l, &text, from, end);
        // The end of a soft-wrapped line is also the next line's start: the caret stays on the line it went to the end of.
        let side = if end && wrap_line(&l, byte_of(&text, at)).is_some() { CaretAffinity::Upstream } else { CaretAffinity::Downstream };
        (at, side)
    }

    fn vertical(&self) -> bool {
        is_vertical(self.app, self.layer)
    }

    fn caret_stop(&mut self, offset: usize, stop: CaretStop, forward: bool) -> Option<usize> {
        match stop {
            CaretStop::Paragraph => {
                // The shared editor's paragraph hook does not say whether the key extends the selection, so read Shift
                // from the frame's input: Ctrl+Shift+Up/Down keep their line selection.
                let extend = self.app.ctx().input(|i| i.modifiers.shift);
                self.paragraph_stop(offset, forward, extend)
            }
            CaretStop::Word if forward && !self.vertical() && self.app.ctx().os() != egui::os::OperatingSystem::Mac => next_word_start(self.text(), offset),
            _ => None,
        }
    }

    fn delete_word(&mut self, selection: TextSelection, forward: bool) -> Option<TextSelection> {
        if !forward {
            super::edit_steps::take_press(self.app.ctx());
        }
        // Off the Mac, Ctrl+Backspace at a bare caret deletes the next character and Ctrl+Delete does nothing.
        let at = selection.caret;
        if self.app.ctx().os() == egui::os::OperatingSystem::Mac {
            return None;
        }
        let selected = selection.range();
        if forward && !selected.is_empty() {
            // Ctrl+Delete gives selected text the background colour (#28595). The hook does not say whether Shift is
            // held, so read it from the frame's input: Ctrl+Shift+Delete is not the colour key.
            let shift = self.app.ctx().input(|i| i.modifiers.shift);
            return if shift { None } else { self.color_selection(selection, true) };
        }
        if selected.is_empty() && (forward || at >= self.text().chars().count()) {
            return Some(selection);
        }
        let range = if selected.is_empty() { at..at + 1 } else { selected };
        Some(super::edit_steps::delete_in_run(self, selection, range))
    }

    /// Every toggle that `type.setStyle` has a parameter for; the chord of any other goes to the next binding.
    fn takes_toggle(&self, toggle: CharToggle) -> bool {
        super::editing::char_param(toggle, true).is_some()
    }

    fn style_key(&mut self, key: StyleKey, selection: TextSelection) -> bool {
        self.adopt_selection(selection);
        match key {
            StyleKey::Toggle(which) => toggle_char_style(self.app, which),
            StyleKey::Hyphenate => toggle_hyphenate(self.app),
            StyleKey::Align(align) => align_paragraphs(self.app, align),
            StyleKey::Leading(v) => {
                let by = self.point_metric_step(selection, v, uniform_leading);
                step_char_metric(self.app, "leadingBy", by);
            }
            StyleKey::BaselineShift(v) => {
                let by = self.point_metric_step(selection, v, uniform_baseline_shift);
                step_char_metric(self.app, "baselineShiftBy", by);
            }
            StyleKey::Tracking(v) => step_char_metric(self.app, "trackingBy", v),
            StyleKey::Kern(v) => kern_pair(self.app, self.layer, selection.caret, v),
            StyleKey::Reset(which) => super::editing::reset_char_setting(self.app, which),
            _ => return false,
        }
        true
    }
}

impl LayerHost<'_> {
    /// Gives the session `selection`, where the formatting functions read their range from.
    fn adopt_selection(&mut self, selection: TextSelection) {
        if let Some(ed) = self.app.ui.text_edit.as_mut() {
            ed.caret = selection.caret;
            ed.anchor = selection.anchor;
        }
    }

    /// Gives the selected characters the foreground or `background` colour and keeps the text and the selection.
    /// `None` where the keys give no colour ([`color_selected`]).
    fn color_selection(&mut self, selection: TextSelection, background: bool) -> Option<TextSelection> {
        self.adopt_selection(selection);
        color_selected(self.app, background).then_some(selection)
    }

    /// Ctrl+Up to the current paragraph's start and Ctrl+Down to the next one's, on the measured horizontal Type path
    /// off the Mac. `None` keeps the shared line move: with Shift, in wrapped paragraphs and at unmeasured endpoints.
    fn paragraph_stop(&mut self, offset: usize, forward: bool, extend: bool) -> Option<usize> {
        if extend || self.vertical() || self.app.ctx().os() == egui::os::OperatingSystem::Mac {
            return None;
        }
        let (layout, _, text) = layout(self.app, self.layer)?;
        let byte = byte_of(&text, offset);
        let index = photocraft_text::line_index(&layout, byte);
        let current = layout.lines.get(index)?;
        if byte < current.range.start || byte > current.range.end || !whole_paragraph_line(&text, &current.range) {
            return None;
        }
        let target = if forward {
            let next = layout.lines.get(index + 1)?;
            if next.paragraph != current.paragraph + 1 || !whole_paragraph_line(&text, &next.range) {
                return None;
            }
            next.range.start
        } else {
            if byte == current.range.start {
                return None;
            }
            current.range.start
        };
        Some(chars_before(&text, target))
    }
}

/// Typed `s` over the session's selection, as the editor's typing does: the caret ends after the new text.
#[cfg(test)]
pub(crate) fn type_text(app: &mut PhotocraftApp, s: &str) {
    let Some((layer, caret)) = app.ui.text_edit.as_ref().map(|ed| (LayerId(ed.layer), ed.caret.min(ed.anchor))) else { return };
    let range = super::selected_range(app).map_or(caret..caret, |[a, b]| a..b);
    if range.is_empty() && s.is_empty() {
        return;
    }
    LayerHost::new(app, layer).replace(range, s, EditKind::Typed);
}

#[cfg(test)]
#[path = "leading_baseline_step_tests.rs"]
mod leading_baseline_step_tests;

#[cfg(test)]
#[path = "edit_reset_keys_tests.rs"]
mod edit_reset_keys_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "alt_delete_word_tests.rs"]
mod alt_delete_word_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "fill_keys_selected_text_tests.rs"]
mod fill_keys_selected_text_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "ctrl_right_word_tests.rs"]
mod ctrl_right_word_tests;

#[cfg(test)]
#[path = "page_keys_caret_tests.rs"]
mod page_keys_caret_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "ctrl_up_down_paragraph_tests.rs"]
mod ctrl_up_down_paragraph_tests;

#[cfg(test)]
#[path = "edit_alignment_keys_tests.rs"]
mod edit_alignment_keys_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "ctrl_delete_keys_tests.rs"]
mod ctrl_delete_keys_tests;
