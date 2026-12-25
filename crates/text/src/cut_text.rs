//! How much of paragraph text its box leaves out, and the box that would hold all of it.

use photocraft_doc::{TextLayer, text::TextShape};

use crate::{TextEngine, TextLayout, layout::lines::invisible_joiner};

/// Paragraph text a box is too small for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutText {
    /// Characters on the lines the box keeps.
    pub drawn: usize,
    /// Characters of the whole text.
    pub characters: usize,
    /// How far the box has to reach along the direction lines stack in to keep every line, in
    /// whole text-space px: its height, or its width for vertical type.
    pub needed: f32,
    /// Vertical type: [`Self::needed`] is a width.
    pub vertical: bool,
}

/// Blanks, line breaks and zero-width characters.
fn draws_nothing(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control() || invisible_joiner(ch) || matches!(ch, '\u{200B}' | '\u{FEFF}')
}

impl TextEngine {
    /// What the box of `layer`, laid out as `laid`, cuts off. `None` for text that fits, for text
    /// without a box, and when only characters that draw nothing are left over: no letter is missing then.
    pub fn cut_text(&mut self, layer: &TextLayer, dpi: f32, laid: &TextLayout) -> Option<CutText> {
        let TextShape::Box { x, y, width, height } = layer.shape else { return None };
        let end = laid.lines.last().map_or(0, |line| line.range.end);
        let (mut drawn, mut characters, mut letters_left) = (0, 0, false);
        for (at, ch) in layer.text.char_indices() {
            characters += 1;
            if at + ch.len_utf8() <= end {
                drawn += 1;
            } else {
                letters_left |= !draws_nothing(ch);
            }
        }
        if !letters_left {
            return None;
        }
        // The same lines in a box without an end: lines break along its other side, which stays.
        // Vertical columns stack from the right edge, so that edge goes to 0 and the box grows left.
        let vertical = laid.vertical;
        let shape = if vertical { TextShape::Box { x: -f32::MAX, y, width: f32::MAX, height } } else { TextShape::Box { x, y, width, height: f32::MAX } };
        let whole = self.layout(&TextLayer { shape, cache: None, ..layer.clone() }, dpi);
        // As the layout keeps lines: a row by its baseline, a column by its far edge. The furthest line
        // need not be the last one: negative paragraph spacing moves later lines back.
        let needed = whole.lines.iter().map(|line| if vertical { line.baseline + line.descent } else { line.baseline - y }).reduce(f32::max)?;
        Some(CutText { drawn, characters, needed: needed.ceil(), vertical })
    }
}
