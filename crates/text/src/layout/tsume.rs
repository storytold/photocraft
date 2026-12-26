//! Tsume (#32330): the share of the blank beside a character that its style takes away, on both sides along the line.
//!
//! Measured on the reference application: each side bearing of a glyph shrinks by the setting's share, so at 100 % a
//! character takes only the width of its ink (its height, standing upright in a column). A side the ink reaches past
//! keeps its overhang, a character without ink (a space) keeps its width, and tracking, kerning, proportional CJK
//! widths and horizontal scale apply to what is left. Faux bold's heavier ink leaves less blank: measured, half of what
//! it widens the character by.

use std::ops::Range;

use parley::layout::Cluster;
use parley::{Layout, PositionedLayoutItem, Run};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};

use super::shaping::Para;
use super::style::{faux_bold_spacing_em, letter_spacing};
use super::vertical::VMetrics;
use super::{RunBrush, VClass};

/// The blank tsume takes from a cluster (shaped px, before horizontal scale).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Trim {
    /// From before the ink: how far the glyphs move back.
    pub(super) before: f32,
    /// From after the ink.
    pub(super) after: f32,
}

/// The face of a shaping run, read for its glyphs' side bearings.
pub(super) struct Bearings<'a> {
    font: skrifa::FontRef<'a>,
    coords: Vec<NormalizedCoord>,
    size: f32,
    /// px per font unit.
    scale: f32,
    /// Vertical type.
    column: Option<VMetrics<'a>>,
}

impl<'a> Bearings<'a> {
    /// `None` when the face can't be read.
    fn new(run: &'a Run<'_, RunBrush>, vertical: bool) -> Option<Self> {
        let font = skrifa::FontRef::from_index(run.font().data.as_ref(), run.font().index).ok()?;
        let coords: Vec<NormalizedCoord> = run.normalized_coords().iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let size = run.font_size();
        let upem = f32::from(font.metrics(Size::unscaled(), LocationRef::new(&coords)).units_per_em).max(1.0);
        let column = vertical.then(|| VMetrics::new(run.font(), run.normalized_coords(), size));
        Some(Self { font, coords, size, scale: size / upem, column })
    }

    /// The blank before and after the ink of `cluster`, along the line; a side the ink reaches past has none.
    /// `text` is the cluster's own.
    fn of(&self, cluster: &Cluster<'_, RunBrush>, text: &str) -> Option<Trim> {
        let widths = self.font.glyph_metrics(Size::new(self.size), LocationRef::new(&self.coords));
        let width = |id: u32| widths.advance_width(skrifa::GlyphId::new(id)).unwrap_or(0.0);
        // Marks on a letter have no width of their own: the letter's blank counts.
        let glyph = cluster.glyphs().max_by(|a, b| width(a.id).total_cmp(&width(b.id)))?;
        let ink = crate::optical::ink_bounds(&self.font, &self.coords, glyph.id)?.map(|v| v * self.scale);
        let (before, after) = match &self.column {
            Some(column) if self.stands_upright(column, cluster, glyph.id, text) => {
                // Roman characters stand in a cell of one em, the others in the cell they are shaped with.
                let roman = text.chars().next().is_some_and(super::shaping::upright_roman);
                let cell = if roman { self.size } else { width(glyph.id) };
                let origin = column.origin(glyph.id);
                (origin - ink[3], cell - (origin - ink[1]))
            }
            _ => (ink[0], width(glyph.id) - ink[2]),
        };
        let blank = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Some(Trim { before: blank(before), after: blank(after) })
    }

    fn stands_upright(&self, column: &VMetrics<'_>, cluster: &Cluster<'_, RunBrush>, id: u32, text: &str) -> bool {
        let class = cluster.first_style().brush.1;
        class == VClass::Upright as u8 || (class == VClass::AlternateOrRotate as u8 && text.chars().next().and_then(|c| column.cmap(c)) != Some(id))
    }
}

/// `tsume` as layout takes it: 0 to 1, and 0 for a value that is no number.
pub(super) fn share(tsume: f32) -> f32 {
    if tsume.is_finite() { tsume.clamp(0.0, 1.0) } else { 0.0 }
}

impl Para<'_> {
    /// The face of `run` where a style in it sets tsume; `None` for a run without, which needs no reading.
    pub(super) fn tsume_bearings<'a>(&self, run: &'a Run<'_, RunBrush>) -> Option<Bearings<'a>> {
        let sets = |c: Cluster<'_, RunBrush>| self.env.styles.get(c.first_style().brush.0 as usize).is_some_and(|s| share(s.tsume) > 0.0);
        run.visual_clusters().any(sets).then(|| Bearings::new(run, self.env.vertical)).flatten()
    }

    /// What tsume takes from `cluster`. The list marker is not the text's and keeps its blank, as does a hyphen drawn
    /// at a line's end.
    pub(super) fn tsume_trim(&self, face: &Bearings<'_>, cluster: &Cluster<'_, RunBrush>) -> Trim {
        let range = cluster.text_range();
        let Some(style) = self.env.styles.get(cluster.first_style().brush.0 as usize) else { return Trim::default() };
        let tsume = share(style.tsume);
        if tsume <= 0.0 || range.start < self.lead() || cluster.is_ligature_continuation() || self.is_soft_hyphen(&range) {
            return Trim::default();
        }
        let blank = face.of(cluster, self.text_of(range)).unwrap_or_default();
        let bold = faux_bold_spacing_em(style) * face.size / 4.0;
        Trim { before: (blank.before - bold).max(0.0) * tsume, after: (blank.after - bold).max(0.0) * tsume }
    }

    /// Each character of the broken `layout` that tsume takes blank from: its range and how much, by range.
    pub(super) fn tsume_cuts(&self, layout: &Layout<RunBrush>) -> Vec<(Range<usize>, f32)> {
        let mut cuts = Vec::new();
        let mut last = None;
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(gr) = item else { continue };
                let run = gr.run();
                // A shaping run on one line can be several glyph runs.
                if last.replace((line.text_range().start, run.index())) == Some((line.text_range().start, run.index())) {
                    continue;
                }
                let Some(face) = self.tsume_bearings(run) else { continue };
                for c in run.visual_clusters() {
                    let trim = self.tsume_trim(&face, &c);
                    if trim != Trim::default() {
                        cuts.push((c.text_range(), trim.before + trim.after));
                    }
                }
            }
        }
        cuts.sort_unstable_by_key(|(range, _)| range.start);
        cuts
    }

    /// The letter spacing of the character at paragraph text offset `at` without tsume.
    pub(super) fn spacing_at(&self, at: usize) -> f32 {
        let env = self.env;
        let st = &env.styles[env.style_at(self.map_offset(at))];
        letter_spacing(st, (st.size_pt * env.k).max(0.001), env.vertical)
    }
}
