//! How far a justified line's spacing may move from its desired values to fill the line (#29162): down to the
//! paragraph's minimum so that one more word fits, and up to its maximum. Word spaces give first, then letter spacing,
//! then glyph width; what is left after all three goes to the word spaces, so a line with a word space reaches its edge.

use parley::{BreakReason, Layout, YieldData};
use photocraft_doc::text::{ParagraphStyle, SpacingRange};

use super::RunBrush;
use super::area::tight_room;
use super::lines::cluster_scales;
use super::shaping::Para;

/// The changes of word spacing and letter spacing (shares of a space) and of glyph width (a share of the width) from the
/// desired values to one end of their ranges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Reach {
    pub(super) word: f32,
    pub(super) letter: f32,
    pub(super) glyph: f32,
}

impl Reach {
    /// The changes to the minimum and to the maximum of `ps`, inside the limits whatever a file says.
    pub(super) fn both(ps: &ParagraphStyle) -> (Self, Self) {
        let d = ps.desired_spacing();
        let ends = |range: SpacingRange, desired: f32, (least, most): (f32, f32)| {
            let end = |v: f32| if v.is_finite() { v.clamp(least, most) } else { desired };
            (end(range.minimum).min(desired), end(range.maximum).max(desired))
        };
        let word = ends(ps.word_spacing, d.word, SpacingRange::WORD_LIMITS);
        let letter = ends(ps.letter_spacing, d.letter, SpacingRange::LETTER_LIMITS);
        let glyph = ends(ps.glyph_scaling, d.glyph, SpacingRange::GLYPH_LIMITS);
        let to = |word: f32, letter: f32, glyph: f32| Self { word: word - d.word, letter: letter - d.letter, glyph: glyph / d.glyph - 1.0 };
        (to(word.0, letter.0, glyph.0), to(word.1, letter.1, glyph.1))
    }

    pub(super) fn is_zero(&self) -> bool {
        *self == Self::default()
    }
}

/// Splits `change` (px, negative to squeeze) over what words, letters and glyphs may take (px, of the same sign), in
/// that order: the share of each that is used, and what is left.
pub(super) fn split(change: f32, room: [f32; 3]) -> ([f32; 3], f32) {
    let mut left = change;
    let used = room.map(|room| {
        let share = if room * left > 0.0 { (left / room).min(1.0) } else { 0.0 };
        left -= room * share;
        share
    });
    (used, left)
}

/// A character of a justified line, for what its spacing may change by.
pub(super) struct Char {
    /// Where it starts in the paragraph text.
    pub(super) start: usize,
    /// Whether it is a space between words, not one before the line's text.
    pub(super) word_space: bool,
    /// Whether the next character is drawn as one ligature with it, which letter spacing can't open.
    pub(super) joined: bool,
    /// Shaped px.
    pub(super) advance: f32,
}

/// A character of a line to be broken.
#[derive(Clone, Copy)]
struct Give {
    /// Shaped px, which the breaker counts.
    advance: f32,
    /// Its width at the minimum spacing (px, horizontal scale included).
    least: f32,
}

/// The advance at which to break the line that starts `text` so that it holds what is at most `width` wide at the
/// minimum spacing: `room` when that is no more than fits as it is.
fn squeezed_room(text: &[Give], room: f32, width: f32) -> f32 {
    let (mut end, mut least) = (0.0f32, 0.0f32);
    for c in text {
        let next = end + c.advance;
        least += c.least;
        if least > width {
            // Between the last character that fits and the first that doesn't.
            return if end > room { (end + next) / 2.0 } else { room };
        }
        end = next;
    }
    room.max(end + 1.0)
}

