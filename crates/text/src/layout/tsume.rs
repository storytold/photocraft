//! Tsume (#32330): the share of the blank beside a character that its style takes away, on both sides along the line.
//!
//! Measured on the reference application: each side bearing of a glyph shrinks by the setting's share, so at 100 % a
//! character takes only the width of its ink (its height, standing upright in a column). A side the ink reaches past
//! keeps its overhang, a character without ink (a space) keeps its width, and tracking, kerning, proportional CJK
//! widths and horizontal scale apply to what is left. Heavier ink leaves less blank: measured on horizontal faux bold,
//! half of what it widens the character by; the same is taken for a weight the renderer makes up, and in a column.
//!
//! The first shaping of a paragraph is measured. A different letter spacing would start a new shaping run and lose the
//! font's kerning, ligatures and joining there, so each word is shaped again with one spacing that makes it as wide as
//! its tightened characters together, for the lines to be broken at. Its characters then get their own places through
//! the line's kerning (`KernSlot::tsume`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use parley::layout::Cluster;
use parley::{Layout, PositionedLayoutItem, Run};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};

use super::shaping::{Para, upright_roman};
use super::style::{FAUX_BOLD_EM, faux_bold_spacing_em, letter_spacing, synthetic_bold};
use super::vertical::VMetrics;
use super::{RunBrush, VClass};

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
    /// Shaped together with the character before it: the rest of a ligature, and right-to-left text, which can join.
    joins: bool,
}

