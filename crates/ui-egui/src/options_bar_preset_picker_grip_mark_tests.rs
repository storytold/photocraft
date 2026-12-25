//! #31320: the tool preset picker shows a mark in the corner that resizes it, clear of its list and of Current Tool
//! Only at the default size.

use craft::theme::{Rgba, contrast_ratio};

use super::*;

#[test]
fn the_resizing_corner_shows_a_mark_clear_of_the_list_and_the_check_box() {
    let h = opened(Tool::Gradient);
    let (popover, list, check) = (picker(&h).expect("the picker is open"), list(&h), check_box(&h));
    let corner = Rect::from_min_max(grip(popover) - vec2(14.0, 14.0), popover.max);
    let mut surface = None;
    let mut lines = Vec::new();
    let mut shapes: Vec<&egui::Shape> = h.output().shapes.iter().rev().map(|clipped| &clipped.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            egui::Shape::Vec(nested) => shapes.extend(nested.iter().rev()),
            egui::Shape::PaintChunk(chunk) => shapes.extend(chunk.iter().rev().map(|clipped| &clipped.shape)),
            // The last opaque fill under the corner is what the mark is seen on.
            egui::Shape::Rect(rect) if rect.rect.contains(grip(popover)) && rect.fill.is_opaque() => surface = Some(rect.fill),
            egui::Shape::LineSegment { points: [a, b], stroke } if a.x != b.x && a.y != b.y && corner.contains(*a) && corner.contains(*b) => {
                lines.push((Rect::from_two_pos(*a, *b), stroke.color));
            }
            _ => {}
        }
    }
    let surface = Rgba::from(surface.expect("the picker's surface"));
    assert!(!lines.is_empty(), "diagonal lines in the corner of {popover:?}");
    for (line, color) in lines {
        assert!(contrast_ratio(Rgba::from(color), surface) >= 3.0, "the mark {color:?} stands out from {surface:?}");
        assert!(!line.intersects(list) && !line.intersects(check), "the mark {line:?} is clear of the list {list:?} and the check box {check:?}");
    }
}
