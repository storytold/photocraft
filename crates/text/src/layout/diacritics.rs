//! The diacritic positions of a character style (#32331): how far the marks of Arabic and Hebrew text move from where
//! the font puts them. Measured in the reference application, in thousandths of an em:
//!
//! - The horizontal position moves every such mark along the line, to the right for a positive value.
//! - The vertical position moves an Arabic vowel mark away from its letter by what it is above 100: a mark above the
//!   letter up, a mark below it down. Hebrew points, the hamza marks and most of the older Quranic annotation signs keep
//!   their height; [`mark`] lists which.
//! - A mark follows the style of its own character, not its letter's.
//! - A glyph that joins a mark above with one below keeps its height.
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
        0x08D9 | 0x08E3 | 0x08E6 | 0x08E9 | 0x08ED..=0x08EF | 0x08F2 | 0x08F6 | 0x08F9 | 0x08FA => Mark::Below,
        0x08D4..=0x08E1 | 0x08E4..=0x08FF | 0xFB1E => Mark::Above,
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
    let away = if style.vertical_scale.is_finite() && style.vertical_scale > 0.0 { away * style.vertical_scale } else { away };
    let down = match kind {
        Mark::Across => 0.0,
        Mark::Above => -away,
        Mark::Below => away,
    };
    (position(style.diacritic_x, 0.0) * em * effective_horizontal_scale(style), down)
}

/// A mark in the text: its character, how it moves and the index of its style.
type StyledMark = (char, Mark, usize);

