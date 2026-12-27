//! Roman hanging punctuation (#31472): with it on, the punctuation mark at either end of a line of
//! box text stands outside the text edge, so the letters line up with the box.
//!
//! Measured in the reference application, box text at both edges and in every alignment: only the
//! outermost character of the line hangs (the last of "..."), by all or half of its advance; the
//! mark doesn't count when a line is broken, so a period the box has no room for stays with its
//! word; a line that breaks inside a word keeps the mark that starts it in the box. A hyphen drawn
//! at a hyphenation point doesn't hang, and point text ignores the setting. Not measured: area text
//! and fitted Dynamic Text blocks, which ignore it, and a mark set against the paragraph's direction,
//! which stays inside.

use parley::{BreakLines, BreakReason, BreakerState, Layout, LineBreakData, YieldData};

use super::RunBrush;
use super::area::tight_room;
use super::shaping::Para;

/// Room given beyond a line's planned width, so rounding in the breaker's running advance doesn't
/// push the mark that was planned to hang onto the next line.
const FIT_SLACK: f32 = 0.05;

/// How much of its advance the character `text` hangs outside the text edge: 0 for one that
/// stays inside. Full-width characters, brackets, "!", "?" and single guillemets stay inside; how
/// quotes and dashes a font draws full-width hang wasn't measured.
pub(super) fn hang_share(text: &str) -> f32 {
    let mut chars = text.trim_end_matches(unseen).chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return 0.0 };
    match c {
        '.' | ',' | '-' | '\'' | '"' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{AB}' | '\u{BB}' => 1.0,
        ':' | ';' | '*' | '\u{2013}' | '\u{2014}' | '\u{2026}' => 0.5,
        _ => 0.0,
    }
}

