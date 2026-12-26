//! The diacritic positions of a character style (#32331): how far the marks of Arabic and Hebrew text move from where
//! the font puts them. Measured in the reference application, in thousandths of an em:
//!
//! - The horizontal position moves such a mark along the line, to the right for a positive value.
//! - The vertical position moves an Arabic vowel mark away from its letter by what it is above 100: a mark above the
//!   letter up, a mark below it down. Hebrew points (but U+FB1E), the hamza marks and most of the older Quranic annotation signs keep
//!   their height; [`mark`] lists which.
//! - A mark follows the style of its own character, not its letter's. A glyph that joins marks follows the first.
//! - A glyph that joins a mark above with one below keeps its height.
//! - Marks of other scripts stay, and so do U+08D3 and the Arabic ones not measured (U+0898 to U+089F, U+08CA to U+08D2).

use icu_properties::{CodePointMapData, props::CanonicalCombiningClass};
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
    /// Neither.
    Still,
}

/// How `ch` follows the diacritic positions; `None` when it is no mark the shaper orders.
fn mark(ch: char) -> Option<Mark> {
    Some(match u32::from(ch) {
        0x061A | 0x064D | 0x0650 | 0x0656 | 0x065C | 0x065F => Mark::Below,
        0x08D9 | 0x08E3 | 0x08E6 | 0x08E9 | 0x08ED..=0x08EF | 0x08F2 | 0x08F6 | 0x08F9 | 0x08FA => Mark::Below,
        0x08D4..=0x08E1 | 0x08E4..=0x08FF | 0xFB1E => Mark::Above,
        0x0616..=0x0619 | 0x064B..=0x0653 | 0x0657..=0x065E | 0x0670 | 0x06E4 => Mark::Above,
        0x0610..=0x0615 | 0x0654 | 0x0655 | 0x06D6..=0x06DC | 0x06DF..=0x06E3 | 0x06E7 | 0x06E8 | 0x06EA..=0x06ED => Mark::Across,
        0x0591..=0x05BD | 0x05BF | 0x05C1 | 0x05C2 | 0x05C4 | 0x05C5 | 0x05C7 => Mark::Across,
        _ if shaping_class(ch) != 0 => Mark::Still,
        _ => return None,
    })
}

/// The letter that `letter` and `mark` make together, which the shaper draws when the font has it.
fn composed(letter: char, mark: char) -> Option<char> {
    Some(match (letter, mark) {
        ('\u{627}', '\u{653}') => '\u{622}',
        ('\u{627}', '\u{654}') => '\u{623}',
        ('\u{648}', '\u{654}') => '\u{624}',
        ('\u{627}', '\u{655}') => '\u{625}',
        ('\u{64A}', '\u{654}') => '\u{626}',
        ('\u{6D5}', '\u{654}') => '\u{6C0}',
        ('\u{6C1}', '\u{654}') => '\u{6C2}',
        ('\u{6D2}', '\u{654}') => '\u{6D3}',
        _ => return None,
    })
}

/// A stored position the layout can use: a file may hold any number.
fn position(value: f32, default: f32) -> f32 {
    if value.is_finite() { value.clamp(-1000.0, 1000.0) } else { default }
}

/// The offset (px along the line, px down) of a mark of `kind` set at `size_px` in `style`.
pub(super) fn offset(kind: Mark, style: &CharStyle, size_px: f32) -> (f32, f32) {
    if kind == Mark::Still {
        return (0.0, 0.0);
    }
    let em = size_px / 1000.0;
    let away = (position(style.diacritic_y, DIACRITIC_Y_DEFAULT) - DIACRITIC_Y_DEFAULT) * em;
    let away = if style.vertical_scale.is_finite() && style.vertical_scale > 0.0 { away * style.vertical_scale } else { away };
    let down = match kind {
        Mark::Across | Mark::Still => 0.0,
        Mark::Above => -away,
        Mark::Below => away,
    };
    (position(style.diacritic_x, 0.0) * em * effective_horizontal_scale(style), down)
}

