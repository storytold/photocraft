//! Cursor feedback over the live gradient through PhotoCraft's native canvas input.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerGlyph};
use craft::ui::runtime::cursor;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{click, frame, move_to, press, release, view};
use crate::state::Tool;

fn gradient_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 560, "height": 320})).unwrap();
    app.ui.tool = Tool::Gradient;
    let mods = Modifiers::NONE;
    press(&mut app, [70.0, 160.0], mods);
    move_to(&mut app, [280.0, 160.0], mods);
    move_to(&mut app, [490.0, 160.0], mods);
    release(&mut app, [490.0, 160.0], mods);
    // A click just beside the line adds a stop there.
    click(&mut app, [210.0, 150.0], mods);
    let gradient = app.run("gradient.fill.get", json!({})).unwrap();
    assert_eq!(gradient["stops"].as_array().unwrap().len(), 3, "the fixture has an interior stop");
    app
}

fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<Cursor> {
    move_to(app, at, Modifiers::NONE);
    cursor::current(app.ctx())
}

#[test]
fn each_part_of_the_live_gradient_has_its_cursor_and_off_it_the_tools_returns() {
    let mut app = gradient_app();
    let arrow = Some(Cursor::System(CursorIcon::Default));
    // The midpoint's diamond stands about 18 px off the line, on the side facing the top.
    for (name, at) in [("start", [70.0, 160.0]), ("end", [490.0, 160.0]), ("stop", [210.0, 160.0]), ("midpoint", [140.0, 142.0])] {
        assert_eq!(hover(&mut app, at), arrow, "{name} uses the arrow");
    }
    let move_arrow: Option<Cursor> = Some(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move)).into());
    assert_eq!(hover(&mut app, [280.0, 160.0]), move_arrow, "the line moves the gradient");
    // Where a click adds a stop the plus is painted, so every system shows it (#17504).
    let arrow_plus: Option<Cursor> = Some(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add).into());
    assert_eq!(hover(&mut app, [420.0, 145.0]), arrow_plus, "beside the line");

    assert_eq!(hover(&mut app, [280.0, 100.0]), Some(Cursor::System(CursorIcon::Crosshair)), "off the gradient");
    let canvas = view(&app).expect("visible canvas");
    let outside = canvas.to_doc(egui::pos2(canvas.rect.center().x, canvas.rect.top() - 12.0));
    let cursor = hover(&mut app, [outside.x, outside.y]);
    assert!(cursor.is_none() || cursor == arrow, "off the canvas: {cursor:?}");

    app.run("gradient.fill.set", json!({"from": [280, 160], "to": [400, 160], "style": "radial"})).unwrap();
    frame(&mut app);
    assert_eq!(hover(&mut app, [280.0, 160.0]), move_arrow, "a radial centre moves the whole gradient");
    assert_eq!(hover(&mut app, [400.0, 160.0]), arrow, "its end point sets the radius");
}