/// Whether `c` has no width of its own: joiners, direction marks and controls, variation selectors, tags.
fn unseen(c: char) -> bool {
    matches!(c, '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Whether a character `advance` wide stands at a line's edge: one without width doesn't, though
/// tracking can give it an advance.
pub(super) fn stands(text: &str, advance: f32) -> bool {
    advance != 0.0 && !text.starts_with(unseen)
}

/// One cluster of the paragraph, as line breaking sees it.
struct Piece {
    /// Shaped advance (px, before horizontal scale).
    advance: f32,
    space: bool,
    newline: bool,
    /// See [`stands`].
    stands: bool,
    /// How far it hangs when it starts or ends a line (shaped px).
    hang: f32,
}

/// The paragraph's clusters in text order.
struct Pieces {
    all: Vec<Piece>,
    /// Whether the mark that starts a line hangs.
    leading: bool,
    /// How far the running sum of the advances from each piece on can fall back.
    dips: Vec<f32>,
}

impl Pieces {
    fn new(all: Vec<Piece>, leading: bool) -> Self {
        let mut dips: Vec<f32> = all
            .iter()
            .rev()
            .scan(0.0_f32, |dip, p| {
                *dip = (*dip + p.advance).min(0.0);
                Some(*dip)
            })
            .collect();
        dips.reverse();
        Self { all, leading, dips }
    }

    /// How far the mark that starts a line at piece `at` hangs.
    fn lead(&self, at: usize) -> f32 {
        if !self.leading {
            return 0.0;
        }
        self.all[at..].iter().find(|p| p.stands || p.newline).map_or(0.0, |p| p.hang)
    }

    /// The first piece after a line from piece `at` that is `advance` long. Tracking can make
    /// advances negative, so it is the place whose distance from `at` comes closest, not the first
    /// one further away.
    fn after(&self, at: usize, advance: f32, reason: BreakReason) -> usize {
        let newline = |p: &Piece| p.newline;
        match reason {
            BreakReason::None => return self.all.len(),
            BreakReason::Explicit => return self.all.iter().skip(at).position(newline).map_or(self.all.len(), |i| at + i + 1),
            _ => {}
        }
        let (mut x, mut end, mut off) = (0.0, at, f32::INFINITY);
        for (i, (p, dip)) in self.all.iter().zip(&self.dips).enumerate().skip(at) {
            if p.newline || x + dip - advance > off {
                break;
            }
            x += p.advance;
            // Characters without width stay with the line they follow.
            if (x - advance).abs() < off || (i == end && p.advance == 0.0) {
                (end, off) = (i + 1, (x - advance).abs());
            }
        }
        end
    }

    /// The last piece of the line `at..end` that isn't trailing whitespace.
    fn last(&self, at: usize, end: usize) -> Option<usize> {
        (at..end).rev().find(|&i| self.all.get(i).is_some_and(|p| !p.space && !p.newline && p.stands))
    }

    /// The first piece that doesn't fit a line from `at` with room for `limit`, if it is a mark
    /// that does once it hangs: its index and the line's width with it.
    fn overhang(&self, at: usize, limit: f32) -> Option<(usize, f32)> {
        let mut x = 0.0;
        for (i, p) in self.all.iter().enumerate().skip(at) {
            if p.newline {
                return None;
            }
            x += p.advance;
            if !p.space && x > limit {
                return (p.hang > 0.0 && x - p.hang <= limit).then_some((i, x));
            }
        }
        None
    }
}

/// Breaks the next line at `width`.
fn step(br: &mut BreakLines<'_, RunBrush>, width: f32) -> Option<LineBreakData> {
    br.state_mut().set_line_max_advance(width);
    match br.break_next()? {
        YieldData::LineBreak(line) => Some(line),
        // Only a line height limit or an inline box yields these; the paragraph has neither.
        YieldData::MaxHeightExceeded(_) | YieldData::InlineBoxBreak(_) => None,
    }
}

/// Breaks the line starting at piece `at`, `limit` wide less `indent`, and wider when the mark
/// behind its last letter fits by hanging.
fn step_hanging(br: &mut BreakLines<'_, RunBrush>, start: &BreakerState, pieces: &Pieces, at: usize, limit: f32, indent: f32) -> Option<LineBreakData> {
    if let Some((mark, width)) = pieces.overhang(at, limit - indent) {
        let line = step(br, width + indent + FIT_SLACK)?;
        // A mark inside a word ("a.b") ends no line there: the line broke before it.
        if pieces.last(at, pieces.after(at, line.advance, line.reason)) == Some(mark) {
            return Some(line);
        }
        br.revert_to(start.clone());
    }
    step(br, limit)
}

impl Para<'_> {
    /// Whether the paragraph's lines hang their punctuation.
    pub(super) fn hangs_punctuation(&self) -> bool {
        self.ps.hanging_punctuation && self.env.is_box
    }

    /// Whether the mark that starts a line hangs. In a paragraph with tabs it doesn't: the tab
    /// stops are measured from the text edge.
    pub(super) fn hangs_leading_mark(&self) -> bool {
        self.hangs_punctuation() && self.tabs.is_empty()
    }

    /// How much of its advance the character at paragraph-text range `range` hangs at a line's
    /// edge. The direction mark and the list marker aren't the text's.
    pub(super) fn hang_share(&self, range: std::ops::Range<usize>) -> f32 {
        if range.start < self.lead() { 0.0 } else { hang_share(self.text_of(range)) }
    }

    /// How far the mark that starts `line` hangs (shaped px).
    pub(super) fn leading_hang(&self, line: &parley::Line<'_, RunBrush>, rtl: bool) -> f32 {
        if !self.hangs_leading_mark() {
            return 0.0;
        }
        let mut first: Option<(usize, f32)> = None;
        for run in line.runs() {
            for c in run.clusters().filter(|c| stands(self.text_of(c.text_range()), c.advance())) {
                let range = c.text_range();
                if first.is_none_or(|(start, _)| range.start < start) {
                    first = Some((range.start, if c.is_rtl() == rtl { c.advance() * self.hang_share(range) } else { 0.0 }));
                }
            }
        }
        first.map_or(0.0, |(_, hang)| hang.max(0.0))
    }

    /// Breaks `layout` into lines `max` wide, not counting the marks that hang off them, each line
    /// in `tight` (its index and an advance) that much narrower.
    pub(super) fn break_hanging(&self, layout: &mut Layout<RunBrush>, max: f32, tight: &[(usize, f32)]) {
        layout.break_all_lines(None);
        let pieces = self.pieces(layout);
        let mut br = layout.break_lines();
        br.state_mut().set_layout_max_advance(f32::INFINITY);
        let (mut at, mut index) = (0, 0);
        while !br.is_done() {
            let start = br.state().clone();
            let room = (max - tight_room(tight, index)).max(0.0);
            let indent = if index == 0 { self.first_indent / self.break_scale } else { 0.0 };
            let mut lead = pieces.lead(at);
            let mut line = step_hanging(&mut br, &start, &pieces, at, room + lead, indent);
            if lead > 0.0 && line.as_ref().is_some_and(|l| l.reason == BreakReason::Emergency) {
                lead = 0.0;
                br.revert_to(start.clone());
                line = step_hanging(&mut br, &start, &pieces, at, room, indent);
            }
            let Some(line) = line else { break };
            let end = pieces.after(at, line.advance, line.reason);
            let trail = pieces.last(at, end).and_then(|i| pieces.all.get(i)).map_or(0.0, |p| p.hang);
            // Parley justifies each line to this width: the box, and what hangs off it.
            br.set_prior_line_width(max + lead + trail);
            (at, index) = (end, index + 1);
        }
        br.finish();
    }

    /// The clusters of `layout`, broken without a width limit.
    fn pieces(&self, layout: &Layout<RunBrush>) -> Pieces {
        let rtl = layout.is_rtl();
        let mut all: Vec<(usize, Piece)> = Vec::new();
        for line in layout.lines() {
            for run in line.runs() {
                for c in run.clusters() {
                    let range = c.text_range();
                    let advance = c.advance();
                    // Against the paragraph's direction it isn't at the line's edge.
                    let hang = if c.is_rtl() == rtl { (advance * self.hang_share(range.clone())).max(0.0) } else { 0.0 };
                    all.push((
                        range.start,
                        Piece { advance, space: c.is_space_or_nbsp(), newline: c.is_hard_line_break(), stands: stands(self.text_of(range), advance), hang },
                    ));
                }
            }
        }
        // Runs come in visual order.
        all.sort_by_key(|p| p.0);
        Pieces::new(all.into_iter().map(|p| p.1).collect(), self.hangs_leading_mark())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tight tracking makes narrow letters step back, so a line can be shorter than its start.
    #[test]
    fn a_line_ends_at_its_length_when_advances_are_negative() {
        let piece = |advance| Piece { advance, space: false, newline: false, stands: advance != 0.0, hang: 0.0 };
        let pieces = Pieces::new([5.0, 6.0, -2.0, -3.0, 0.0, 7.0, 4.0].map(piece).into(), true);
        assert_eq!(pieces.after(0, 6.0, BreakReason::Regular), 5);
        assert_eq!(pieces.after(5, 7.0, BreakReason::Regular), 6);
        // The same length again further on isn't the line's end.
        let pieces = Pieces::new([5.0, 6.0, -3.0, 3.0].map(piece).into(), true);
        assert_eq!(pieces.after(0, 11.0, BreakReason::Regular), 2);
    }
}