/// A character of the text: its byte offset, the character and the index of its style.
type StyledChar = (usize, char, usize);

/// A mark the shaper draws after a letter.
struct DrawnMark {
    ch: char,
    kind: Mark,
    /// The index of its style.
    style: usize,
    /// Which letter it belongs to, counted in the text.
    letter: usize,
}

/// Whether `ch` has no glyph and is no letter: a joiner or a variation selector, which only keeps marks apart.
fn separates(ch: char) -> bool {
    matches!(ch, '\u{34F}' | '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}')
}

/// The mark each glyph of `run` draws and the index of that mark's style, in the order the visual clusters give the
/// glyphs. Empty when no style of the run moves its marks. `text_of` gives the shaped text of a range and `style_of` the
/// style index at an offset of it: a cluster holds a letter with its marks and knows the letter's style only.
pub(super) fn glyph_marks<'t>(
    run: &Run<'_, RunBrush>,
    styles: &[CharStyle],
    text_of: impl Fn(std::ops::Range<usize>) -> &'t str,
    style_of: impl Fn(usize) -> usize,
) -> Vec<Option<(Mark, usize)>> {
    let moves = |s: &CharStyle| s.diacritic_x != 0.0 || s.diacritic_y != DIACRITIC_Y_DEFAULT;
    let range = run.text_range();
    if !styles.get(style_of(range.start)..=style_of(range.end)).is_some_and(|styles| styles.iter().any(moves)) {
        return Vec::new();
    }
    // A letter and its marks are shaped together: the glyphs belong to one cluster and the other characters' clusters,
    // which follow it in visual order, have none.
    let mut groups: Vec<(Vec<u32>, Vec<StyledChar>, bool)> = Vec::new();
    for c in run.visual_clusters() {
        let glyphs: Vec<u32> = c.glyphs().map(|g| g.id).collect();
        let range = c.text_range();
        let chars = text_of(range.clone()).char_indices().map(|(i, ch)| (range.start + i, ch, style_of(range.start + i)));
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
            let only_marks = chars.iter().all(|&(_, ch, _)| separates(ch) || mark(ch).is_some());
            match &font {
                Some(font) => {
                    let marks = drawn_marks(&chars, |ch| font.charmap().map(ch).is_some());
                    assign(font, &glyphs, marks, only_marks, rtl)
                }
                _ => vec![None; glyphs.len()],
            }
        })
        .collect()
}

/// The class the shaper sorts the marks after a letter by, 0 for a character that is no such mark: Unicode's combining
/// class, with the Hebrew points in the order fonts expect and shadda before the vowels.
fn shaping_class(ch: char) -> u8 {
    const HEBREW: [u8; 17] = [22, 15, 16, 17, 23, 18, 19, 20, 21, 14, 24, 12, 25, 13, 10, 11, 26];
    match CodePointMapData::<CanonicalCombiningClass>::new().get(ch).0 {
        class @ 10..=26 => HEBREW.get(usize::from(class) - 10).copied().unwrap_or(class),
        class @ 27..=32 => class + 1,
        33 => 27,
        class => class,
    }
}

/// The marks the shaper moves before the vowels when they come first in their class: the hamza and the small letters
/// drawn like it.
const MOVED_FORWARD: [char; 14] =
    ['\u{654}', '\u{655}', '\u{658}', '\u{6DC}', '\u{6E3}', '\u{6E7}', '\u{6E8}', '\u{8CA}', '\u{8CB}', '\u{8CD}', '\u{8CE}', '\u{8CF}', '\u{8D3}', '\u{8F3}'];

