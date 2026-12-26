//! The text box of a single line of horizontal type: what the reference application frames it by.

use super::TextLayout;
use super::style::SCRIPT_SIZE;
use photocraft_doc::text::FontBaseline;

impl TextLayout {
    /// The text box (x0, y0, x1, y1) of a layout of one horizontal line, text space (#20136).
    /// Measured: across, the line's advance extent. Up, each run reaches half its em plus half its
    /// font's cap height above the baseline (an em box centred on the capitals); down, as far as
    /// the font's bounding box. Neither depends on the letters or the leading. Vertical scale
    /// stretches both and baseline shift moves them; superscript and subscript shift them without
    /// shrinking them. The furthest run on each side counts. `None` for no line, several, or
    /// vertical type.
    pub fn type_box(&self) -> Option<[f32; 4]> {
        let [line] = self.lines.as_slice() else { return None };
        if self.vertical {
            return None;
        }
        let mut reach: Option<(f32, f32)> = None;
        let mut last = None;
        for g in &self.glyphs {
            if last.replace((g.face, g.style)) == Some((g.face, g.style)) {
                continue;
            }
            if let Some((up, down)) = self.run_reach(g.face, g.style) {
                reach = Some(reach.map_or((up, down), |(u, d)| (u.max(up), d.max(down))));
            }
        }
        let (up, down) = reach.unwrap_or((line.ascent, line.descent));
        Some([line.x0, line.baseline - up, line.x1, line.baseline + down])
    }

    /// How far glyphs of `face` in run `style` reach above and below the baseline for
    /// [`Self::type_box`]. `None` when the font gives no usable metrics.
    fn run_reach(&self, face: u32, style: u32) -> Option<(f32, f32)> {
        use skrifa::MetadataProvider;
        let face = self.faces.get(face as usize)?;
        let st = self.styles.get(style as usize)?;
        let font = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index).ok()?;
        let coords: Vec<skrifa::instance::NormalizedCoord> = face.coords.iter().map(|&c| skrifa::instance::NormalizedCoord::from_bits(c)).collect();
        let location = skrifa::instance::LocationRef::new(&coords);
        // In ems. The run's own size scales them: small capitals are set smaller than it.
        let size = skrifa::instance::Size::new(1.0);
        let m = font.metrics(size, location);
        let cap = m
            .cap_height
            .filter(|c| *c > 0.0)
            .or_else(|| font.charmap().map('H').and_then(|g| font.glyph_metrics(size, location).bounds(g)).map(|b| b.y_max))
            .unwrap_or(m.ascent * 0.75);
        let depth = m.bounds.map_or(-m.descent, |b| -b.y_min);
        let drawn = if st.baseline == FontBaseline::Normal { st.size_pt } else { st.size_pt / SCRIPT_SIZE };
        let stretch = if st.vertical_scale > 0.0 { st.vertical_scale } else { 1.0 };
        let px = drawn * self.px_per_pt * stretch;
        let shift = self.run_shift(style as usize);
        let (up, down) = ((0.5 + cap * 0.5) * px + shift, depth * px - shift);
        (up.is_finite() && down.is_finite()).then_some((up, down))
    }
}
