//! #31320: the tool preset picker shows a mark in the corner that resizes it, clear of its list and of Current Tool
//! Only at the default size, in the bottom right corner and, in a right-to-left language, in the bottom left one.

use craft::theme::{Rgba, contrast_ratio};

use super::*;

/// The side of the square in the resizing corner that the mark is looked for in.
const CORNER: f32 = 16.0;

/// Asserts that the open picker `popover` paints diagonal lines in `corner`, that they stand out from the surface under
/// `on` (a point on the grip) and that they are clear of the list and of Current Tool Only.
pub(super) fn assert_a_mark_in(h: &H, popover: Rect, corner: Rect, on: Pos2) {
    let (list, check) = (list(h), check_box(h));
    let mut surface = None;
    let mut lines = Vec::new();
    let mut shapes: Vec<&egui::Shape> = h.output().shapes.iter().rev().map(|clipped| &clipped.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            egui::Shape::Vec(nested) => shapes.extend(nested.iter().rev()),
            egui::Shape::PaintChunk(chunk) => shapes.extend(chunk.iter().rev().map(|clipped| &clipped.shape)),
            // The last opaque fill under the corner is what the mark is seen on.
            egui::Shape::Rect(rect) if rect.rect.contains(on) && rect.fill.is_opaque() => surface = Some(rect.fill),
            egui::Shape::LineSegment { points: [a, b], stroke } if a.x != b.x && a.y != b.y && corner.contains(*a) && corner.contains(*b) => {
                lines.push((Rect::from_two_pos(*a, *b), stroke.color));
            }
            _ => {}
        }
    }
    let surface = Rgba::from(surface.expect("the picker's surface"));
    assert!(!lines.is_empty(), "diagonal lines in the corner {corner:?} of {popover:?}");
    for (line, color) in lines {
        assert!(contrast_ratio(Rgba::from(color), surface) >= 3.0, "the mark {color:?} stands out from {surface:?}");
        assert!(!line.intersects(list) && !line.intersects(check), "the mark {line:?} is clear of the list {list:?} and the check box {check:?}");
    }
}

/// The square in the picker's bottom right corner.
pub(super) fn bottom_right(popover: Rect) -> Rect {
    Rect::from_min_max(popover.right_bottom() - vec2(CORNER, CORNER), popover.right_bottom())
}

/// The square in the picker's bottom left corner.
pub(super) fn bottom_left(popover: Rect) -> Rect {
    Rect::from_min_max(popover.left_bottom() - vec2(0.0, CORNER), popover.left_bottom() + vec2(CORNER, 0.0))
}

#[test]
fn the_resizing_corner_shows_a_mark_clear_of_the_list_and_the_check_box() {
    let h = opened(Tool::Gradient);
    let popover = picker(&h).expect("the picker is open");
    assert_a_mark_in(&h, popover, bottom_right(popover), grip(popover));
}