/// The marks of `chars` (in text order) that have a glyph, in the order the shaper draws them. A mark the letter is
/// composed with (`has`: the font has that letter) is part of the letter.
fn drawn_marks(chars: &[StyledChar], has: impl Fn(char) -> bool) -> Vec<DrawnMark> {
    let mut drawn = Vec::new();
    // Each part but the first starts with its letter.
    for (letter, part) in chars.chunk_by(|_, &(_, ch, _)| separates(ch) || mark(ch).is_some()).enumerate() {
        let mut base = part.first().map(|&(_, ch, _)| ch);
        for marks in part.split(|&(_, ch, _)| separates(ch)) {
            order_marks(marks, letter, base.take(), &has, &mut drawn);
        }
    }
    drawn
}

/// Appends the `marks` of a letter that nothing separates to `drawn`; `base` is the letter when they stand next to it.
fn order_marks(marks: &[StyledChar], letter: usize, mut base: Option<char>, has: impl Fn(char) -> bool, drawn: &mut Vec<DrawnMark>) {
    let mut marks: Vec<(u8, DrawnMark)> =
        marks.iter().filter_map(|&(_, ch, style)| Some((shaping_class(ch), DrawnMark { ch, kind: mark(ch)?, style, letter }))).collect();
    marks.sort_by_key(|&(class, _)| class);
    let mut front = 0;
    for (class, moved_class) in [(220, 22), (230, 26)] {
        let from = marks.partition_point(|m| m.0 < class);
        let moved = marks.iter().skip(from).take_while(|(c, m)| *c == class && MOVED_FORWARD.contains(&m.ch)).count();
        if let Some(range) = marks.get_mut(front..from + moved) {
            range.rotate_left(from - front);
            range.iter_mut().take(moved).for_each(|m| m.0 = moved_class);
        }
        front += moved;
    }
    // A mark of the same class before it keeps a mark from being composed with the letter.
    let mut before = 0;
    for (class, m) in marks {
        if before < class && base.and_then(|l| composed(l, m.ch)).is_some_and(&has) {
            base = None;
        } else {
            before = class;
            drawn.push(m);
        }
    }
}

/// Which of `marks` (in the shaper's order) each of `glyphs` (in visual order) draws. A glyph the font maps a mark's
/// character to is that mark. Fonts also draw marks with other glyphs, and dots of letters with mark glyphs: those come
/// before the letter's marks in the text, so the rest pair up from the end.
fn assign(font: &FontRef<'_>, glyphs: &[u32], mut marks: Vec<DrawnMark>, only_marks: bool, rtl: bool) -> Vec<Option<(Mark, usize)>> {
    let classes = font.gdef().ok().and_then(|t| t.glyph_class_def()).and_then(|c| c.ok());
    let is_mark = |id: u32| only_marks || classes.as_ref().is_some_and(|c| u16::try_from(id).is_ok_and(|id| c.get(GlyphId16::new(id)) == 3));
    let charmap = font.charmap();
    let mut out = vec![None; glyphs.len()];
    let mut rest = Vec::new();
    let mut slots: Vec<_> = out.iter_mut().zip(glyphs).collect();
    if rtl {
        slots.reverse();
    }
    for (slot, &id) in slots {
        match marks.iter().position(|m| charmap.map(m.ch) == Some(GlyphId::new(id))) {
            Some(i) => {
                let m = marks.remove(i);
                *slot = Some((m.kind, m.style));
            }
            None if is_mark(id) => rest.push(slot),
            None => {}
        }
    }
    pair_from_the_end(rest, marks);
    out
}

