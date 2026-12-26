//! #18121: with a selection and the Rectangular Marquee, Ctrl inside the selection shows the arrow with the scissors
//! over a pixel layer, a hidden pixel layer and the Background, and the Move tool's cursor (the arrow with the four-way cross) over a type
//! layer. Without Ctrl the type layer keeps the move-selection cursor. Driven through real egui input on the real canvas.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerGlyph};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn run(h: &mut H, id: &str, params: Value) -> Value {
    let out = h.state_mut().run(id, params).unwrap();
    h.state_mut().sync_views();
    out
}

/// The cursor over a point inside the selection (left of the guide at x = 200) with `mods` held.
fn cursor_inside(h: &mut H, mods: Modifiers) -> Option<Cursor> {
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

#[test]
fn ctrl_inside_the_selection_shows_the_scissors_over_pixels_and_the_move_tool_cursor_on_a_type_layer() {
    let mut h = harness(Tool::RectMarquee);
    run(&mut h, "select.all", json!({}));
    let scissors = Some(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors).into());
    assert_eq!(cursor_inside(&mut h, Modifiers::COMMAND), scissors, "the Background");
    let layer = run(&mut h, "layer.new.layer", json!({}))["layer"].as_u64().unwrap();
    assert_eq!(cursor_inside(&mut h, Modifiers::COMMAND), scissors, "a pixel layer");
    run(&mut h, "layer.hideLayers", json!({"layer": layer}));
    assert_eq!(cursor_inside(&mut h, Modifiers::COMMAND), scissors, "a hidden pixel layer");
    run(&mut h, "type.create", json!({"x": 4, "y": 20, "text": "A", "size": 12}));
    let arrow = |tool| Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(tool))));
    assert_eq!(cursor_inside(&mut h, Modifiers::COMMAND), arrow(Tool::Move), "a type layer: the Move tool cursor");
    assert_eq!(cursor_inside(&mut h, Modifiers::NONE), arrow(Tool::RectMarquee), "no Ctrl: moving the selection");
}
