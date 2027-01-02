//! Tsume (#32330): the share of the blank beside a character that its style takes away, on both sides along the line.
//!
//! Measured on the reference application: each side bearing of a glyph shrinks by the setting's share, so at 100 % a
//! character takes only the width of its ink (its height, standing upright in a column). A side the ink reaches past
//! keeps its overhang, a character without ink (a space) keeps its width, and tracking, kerning, proportional CJK
//! widths and horizontal scale apply to what is left. Roman text turned along a column tightens as in a row. Heavier ink
//! leaves less blank: faux bold takes half of what it widens the character by from the two sides together, and twice
//! that from a character standing upright in a column, which it does not widen. Slanted ink is measured as it is drawn,
//! so faux italic leaves less blank after most characters. A weight or slant the renderer makes up is drawn as faux bold
//! or faux italic is and counts the same.
//!
//! The first shaping of a paragraph is measured. A different letter spacing would start a new shaping run and lose the
//! font's kerning, ligatures and joining there, so each word is shaped again with one spacing that makes it as wide as
//! its tightened characters together, for the lines to be broken at. What the word loses there (kerning with its
//! neighbour) is measured and made up for. Its characters then get their own places through the line's kerning
//! (`KernSlot::tsume`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use parley::layout::Cluster;
use parley::{Layout, PositionedLayoutItem, Run};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};

use super::shaping::{Para, upright_roman};
use super::style::{FAUX_BOLD_EM, effective_horizontal_scale, faux_bold_spacing_em, letter_spacing, synthetic_bold};
use super::vertical::VMetrics;
use super::{CharStyle, RunBrush, VClass};
use crate::render::FAUX_ITALIC_DEG;

/// A character of a shaping run with tsume, as it is placed (shaped px, before horizontal scale). One whose own style
/// has none is here too, with nothing cut: shaped apart from its neighbours, it would lose its kerning with them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tightened {
    range: Range<usize>,
    /// Its advance, letter spacing and kerning included.
    pub(super) advance: f32,
    /// What tsume took off that advance.
    pub(super) cut: f32,
    /// The part of the cut before the ink: how far the glyphs move back.
    pub(super) before: f32,
    /// Shaped together with the character before it: the rest of a ligature, and a script whose letters join.
    joins: bool,
    /// A line may start at it.
    starts_word: bool,
}

/// The bounds of a glyph's ink, as `optical::ink_bounds` has them; `None` without ink.
type Ink = Option<[f32; 4]>;

/// The face of a shaping run, read for its glyphs' side bearings.
struct Bearings<'a> {
    font: skrifa::FontRef<'a>,
    coords: Vec<NormalizedCoord>,
    size: f32,
    /// px per font unit.
    scale: f32,
    /// Vertical type.
    column: Option<VMetrics<'a>>,
    /// The ink of the glyphs met so far (px), by glyph and the bits of its slant.
    ink: RefCell<HashMap<(u32, u32), Ink>>,
}

impl<'a> Bearings<'a> {
    /// `None` when the face can't be read.
    fn new(run: &'a Run<'_, RunBrush>, vertical: bool) -> Option<Self> {
        let font = skrifa::FontRef::from_index(run.font().data.as_ref(), run.font().index).ok()?;
        let coords: Vec<NormalizedCoord> = run.normalized_coords().iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let size = run.font_size();
        let upem = f32::from(font.metrics(Size::unscaled(), LocationRef::new(&coords)).units_per_em).max(1.0);
        let column = vertical.then(|| VMetrics::new(run.font(), run.normalized_coords(), size));
        Some(Self { font, coords, size, scale: size / upem, column, ink: RefCell::default() })
    }

    fn width(&self, id: u32) -> f32 {
        self.font.glyph_metrics(Size::new(self.size), LocationRef::new(&self.coords)).advance_width(skrifa::GlyphId::new(id)).unwrap_or(0.0)
    }

    /// The blank before and after the ink of glyph `id` along the line. `upright` is the cell of a glyph standing
    /// upright in a column. `slant` is how far the ink leans along the line per unit of height.
    fn of_glyph(&self, id: u32, upright: Option<f32>, slant: f32) -> Option<(f32, f32)> {
        let read = || crate::optical::ink_bounds(&self.font, &self.coords, id, slant).map(|ink| ink.map(|v| v * self.scale));
        let ink = (*self.ink.borrow_mut().entry((id, slant.to_bits())).or_insert_with(read))?;
        Some(match (&self.column, upright) {
            (Some(column), Some(cell)) => {
                let origin = column.origin(id);
                (origin - ink[3], cell - (origin - ink[1]))
            }
            _ => (ink[0], self.width(id) - ink[2]),
        })
    }