/// Gives `slots` the `marks` left over, both in text order. With fewer slots than letters with marks, a ligature has the
/// marks of the first letters. With fewer slots than marks some glyphs join marks: a shadda with its letter's next mark,
/// else the first two. One that joins marks of different kinds moves along the line only.
fn pair_from_the_end(slots: Vec<&mut Option<(Mark, usize)>>, mut marks: Vec<DrawnMark>) {
    if let Some(last) = slots.len().checked_sub(1) {
        let mut letters: Vec<usize> = marks.iter().map(|m| m.letter).collect();
        letters.dedup();
        if let Some(&first) = letters.iter().rev().nth(last) {
            marks.retain(|m| m.letter >= first);
        }
    }
    while marks.len() > slots.len().max(1) {
        let shadda = marks.windows(2).position(|pair| matches!(pair, [a, b] if a.ch == '\u{651}' && a.letter == b.letter));
        let first = shadda.unwrap_or(0);
        let next = marks.remove(first + 1);
        if let Some(joined) = marks.get_mut(first) {
            joined.ch = next.ch;
            if joined.kind != next.kind {
                joined.kind = Mark::Across;
            }
        }
    }
    let extra = slots.len().saturating_sub(marks.len());
    for (slot, m) in slots.into_iter().skip(extra).zip(marks) {
        *slot = Some((m.kind, m.style));
    }
}

#[cfg(test)]
mod tests {
    use super::{Mark, drawn_marks, pair_from_the_end};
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

    /// #32331: which mark each mark glyph draws and whose style it follows, whatever the installed fonts: the marks come in
    /// the shaper's order, a glyph that joins marks above and below keeps its height, a mark the letter is composed with
    /// has no glyph, and neither has one a ligature draws.
    #[test]
    fn mark_glyphs_pair_with_the_marks_they_draw() {
        let pair = |text: &str, glyphs: usize| {
            // The style index is the character's place in the text.
            let chars: Vec<_> = text.chars().enumerate().map(|(i, ch)| (i, ch, i)).collect();
            let mut out = vec![None; glyphs];
            pair_from_the_end(out.iter_mut().collect(), drawn_marks(&chars, |_| true));
            out
        };
        use Mark::{Above, Across, Below, Still};
        for (text, expected) in [
            ("\u{628}\u{650}\u{651}", vec![Some((Above, 2)), Some((Below, 1))]),
            ("\u{628}\u{670}\u{650}", vec![Some((Below, 2)), Some((Above, 1))]),
            ("\u{628}\u{651}\u{650}", vec![Some((Across, 1))]),
            ("\u{628}\u{651}\u{64E}", vec![Some((Above, 1))]),
            ("\u{628}\u{610}\u{651}\u{650}", vec![Some((Across, 2)), Some((Across, 1))]),
            ("\u{628}\u{610}\u{64E}", vec![Some((Above, 2)), Some((Across, 1))]),
            ("\u{628}\u{64E}\u{654}", vec![Some((Across, 2)), Some((Above, 1))]),
            ("\u{628}\u{657}\u{654}", vec![Some((Above, 1)), Some((Across, 2))]),
            ("\u{628}\u{654}\u{64E}", vec![Some((Across, 1))]),
            ("\u{627}\u{654}\u{64E}", vec![Some((Above, 2))]),
            ("\u{627}\u{610}\u{653}", vec![Some((Across, 1)), Some((Above, 2))]),
            ("\u{628}\u{64E}\u{301}", vec![Some((Above, 1)), Some((Still, 2))]),
            ("\u{628}\u{64E}\u{34F}", vec![Some((Above, 1))]),
            ("\u{628}\u{650}\u{34F}\u{651}", vec![Some((Below, 1)), Some((Above, 3))]),
            ("\u{627}\u{34F}\u{654}", vec![Some((Across, 2))]),
            ("\u{628}\u{651}\u{200D}\u{650}", vec![Some((Across, 1))]),
            ("\u{644}\u{651}\u{627}\u{651}\u{650}", vec![Some((Above, 1)), Some((Across, 3))]),
            ("\u{644}\u{651}\u{670}\u{647}\u{650}", vec![Some((Below, 4))]),
            ("\u{628}\u{64E}", vec![None, Some((Above, 1))]),
            ("\u{5D1}\u{5B8}", vec![Some((Across, 1))]),
            ("\u{5D1}\u{5B8}\u{5BC}", vec![Some((Across, 2)), Some((Across, 1))]),
        ] {
            assert_eq!(pair(text, expected.len()), expected, "{}", text.escape_unicode());
        }
    }
}
