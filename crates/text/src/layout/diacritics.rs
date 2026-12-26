//! The diacritic positions of a character style (#32331): how far the marks of Arabic and Hebrew text move from where
//! the font puts them. Measured in the reference application, in thousandths of an em:
//!
//! - The horizontal position moves every such mark along the line, to the right for a positive value.
//! - The vertical position moves an Arabic vowel mark away from its letter by what it is above 100: a mark above the
//!   letter up, a mark below it down. Hamza, the Quranic annotation signs and Hebrew points keep their height.
//! - Marks of other scripts stay.

use parley::Run;
use photocraft_doc::text::{CharStyle, DIACRITIC_Y_DEFAULT};
use skrifa::raw::TableProvider;
use skrifa::raw::types::GlyphId16;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use super::RunBrush;
use super::style::effective_horizontal_scale;

/// How a mark follows the diacritic positions of its style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// The horizontal position only.
    Across,
    /// Both; it sits above its letter.
    Above,
    /// Both; it sits below its letter.
    Below,
}

/// How `ch` follows the diacritic positions; `None` for what they leave alone.
fn mark(ch: char) -> Option<Mark> {
    Some(match u32::from(ch) {
        0x061A | 0x064D | 0x0650 | 0x0656 | 0x065C | 0x065F => Mark::Below,
        0x0616..=0x0619 | 0x064B..=0x0653 | 0x0657..=0x065E | 0x0670 | 0x06E4 => Mark::Above,
        0x0610..=0x0615 | 0x0654 | 0x0655 | 0x06D6..=0x06DC | 0x06DF..=0x06E3 | 0x06E7 | 0x06E8 | 0x06EA..=0x06ED => Mark::Across,
        0x0591..=0x05BD | 0x05BF | 0x05C1 | 0x05C2 | 0x05C4 | 0x05C5 | 0x05C7 => Mark::Across,
        _ => return None,
    })
}

/// A stored position the layout can use: a file may hold any number.
fn position(value: f32, default: f32) -> f32 {
    if value.is_finite() { value.clamp(-1000.0, 1000.0) } else { default }
}

/// The offset (px along the line, px down) of a mark of `kind` set at `size_px` in `style`.
pub(super) fn offset(kind: Mark, style: &CharStyle, size_px: f32) -> (f32, f32) {
    let em = size_px / 1000.0;
    let away = (position(style.diacritic_y, DIACRITIC_Y_DEFAULT) - DIACRITIC_Y_DEFAULT) * em;
    let away = if style.vertical_scale > 0.0 { away * style.vertical_scale } else { away };
    let down = match kind {
        Mark::Across => 0.0,
        Mark::Above => -away,
        Mark::Below => away,
    };
    (position(style.diacritic_x, 0.0) * em * effective_horizontal_scale(style), down)
}

/// The mark each glyph of `run` draws, in the order its visual clusters give the glyphs. Empty when no style of the run
/// moves its marks. `text_of` gives the shaped text of a cluster's range.
pub(super) fn glyph_marks<'t>(run: &Run<'_, RunBrush>, styles: &[CharStyle], text_of: impl Fn(std::ops::Range<usize>) -> &'t str) -> Vec<Option<Mark>> {
    let moves = |s: &CharStyle| s.diacritic_x != 0.0 || s.diacritic_y != DIACRITIC_Y_DEFAULT;
    if !run.clusters().any(|c| styles.get(c.first_style().brush.0 as usize).is_some_and(moves)) {
        return Vec::new();
    }
    // A letter and its marks are shaped together: the glyphs belong to one cluster and the other characters' clusters,
    // which follow it in visual order, have none.
    let mut groups: Vec<(Vec<u32>, Vec<(usize, char)>, bool)> = Vec::new();
    for c in run.visual_clusters() {
        let glyphs: Vec<u32> = c.glyphs().map(|g| g.id).collect();
        let range = c.text_range();
        let chars = text_of(range.clone()).char_indices().map(|(i, ch)| (range.start + i, ch));
        match groups.last_mut().filter(|_| glyphs.is_empty()) {
            Some((_, text, _)) => text.extend(chars),
            None => groups.push((glyphs, chars.collect(), c.is_rtl())),
        }
    }
    let font = FontRef::from_index(run.font().data.as_ref(), run.font().index).ok();
    groups
        .into_iter()
        .flat_map(|(glyphs, mut chars, rtl)| {
            chars.sort_unstable_by_key(|&(at, _)| at);
            let marks: Vec<(char, Mark)> = chars.iter().filter_map(|&(_, ch)| Some((ch, mark(ch)?))).collect();
            match &font {
                Some(font) if !marks.is_empty() => assign(font, &glyphs, marks, chars.len(), rtl),
                _ => vec![None; glyphs.len()],
            }
        })
        .collect()
}