/// The mark each glyph of `run` draws and the index of that mark's style, in the order the visual clusters give the
/// glyphs. Empty when no style of the run moves its marks. `text_of` gives the shaped text of a cluster's range.
pub(super) fn glyph_marks<'t>(
    run: &Run<'_, RunBrush>,
    styles: &[CharStyle],
    text_of: impl Fn(std::ops::Range<usize>) -> &'t str,
) -> Vec<Option<(Mark, usize)>> {
    let moves = |s: &CharStyle| s.diacritic_x != 0.0 || s.diacritic_y != DIACRITIC_Y_DEFAULT;
    if !run.clusters().any(|c| styles.get(c.first_style().brush.0 as usize).is_some_and(moves)) {
        return Vec::new();
    }
    // A letter and its marks are shaped together: the glyphs belong to one cluster and the other characters' clusters,
    // which follow it in visual order, have none.
    let mut groups: Vec<(Vec<u32>, Vec<(usize, char, usize)>, bool)> = Vec::new();
    for c in run.visual_clusters() {
        let glyphs: Vec<u32> = c.glyphs().map(|g| g.id).collect();
        let range = c.text_range();
        let style = c.first_style().brush.0 as usize;
        let chars = text_of(range.clone()).char_indices().map(|(i, ch)| (range.start + i, ch, style));
        match groups.last_mut().filter(|_| glyphs.is_empty()) {
            Some((_, text, _)) => text.extend(chars),
            None => groups.push((glyphs, chars.collect(), c.is_rtl())),
        }
    }
    let font = FontRef::from_index(run.font().data.as_ref(), run.font().index).ok();
    groups
        .into_iter()
        .flat_map(|(glyphs, mut chars, rtl)| {
            chars.sort_unstable_by_key(|&(at, ..)| at);
            let marks: Vec<StyledMark> = chars.iter().filter_map(|&(_, ch, style)| Some((ch, mark(ch)?, style))).collect();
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
fn assign(font: &FontRef<'_>, glyphs: &[u32], mut marks: Vec<StyledMark>, chars: usize, rtl: bool) -> Vec<Option<(Mark, usize)>> {
    let only_marks = marks.len() == chars;
    let classes = font.gdef().ok().and_then(|t| t.glyph_class_def()).and_then(|c| c.ok());
    let is_mark = |id: u32| only_marks || classes.as_ref().is_some_and(|c| u16::try_from(id).is_ok_and(|id| c.get(GlyphId16::new(id)) == 3));
    let charmap = font.charmap();
    let mut out = vec![None; glyphs.len()];
    let mut rest = Vec::new();
    for (slot, &id) in out.iter_mut().zip(glyphs) {
        match marks.iter().position(|&(ch, ..)| charmap.map(ch) == Some(GlyphId::new(id))) {
            Some(i) => {
                let (_, kind, style) = marks.remove(i);
                *slot = Some((kind, style));
            }
            None if is_mark(id) => rest.push(slot),
            None => {}
        }
    }
    if rtl {
        rest.reverse();
    }
    pair_from_the_end(rest, marks);
    out
}

/// Gives `slots` the `marks` left over, both in text order. With fewer slots than marks, a hamza or madda drawn as part
/// of its letter has no glyph of its own, and otherwise the first glyph joins the marks too many: one that joins a mark
/// above with one below moves along the line only.
fn pair_from_the_end(slots: Vec<&mut Option<(Mark, usize)>>, mut marks: Vec<StyledMark>) {
    while marks.len() > slots.len()
        && let Some(i) = marks.iter().position(|m| matches!(m.0, '\u{653}'..='\u{655}'))
    {
        marks.remove(i);
    }
    let joined = (marks.len() + 1).saturating_sub(slots.len()).max(1);
    if joined > 1
        && !slots.is_empty()
        && let Some(&(ch, first, style)) = marks.first()
    {
        let same = marks.iter().take(joined).all(|m| m.1 == first);
        marks.splice(..joined, [(ch, if same { first } else { Mark::Across }, style)]);
    }
    let extra = slots.len().saturating_sub(marks.len());
    for (slot, (_, kind, style)) in slots.into_iter().skip(extra).zip(marks) {
        *slot = Some((kind, style));
    }
}

#[cfg(test)]
mod tests {
    use super::{Mark, pair_from_the_end};
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::{CharStyle, TextRun};

    /// #32331, as measured: the marks move by thousandths of an em times the style's scale, the vertical position takes a
    /// mark above its letter up and one below it down, a Quranic sign and a Hebrew point only move along the line, a mark follows
    /// its own style, and letters and Latin accents stay.
    #[test]
    fn diacritic_positions_move_the_marks_alone() {
        const LETTER: usize = 1;
        const MARK: usize = 2;
        let mut e = crate::TextEngine::new();
        // `text` is a letter and its mark; `moved` says which of the two carries the positions.
        let mut placed = |text: &str, moved: usize, scale: (f32, f32)| {
            let run = |len: usize, on: bool| {
                let (diacritic_x, diacritic_y) = if on { (300.0, 300.0) } else { (0.0, 100.0) };
                let (horizontal_scale, vertical_scale) = scale;
                let style =
                    CharStyle { font_family: "Inter".into(), size_pt: 100.0, horizontal_scale, vertical_scale, diacritic_x, diacritic_y, ..Default::default() };
                TextRun { len, style }
            };
            let letter = text.chars().next().map_or(0, char::len_utf8);
            let runs = vec![run(letter, moved & LETTER != 0), run(text.len() - letter, moved & MARK != 0)];
            let layer = TextLayer { text: text.into(), runs, ..Default::default() };
            e.layout(&layer, 72.0).glyphs.iter().map(|g| (g.id, g.x, g.y)).collect::<Vec<_>>()
        };
        let (plain, scaled, both) = ((1.0, 1.0), (0.5, 2.0), LETTER | MARK);
        // (text, which part has the positions, scale, how the mark moves in px at 100 px for +300 and 100 + 200)
        for (text, on, scale, dx, dy) in [
            ("\u{628}\u{64E}", both, plain, 30.0, -20.0),
            ("\u{628}\u{650}", both, plain, 30.0, 20.0),
            ("\u{628}\u{610}", both, plain, 30.0, 0.0),
            ("\u{5D1}\u{5B8}", both, plain, 30.0, 0.0),
            ("\u{628}\u{64E}", both, scaled, 15.0, -40.0),
            ("\u{628}\u{64E}", MARK, plain, 30.0, -20.0),
            ("\u{628}\u{64E}", LETTER, plain, 0.0, 0.0),
            ("x\u{301}", both, plain, 0.0, 0.0),
        ] {
            let (rest, moved) = (placed(text, 0, scale), placed(text, on, scale));
            if rest.len() < 2 || rest.iter().any(|g| g.0 == 0) {
                let covered = text.ends_with(['\u{64E}', '\u{650}']) && crate::CRAFT_FONTS.iter().any(|f| f.scripts.contains(&"Arab"));
                assert!(!covered, "{text:?}: the craft font for Arabic draws it as a letter and a mark");
                eprintln!("skipping {text:?}: no installed font draws it as a letter and a mark");
                continue;
            }
            let shifts: Vec<(f32, f32)> = rest.iter().zip(&moved).map(|(a, b)| (b.1 - a.1, b.2 - a.2)).collect();
            let still = shifts.iter().filter(|s| s.0.abs() < 0.01 && s.1.abs() < 0.01).count();
            let marks = shifts.iter().filter(|s| (s.0 - dx).abs() < 0.01 && (s.1 - dy).abs() < 0.01).count();
            let expected = if dx == 0.0 { (shifts.len(), shifts.len()) } else { (shifts.len() - 1, 1) };
            assert_eq!((still, marks), expected, "{text:?}, positions on {on}: {shifts:?}");
        }
    }
}