    /// The blank before and after the ink of `cluster`, whose text is `text`: that of its first and its last glyph with
    /// a width (a mark on a letter has none). A side the ink reaches past has no blank. `roman_cell` is the cell of a
    /// roman character standing upright in a column, and `slant` as in [`Self::of_glyph`].
    fn of(&self, cluster: &Cluster<'_, RunBrush>, text: &str, roman_cell: f32, slant: f32) -> (f32, f32) {
        let ids: Vec<u32> = cluster.glyphs().map(|g| g.id).filter(|&id| self.width(id) > 0.0).collect();
        let (Some(&first), Some(&last)) = (ids.first(), ids.last()) else { return (0.0, 0.0) };
        let roman = text.chars().next().is_some_and(upright_roman);
        let side = |id: u32| self.of_glyph(id, self.stands_upright(cluster, id, text).then(|| if roman { roman_cell } else { self.width(id) }), slant);
        let blank = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        (side(first).map_or(0.0, |s| blank(s.0)), side(last).map_or(0.0, |s| blank(s.1)))
    }

    fn stands_upright(&self, cluster: &Cluster<'_, RunBrush>, id: u32, text: &str) -> bool {
        let Some(column) = &self.column else { return false };
        let class = cluster.first_style().brush.1;
        class == VClass::Upright as u8 || (class == VClass::AlternateOrRotate as u8 && text.chars().next().and_then(|c| column.cmap(c)) != Some(id))
    }
}

/// The shaping runs of `layout`, one of which can be several glyph runs of a line.
fn each_run(layout: &Layout<RunBrush>, mut f: impl FnMut(&Run<'_, RunBrush>)) {
    for line in layout.lines() {
        let mut last = None;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(gr) = item else { continue };
            if last.replace(gr.run().index()) != Some(gr.run().index()) {
                f(gr.run());
            }
        }
    }
}

/// How far the glyphs of `st` lean per unit of height (shaped px, before horizontal scale), as the renderer slants them.
/// `made_up` is the slant (degrees) it gives a face that has none of its own.
fn slant(st: &CharStyle, made_up: f32) -> f32 {
    let degrees = if st.faux_italic { FAUX_ITALIC_DEG } else { 0.0 } + made_up;
    let (across, up) = (effective_horizontal_scale(st), if st.vertical_scale > 0.0 { st.vertical_scale } else { 1.0 });
    if across > 0.0 { degrees.to_radians().tan() * up / across } else { 0.0 }
}

/// `tsume` as layout takes it: 0 to 1, and 0 for a value that is no number.
pub(super) fn share(tsume: f32) -> f32 {
    if tsume.is_finite() { tsume.clamp(0.0, 1.0) } else { 0.0 }
}