/// Which of `marks` (in text order) each of `glyphs` (in visual order), shaped from `chars` characters, draws. A glyph
/// the font maps a mark's character to is that mark. Fonts also draw marks with other glyphs, and dots of letters with
/// mark glyphs: those come before the letter's marks in the text, so the rest pair up from the end.
fn assign(font: &FontRef<'_>, glyphs: &[u32], mut marks: Vec<(char, Mark)>, chars: usize, rtl: bool) -> Vec<Option<Mark>> {
    let only_marks = marks.len() == chars;
    let classes = font.gdef().ok().and_then(|t| t.glyph_class_def()).and_then(|c| c.ok());
    let is_mark = |id: u32| only_marks || classes.as_ref().is_some_and(|c| u16::try_from(id).is_ok_and(|id| c.get(GlyphId16::new(id)) == 3));
    let charmap = font.charmap();
    let mut out = vec![None; glyphs.len()];
    let mut rest = Vec::new();
    for (slot, &id) in out.iter_mut().zip(glyphs) {
        match marks.iter().position(|&(ch, _)| charmap.map(ch) == Some(GlyphId::new(id))) {
            Some(i) => *slot = Some(marks.remove(i).1),
            None if is_mark(id) => rest.push(slot),
            None => {}
        }
    }
    if rtl {
        rest.reverse();
    }
    // Fewer glyphs than marks: a ligature of marks goes with its first.
    let extra = rest.len().saturating_sub(marks.len());
    for (slot, (_, kind)) in rest.into_iter().skip(extra).zip(marks) {
        *slot = Some(kind);
    }
    out
}

#[cfg(test)]
mod tests {
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::{CharStyle, TextRun};

    /// #32331, as measured: the marks move by thousandths of an em, the vertical position takes a mark above its letter
    /// up and one below it down, Hebrew points only move along the line, and letters and Latin accents stay.
    #[test]
    fn diacritic_positions_move_the_marks_alone() {
        let mut e = crate::TextEngine::new();
        let mut placed = |text: &str, diacritic_x: f32, diacritic_y: f32| {
            let style = CharStyle { font_family: "Inter".into(), size_pt: 100.0, diacritic_x, diacritic_y, ..Default::default() };
            let layer = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
            e.layout(&layer, 72.0).glyphs.iter().map(|g| (g.id, g.x, g.y)).collect::<Vec<_>>()
        };
        // (text, how its one mark moves in px at 100 px for +300 and 100 + 200)
        for (text, dx, dy) in [("\u{628}\u{64E}", 30.0, -20.0), ("\u{628}\u{650}", 30.0, 20.0), ("\u{5D1}\u{5B8}", 30.0, 0.0), ("x\u{301}", 0.0, 0.0)] {
            let (rest, moved) = (placed(text, 0.0, 100.0), placed(text, 300.0, 300.0));
            if rest.len() < 2 || rest.iter().any(|g| g.0 == 0) {
                eprintln!("skipping {text:?}: no installed font draws it as a letter and a mark");
                continue;
            }
            let shifts: Vec<(f32, f32)> = rest.iter().zip(&moved).map(|(a, b)| (b.1 - a.1, b.2 - a.2)).collect();
            let still = shifts.iter().filter(|s| s.0.abs() < 0.01 && s.1.abs() < 0.01).count();
            let marks = shifts.iter().filter(|s| (s.0 - dx).abs() < 0.01 && (s.1 - dy).abs() < 0.01).count();
            let expected = if dx == 0.0 { (shifts.len(), shifts.len()) } else { (shifts.len() - 1, 1) };
            assert_eq!((still, marks), expected, "{text:?}: {shifts:?}");
        }
    }
}