impl Para<'_> {
    /// What `reach` changes `c` by as a word space, by its letter spacing and by its width (shaped px). Glyph scaling is
    /// a further horizontal scale: like that one it takes in the character's own spacing.
    pub(super) fn changes(&self, reach: &Reach, c: &Char) -> [f32; 3] {
        if c.start < self.lead() {
            return [0.0; 3];
        }
        let space = self.env.space_px.get(self.env.style_at(self.map_offset(c.start))).copied().unwrap_or(0.0);
        let word = if c.word_space { reach.word * space } else { 0.0 };
        // A character without a width, such as a zero-width space, is no letter of its own.
        let letter = if c.joined || c.advance == 0.0 { 0.0 } else { reach.letter * space };
        [word, letter, reach.glyph * c.advance]
    }

    /// The characters of `line`, a line of the paragraph's text; `first` when it starts the paragraph.
    fn gives(&self, line: &parley::Line<'_, RunBrush>, first: bool) -> Vec<Give> {
        let mut out = Vec::new();
        // Spaces before the line's text are no word spaces.
        let mut inked = first && self.lead() > self.prefix.len();
        for run in line.runs() {
            let scales = cluster_scales(&run, self.env.styles);
            let mut clusters = run.visual_clusters().zip(scales).peekable();
            while let Some((c, scale)) = clusters.next() {
                let (range, space, advance) = (c.text_range(), c.is_space_or_nbsp(), c.advance());
                let joined = clusters.peek().is_some_and(|(next, _)| next.is_ligature_continuation());
                let change = if self.is_soft_hyphen(&range) {
                    0.0
                } else {
                    self.changes(&self.least, &Char { start: range.start, word_space: space && inked, joined, advance }).iter().sum()
                };
                inked |= !space && c.glyphs().next().is_some();
                out.push(Give { advance, least: (advance + change) * scale });
            }
        }
        out
    }

    /// Whether the justified lines of `layout`, which is broken, use the minimum and maximum spacing: horizontal text in
    /// a paragraph without tabs and without right-to-left text.
    pub(super) fn fits_to_limits(&self, layout: &Layout<RunBrush>) -> bool {
        self.may_fit() && !layout.is_rtl() && !layout.lines().any(|line| line.runs().any(|run| run.is_rtl()))
    }

    /// Whether the lines of `layout`, which is broken, may be squeezed below the desired spacing: such text in a box.
    pub(super) fn squeezes(&self, layout: &Layout<RunBrush>) -> bool {
        self.may_squeeze() && self.fits_to_limits(layout)
    }

    /// Whether the paragraph's lines may be squeezed, if none of its text runs right to left.
    pub(super) fn may_squeeze(&self) -> bool {
        self.may_fit() && self.env.is_box && !self.least.is_zero()
    }

    fn may_fit(&self) -> bool {
        self.env.wraps && !self.env.vertical && self.ps.align.is_justified() && self.tabs.is_empty()
    }

    /// The width of `line`, which ends without a space, at the minimum spacing (px, horizontal scale included).
    pub(super) fn least_width(&self, line: &parley::Line<'_, RunBrush>) -> f32 {
        self.gives(line, line.text_range().start == 0).iter().map(|c| c.least).sum()
    }

    /// Breaks `layout`, broken only at its forced line breaks, into lines `max` wide (each line in `tight` that much
    /// narrower), each with the words that fit at the minimum spacing.
    pub(super) fn break_squeezed(&self, layout: &mut Layout<RunBrush>, max: f32, tight: &[(usize, f32)]) {
        // The characters up to each forced line break.
        let text: Vec<Vec<Give>> = layout.lines().enumerate().map(|(i, line)| self.gives(&line, i == 0)).collect();
        let mut text = text.iter().map(Vec::as_slice);
        let mut rest = text.next().unwrap_or_default();
        let mut br = layout.break_lines();
        br.state_mut().set_layout_max_advance(f32::INFINITY);
        let mut line = 0;
        while !br.is_done() {
            let indent = if line == 0 { self.first_indent / self.break_scale } else { 0.0 };
            let room = max - tight_room(tight, line) - indent;
            br.state_mut().set_line_max_advance((squeezed_room(rest, room, room * self.break_scale) + indent).max(0.0));
            let Some(YieldData::LineBreak(broken)) = br.break_next() else { break };
            // Parley aligns each line within the width it was broken at.
            br.set_prior_line_width(max);
            line += 1;
            if broken.reason == BreakReason::Explicit {
                rest = text.next().unwrap_or_default();
                continue;
            }
            let mut end = 0.0;
            let taken = rest.iter().take_while(|c| {
                let inside = end + c.advance / 2.0 < broken.advance;
                end += c.advance;
                inside
            });
            rest = &rest[taken.count()..];
        }
        br.finish();
    }
}
