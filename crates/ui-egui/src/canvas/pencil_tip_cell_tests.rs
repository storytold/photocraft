//! #21130: when the cursor of the Pencil, or the Eraser in Pencil or Block mode, hides the pointer for a pixel cell as
//! wide as the crosshair, the canvas draws the cell's outline where the pointer is, so something always shows.

use craft::behavior::{Cursor, PaintedCursor};
use egui::epaint::Shape;
use egui::{Modifiers, Pos2, Rect};
use egui_kittest::Harness;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| flatten(&clipped.shape, out)),
        s => out.push(s.clone()),
    }
}

/// The stroked, unfilled squares and circles painted this frame that hold `at` and are no wider than `widest` points.
fn outlines_around(h: &H, at: Pos2, widest: f32) -> Vec<Rect> {
    let mut all = Vec::new();
    for clipped in &h.output().shapes {
        flatten(&clipped.shape, &mut all);
    }
    all.iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.fill.a() == 0 => Some(r.rect),
            Shape::Circle(c) if c.stroke.width > 0.0 && c.fill.a() == 0 => Some(Rect::from_center_size(c.center, egui::Vec2::splat(c.radius * 2.0))),
            _ => None,
        })
        .filter(|rect| rect.contains(at) && rect.width() <= widest)
        .collect()
}

/// Hovers document point (100, 150) with `tool` in `eraser_mode` at `zoom` and a `size` tip; returns the cursor the
/// tool asked for and the outlines drawn around the pointer.
fn hovered(tool: Tool, eraser_mode: &str, zoom: f32, size: f32) -> (Cursor, Vec<Rect>) {
    let mut h = harness(tool);
    h.state_mut().ui.tool_options.eraser_mode = eraser_mode.into();
    h.state_mut().session.tools.brush.size = size;
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = zoom;
    v.center = [100.0, 150.0];
    v.clear_pending();
    h.run_steps(2);
    // After a move, so the pass is drawn fresh at the pointer.
    hover(&mut h, 99.0, 150.0, Modifiers::NONE);
    hover(&mut h, 100.0, 150.0, Modifiers::NONE);
    let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas");
    let at = screen(&h, 100.0, 150.0);
    // The cell is at most the tip (or the Block's square) wide on screen, with the outline's halo; the document's edge is
    // far wider.
    let widest = size.max(32.0) * zoom + 8.0;
    (cursor, outlines_around(&h, at, widest))
}

/// At 100 % and zoomed in, for each tool whose tip is a pixel cell.
#[test]
fn a_hidden_pointer_shows_the_tip_cell_outline() {
    let cases =
        [(Tool::Pencil, "brush", 1.0, 40.0), (Tool::Pencil, "brush", 16.0, 3.0), (Tool::Eraser, "pencil", 1.0, 40.0), (Tool::Eraser, "block", 4.0, 1.0)];
    for (tool, mode, zoom, size) in cases {
        let (cursor, outlines) = hovered(tool, mode, zoom, size);
        assert_eq!(cursor, Cursor::Painted(PaintedCursor::Hidden), "{tool:?} {mode} at {zoom}x: a cell as wide as the crosshair hides the pointer");
        assert!(!outlines.is_empty(), "{tool:?} {mode} at {zoom}x, size {size}: the hidden pointer's place shows the tip cell's outline");
    }
}