/// The face of a shaping run, read for its glyphs' side bearings.
struct Bearings<'a> {
    font: skrifa::FontRef<'a>,
    coords: Vec<NormalizedCoord>,
    size: f32,
    /// px per font unit.
    scale: f32,
    /// Vertical type.
    column: Option<VMetrics<'a>>,
    /// The ink of the glyphs met so far (px).
    ink: RefCell<HashMap<u32, Option<[f32; 4]>>>,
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
    /// upright in a column.
    fn of_glyph(&self, id: u32, upright: Option<f32>) -> Option<(f32, f32)> {
        let read = || crate::optical::ink_bounds(&self.font, &self.coords, id).map(|ink| ink.map(|v| v * self.scale));
        let ink = (*self.ink.borrow_mut().entry(id).or_insert_with(read))?;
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
    /// roman character standing upright in a column.
    fn of(&self, cluster: &Cluster<'_, RunBrush>, text: &str, roman_cell: f32) -> (f32, f32) {
        let ids: Vec<u32> = cluster.glyphs().map(|g| g.id).filter(|&id| self.width(id) > 0.0).collect();
        let (Some(&first), Some(&last)) = (ids.first(), ids.last()) else { return (0.0, 0.0) };
        let roman = text.chars().next().is_some_and(upright_roman);
        let side = |id: u32| self.of_glyph(id, self.stands_upright(cluster, id, text).then(|| if roman { roman_cell } else { self.width(id) }));
        let blank = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        (side(first).map_or(0.0, |s| blank(s.0)), side(last).map_or(0.0, |s| blank(s.1)))
    }

    fn stands_upright(&self, cluster: &Cluster<'_, RunBrush>, id: u32, text: &str) -> bool {
        let Some(column) = &self.column else { return false };
        let class = cluster.first_style().brush.1;
        class == VClass::Upright as u8 || (class == VClass::AlternateOrRotate as u8 && text.chars().next().and_then(|c| column.cmap(c)) != Some(id))
    }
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
    /// (so every character is on a line), for [`Self::tightened_at`]. Returns the letter spacing (px) each word is to be
    /// shaped again with, by its range, and that of the spaces.
    pub(super) fn measure_tsume(&self, layout: &Layout<RunBrush>) -> Vec<(Range<usize>, f32)> {
        let (mut tightened, mut spacing) = (Vec::new(), Vec::new());
        for line in layout.lines() {
            let mut last = None;
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(gr) = item else { continue };
                // A shaping run can be several glyph runs.
                if last.replace(gr.run().index()) != Some(gr.run().index()) {
                    self.measure_run(gr.run(), &mut tightened, &mut spacing);
                }
            }
        }
        tightened.sort_unstable_by_key(|t: &Tightened| t.range.start);
        self.word_spacing(&tightened, &mut spacing);
        self.tightened.replace(tightened);
        spacing
    }

    fn measure_run(&self, run: &Run<'_, RunBrush>, out: &mut Vec<Tightened>, spaces: &mut Vec<(Range<usize>, f32)>) {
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
                    spaces.push((first.text_range(), first.advance() - first.glyphs().map(|g| face.width(g.id)).sum::<f32>()));
                }
                continue;
            }
            let Some(st) = style(first) else { continue };
            let em = st.size_pt * env.k;
            let (before, after) = if share(st.tsume) > 0.0 { face.of(first, text, em) } else { (0.0, 0.0) };
            let made_up = synthetic_bold(run.synthesis().embolden(), st.weight, run.font_attrs().weight.value());
            let bold = if made_up && !st.faux_bold { FAUX_BOLD_EM * run.font_size() } else { faux_bold_spacing_em(st) * em } / 4.0;
            let [before, after] = [before, after].map(|blank| (blank - bold).max(0.0) * share(st.tsume));
            let cut = (before + after) / parts.len() as f32;
            for (i, c) in parts.iter().enumerate() {
                let range = c.text_range();
                // Upright roman characters stand in cells of one em, which only the next shaping gives them.
                let advance = self.roman_at(range.start).map_or(c.advance(), |(_, track, em, _)| em + track) - cut;
                out.push(Tightened { range, advance, cut, before: if i == 0 { before } else { 0.0 }, joins: i > 0 || c.is_rtl() });
            }
        }
    }

    /// The upright roman character at paragraph text offset `at`.
    fn roman_at(&self, at: usize) -> Option<&(Range<usize>, f32, f32, usize)> {
        self.roman.binary_search_by_key(&at, |r| r.0.start).ok().and_then(|i| self.roman.get(i))
    }

    /// Adds each word's letter spacing to `out`. Lines are broken on it, so a word ends wherever a line can end: a CJK
    /// character is a word of its own. Styles that differ in nothing the spacing depends on (a colour) share a word, as
    /// they share a shaping run. The upright roman characters have their own spacing (`Para::roman`).
    fn word_spacing(&self, tightened: &[Tightened], out: &mut Vec<(Range<usize>, f32)>) {
        let env = self.env;
        let style = |t: &Tightened| env.styles.get(env.style_at(self.map_offset(t.range.start)));
        let base = |t: &Tightened| style(t).map(|st| (letter_spacing(st, (st.size_pt * env.k).max(0.001), env.vertical), st.tsume));
        let own = |t: &Tightened| self.roman_at(t.range.start).is_some();
        let ends = |t: &Tightened| self.text_of(t.range.clone()).chars().next_back().is_some_and(ends_word);
        let starts = |t: &Tightened| self.text_of(t.range.clone()).chars().next().is_some_and(breaks_inside);
        let words = tightened
            .chunk_by(|a, b| a.range.end == b.range.start && !own(a) && !own(b) && base(a) == base(b) && (b.joins || !(ends(a) || starts(a) || starts(b))));
        for word in words.filter(|word| !word.first().is_some_and(own)) {
            // A word too long for a line is broken anywhere. Half a line, as a first-line indent and scale can leave less.
            let long = self.avail.is_some_and(|line| word.iter().map(|t| t.advance).sum::<f32>() > line * 0.5);
            for part in word.chunk_by(|_, b| b.joins || !long) {
                let (Some(first), Some(last)) = (part.first(), part.last()) else { continue };
                let Some((base, _)) = base(first) else { continue };
                let cut = part.iter().map(|t| t.cut).sum::<f32>() / part.len() as f32;
                out.push((first.range.start..last.range.end, base - cut));
            }
        }
    }
}

/// Whether a line can end after `c` inside a word.
fn ends_word(c: char) -> bool {
    matches!(c, '-' | '/' | '\u{2010}' | '\u{2012}'..='\u{2014}')
}

/// Whether text of `c`'s script can be broken between any two characters, having no spaces between words: CJK, and Thai,
/// Lao, Myanmar and Khmer.
fn breaks_inside(c: char) -> bool {
    crate::cjk::classify(c).is_some() || matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}')
}