impl Para<'_> {
    /// The tightened character that starts at paragraph text offset `at`.
    pub(super) fn tightened_at(&self, at: usize) -> Option<Tightened> {
        let tightened = self.tightened.borrow();
        tightened.binary_search_by_key(&at, |t| t.range.start).ok().and_then(|i| tightened.get(i)).cloned()
    }

    /// Measures the characters tsume tightens on `layout`, the paragraph's first shaping broken without a width limit
    /// (so every character is on a line), for [`Self::tightened_at`]. `starts` is [`Self::line_starts`].
    /// Returns the letter spacing (px) each word is to be shaped again with, by its range, and that of the spaces.
    pub(super) fn measure_tsume(&self, layout: &Layout<RunBrush>, starts: &[usize]) -> Vec<(Range<usize>, f32)> {
        let (mut tightened, mut spacing) = (Vec::new(), Vec::new());
        let mut marker = 0.0;
        each_run(layout, |run| {
            // A hanging list marker stands outside the paragraph's width (`Para::hang_list`).
            if self.list_indent().is_some() {
                return self.measure_run(run, starts, &mut tightened, &mut spacing);
            }
            marker += run.visual_clusters().filter(|c| c.text_range().start < self.lead()).map(|c| c.advance()).sum::<f32>();
            self.measure_run(run, starts, &mut tightened, &mut spacing);
        });
        tightened.sort_unstable_by_key(|t: &Tightened| t.range.start);
        self.word_spacing(&tightened, self.word_room() - marker, &mut spacing);
        self.tightened.replace(tightened);
        spacing
    }

    /// The offsets of the paragraph text a line can start at, by the line breaker's own rules. Breaks `layout` to find
    /// them. None in point text, which is not wrapped.
    pub(super) fn line_starts(&self, layout: &mut Layout<RunBrush>) -> Vec<usize> {
        if !self.env.wraps {
            return Vec::new();
        }
        layout.break_all_lines(Some(0.0));
        layout.lines().filter(|line| line.break_reason() == parley::BreakReason::Regular).map(|line| line.text_range().end).collect()
    }

    /// Corrects the `spacing` of [`Self::measure_tsume`] by what the words it was used for on `layout` (broken without a
    /// width limit) differ from their tightened characters: they lose the kerning with a neighbour shaped apart from
    /// them. Returns whether it changed anything.
    pub(super) fn correct_spacing(&self, layout: &Layout<RunBrush>, spacing: &mut [(Range<usize>, f32)]) -> bool {
        let mut shaped: Vec<(usize, f32)> = Vec::new();
        each_run(layout, |run| shaped.extend(run.visual_clusters().map(|c| (c.text_range().start, c.advance()))));
        shaped.sort_unstable_by_key(|c| c.0);
        let tightened = self.tightened.borrow();
        let mut changed = false;
        for (range, width) in spacing {
            let first = tightened.partition_point(|t| t.range.start < range.start);
            let word = || tightened.iter().skip(first).take_while(|t| t.range.start < range.end);
            let first = shaped.partition_point(|c| c.0 < range.start);
            let now = shaped.iter().skip(first).take_while(|c| c.0 < range.end).map(|c| c.1).sum::<f32>();
            let short = word().map(|t| t.advance).sum::<f32>() - now;
            // Spaces have no tightened characters and keep their spacing.
            let count = word().count();
            if count > 0 && short.is_finite() && short.abs() > 0.01 {
                *width += short / count as f32;
                changed = true;
            }
        }
        changed
    }

    fn measure_run(&self, run: &Run<'_, RunBrush>, starts: &[usize], out: &mut Vec<Tightened>, spaces: &mut Vec<(Range<usize>, f32)>) {
        let env = self.env;
        let clusters: Vec<Cluster<'_, RunBrush>> = run.visual_clusters().collect();
        let style = |c: &Cluster<'_, RunBrush>| env.styles.get(c.first_style().brush.0 as usize);
        if !clusters.iter().any(|c| style(c).is_some_and(|st| share(st.tsume) > 0.0)) {
            return;
        }
        let Some(face) = Bearings::new(run, env.vertical) else { return };
        // A ligature's parts follow the one that holds its glyph, in both directions, and share its cut.
        for parts in clusters.chunk_by(|_, next| next.is_ligature_continuation()) {
            let Some(first) = parts.first() else { continue };
            let text = self.text_of(first.text_range());
            // The list marker is not the text's and keeps its blank, as does a hyphen drawn at a line's end.
            if parts.iter().any(|c| c.text_range().start < self.lead() || self.is_soft_hyphen(&c.text_range())) {
                continue;
            }
            if text.chars().all(char::is_whitespace) {
                // The words beside a space have another spacing and no longer kern with it, so its own keeps that.
                if first.is_space_or_nbsp() && self.tabs.binary_search(&first.text_range().start).is_err() {
                    // The paragraph's word spacing is still added to it.
                    let word = self.added_spacing(env.style_at(self.map_offset(first.text_range().start))).1;
                    spaces.push((first.text_range(), first.advance() - word - first.glyphs().map(|g| face.width(g.id)).sum::<f32>()));
                }
                continue;
            }
            let Some(st) = style(first) else { continue };
            let em = st.size_pt * env.k;
            let (before, after) = if share(st.tsume) > 0.0 { face.of(first, text, em, slant(st, run.synthesis().skew().unwrap_or(0.0))) } else { (0.0, 0.0) };
            let made_up = synthetic_bold(run.synthesis().embolden(), st.weight, run.font_attrs().weight.value());
            let widened = if made_up && !st.faux_bold { FAUX_BOLD_EM * run.font_size() } else { faux_bold_spacing_em(st) * em };
            let upright = first.glyphs().next().is_some_and(|g| face.stands_upright(first, g.id, text));
            let bold = widened / if upright { 2.0 } else { 4.0 };
            let [before, after] = [before, after].map(|blank| (blank - bold).max(0.0) * share(st.tsume));
            let cut = (before + after) / parts.len() as f32;
            for (i, c) in parts.iter().enumerate() {
                let range = c.text_range();
                // Upright roman characters stand in cells of one em, which only the next shaping gives them.
                let advance = self.roman_at(range.start).map_or(c.advance(), |(_, track, em, _)| em + track) - cut;
                let joins = i > 0 || self.text_of(range.clone()).chars().next().is_some_and(joins_letters);
                let starts_word = i == 0 && starts.binary_search(&range.start).is_ok();
                out.push(Tightened { range, advance, cut, before: if i == 0 { before } else { 0.0 }, joins, starts_word });
            }
        }
    }

    /// The width (shaped px) up to which a word is never broken inside: that of the paragraph's narrowest line. Only
    /// a box breaks words.
    fn word_room(&self) -> f32 {
        self.avail.map_or(f32::INFINITY, |line| (line - self.first_indent.max(0.0)) / self.break_scale)
    }

    /// The upright roman character at paragraph text offset `at`.
    fn roman_at(&self, at: usize) -> Option<&(Range<usize>, f32, f32, usize)> {
        self.roman.binary_search_by_key(&at, |r| r.0.start).ok().and_then(|i| self.roman.get(i))
    }

    /// Adds each word's letter spacing to `out`. Lines are broken on it, so a word ends wherever a line can end: most CJK
    /// characters of a box are words of their own. A word wider than `room` is broken inside. Styles that differ in
    /// nothing the spacing depends on (a colour) share it, as they share a shaping run; joined letters do so with another
    /// tsume too. The upright roman characters have their own spacing (`Para::roman`).
    fn word_spacing(&self, tightened: &[Tightened], room: f32, out: &mut Vec<(Range<usize>, f32)>) {
        let env = self.env;
        let run = |t: &Tightened| env.style_at(self.map_offset(t.range.start));
        let style = |t: &Tightened| env.styles.get(run(t));
        let base = |t: &Tightened| style(t).map(|st| letter_spacing(st, (st.size_pt * env.k).max(0.001), env.vertical) + self.added_spacing(run(t)).0);
        let tsume = |t: &Tightened| style(t).map(|st| st.tsume);
        let own = |t: &Tightened| self.roman_at(t.range.start).is_some();
        for word in tightened.chunk_by(|a, b| a.range.end == b.range.start && !b.starts_word) {
            // A word too long for a line is broken anywhere, so its characters get their own widths already now.
            let long = word.iter().map(|t| t.advance).sum::<f32>() > room;
            let parts = word.chunk_by(|a, b| !own(a) && !own(b) && base(a) == base(b) && (b.joins || (!long && tsume(a) == tsume(b))));
            for part in parts.filter(|part| !part.first().is_some_and(own)) {
                let (Some(first), Some(last)) = (part.first(), part.last()) else { continue };
                let Some(base) = base(first) else { continue };
                let cut = part.iter().map(|t| t.cut).sum::<f32>() / part.len() as f32;
                out.push((first.range.start..last.range.end, base - cut));
            }
        }
    }
}

/// Whether `c` is of a script whose letters join: Arabic, Syriac, N'Ko, Mandaic, Mongolian, Phags-pa, Manichaean, Psalter
/// Pahlavi, Hanifi Rohingya, Sogdian, Old Uyghur, Chorasmian and Adlam.
fn joins_letters(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{077F}' | '\u{07C0}'..='\u{07FF}' | '\u{0840}'..='\u{08FF}' | '\u{1800}'..='\u{18AF}' | '\u{A840}'..='\u{A87F}'
        | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}' | '\u{10AC0}'..='\u{10AFF}' | '\u{10B80}'..='\u{10BAF}'
        | '\u{10D00}'..='\u{10D3F}' | '\u{10F30}'..='\u{10FDF}' | '\u{1E900}'..='\u{1E95F}')
}
