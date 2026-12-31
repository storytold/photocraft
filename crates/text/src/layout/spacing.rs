//! A paragraph's word spacing, letter spacing and glyph scaling (#29156): what the desired values are shares of.
//! Lines that are not justified are set with them; justified lines start from them (see `limits`).

use std::collections::HashMap;
use std::ops::Range;

use parley::StyleProperty;
use photocraft_doc::text::{CharStyle, ParagraphStyle, TextRun};

use super::style::{SmallCapsMode, effective_horizontal_scale, style_props};
use super::{FontDb, Layouter};

/// Multiplies the horizontal scale of each run by the glyph scaling of the paragraph it is in, cutting runs at paragraph
/// starts. Runs stay as they are when no paragraph scales its glyphs.
pub(super) fn scale_glyphs(runs: &mut Vec<TextRun>, styles: &mut Vec<CharStyle>, paragraphs: &[Range<usize>], pstyles: &[&ParagraphStyle]) {
    let scales: Vec<f32> = pstyles.iter().map(|p| p.desired_spacing().glyph).collect();
    if scales.iter().all(|&s| s == 1.0) {
        return;
    }
    let (old_runs, old_styles) = (std::mem::take(runs), std::mem::take(styles));
    let last = paragraphs.len().saturating_sub(1);
    let mut push = |len: usize, style: &CharStyle, paragraph: usize| {
        let scale = scales.get(paragraph).copied().unwrap_or(1.0);
        let style = CharStyle { horizontal_scale: effective_horizontal_scale(style) * scale, ..style.clone() };
        runs.push(TextRun { len, style: style.clone() });
        styles.push(style);
    };
    let (mut at, mut p) = (0, 0);
    for (run, style) in old_runs.iter().zip(&old_styles) {
        let end = at + run.len;
        loop {
            while p < last && paragraphs[p].end <= at {
                p += 1;
            }
            let to = if p == last { end } else { end.min(paragraphs[p].end) };
            push(to - at, style, p);
            at = to;
            if at >= end {
                break;
            }
        }
    }
    // An empty last paragraph has no character of its own to carry its scale (a list marker is drawn in it).
    if p < last
        && let Some(style) = old_styles.last()
    {
        push(0, style, last);
    }
}

impl Layouter {
    /// The width of each run's space (px, before horizontal scale), empty when no paragraph sets word or letter spacing
    /// or is justified.
    pub(super) fn space_widths(&mut self, fonts: &mut FontDb, styles: &[CharStyle], pstyles: &[&ParagraphStyle], k: f32) -> Vec<f32> {
        if pstyles.iter().all(|p| p.desired_spacing().word == 1.0 && p.desired_spacing().letter == 0.0 && !p.align.is_justified()) {
            return Vec::new();
        }
        let fallback: Vec<String> = fonts.fallback_stack().map(str::to_string).collect();
        // The style but its colour is the key: language, kerning and ligature settings can change the space too.
        let color = CharStyle::default().color;
        let mut known: HashMap<String, f32> = HashMap::new();
        styles
            .iter()
            .map(|st| *known.entry(format!("{:?}", CharStyle { color, ..st.clone() })).or_insert_with(|| self.space_width(fonts, st, k, &fallback)))
            .collect()
    }

    /// The width the shaper gives a space in `st`, without the style's own spacing.
    fn space_width(&mut self, fonts: &mut FontDb, st: &CharStyle, k: f32, fallback: &[String]) -> f32 {
        let mut b = self.lcx.ranged_builder(&mut fonts.fcx, " ", 1.0, false);
        for p in style_props(st, (false, false), k, fallback, 0, SmallCapsMode::None, false) {
            b.push_default(p);
        }
        b.push_default(StyleProperty::LetterSpacing(0.0));
        let mut layout = b.build(" ");
        layout.break_all_lines(None);
        let width: f32 = layout.lines().map(|line| line.metrics().advance).sum();
        if width.is_finite() { width.max(0.0) } else { 0.0 }
    }
}
