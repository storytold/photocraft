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
    click(&mut app, [210.0, 160.0], mods);
    let gradient = app.run("gradient.fill.get", json!({})).unwrap();
    assert_eq!(gradient["stops"].as_array().unwrap().len(), 3, "the fixture has an interior stop");
    app
}

fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<Cursor> {
    move_to(app, at, Modifiers::NONE);
    cursor::current(app.ctx())
}

#[test]
fn live_gradient_handles_and_line_offer_distinct_cursors() {
    let mut app = gradient_app();
    let arrow = Some(Cursor::System(CursorIcon::Default));
    for (name, x) in [("start", 70.0), ("end", 490.0), ("stop", 210.0), ("midpoint", 140.0)] {
        assert_eq!(hover(&mut app, [x, 160.0]), arrow, "{name} uses the arrow");
    }
    let move_arrow = PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move));
    assert_eq!(hover(&mut app, [280.0, 160.0]), Some(move_arrow.into()));
}

#[test]
fn moving_off_the_gradient_clears_its_cursor() {
    let mut app = gradient_app();
    let line = hover(&mut app, [280.0, 160.0]);
    assert_ne!(line, Some(Cursor::System(CursorIcon::Crosshair)), "the line offers its own cursor");
    assert_eq!(hover(&mut app, [280.0, 100.0]), Some(Cursor::System(CursorIcon::Crosshair)));

    let canvas = view(&app).expect("visible canvas");
    let outside = canvas.to_doc(egui::pos2(canvas.rect.center().x, canvas.rect.top() - 12.0));
    let cursor = hover(&mut app, [outside.x, outside.y]);
    assert!(cursor.is_none() || cursor == Some(Cursor::System(CursorIcon::Default)), "{cursor:?}");
}

#[test]
fn the_add_band_beside_the_line_shows_an_arrow_with_a_plus() {
    let mut app = gradient_app();
    let arrow_plus = Some(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add).into());
    // 15 px above and below the line, away from its stops and midpoints: where a click adds a stop.
    for at in [[350.0, 145.0], [350.0, 175.0]] {
        assert_eq!(hover(&mut app, at), arrow_plus, "{at:?}");
    }
    // Farther out the canvas keeps the tool's crosshair.
    assert_eq!(hover(&mut app, [350.0, 120.0]), Some(Cursor::System(CursorIcon::Crosshair)));
}

#[test]
fn a_radial_centre_shows_the_move_cursor_and_its_end_the_arrow() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 560, "height": 320})).unwrap();
    app.run("gradient.fill.create", json!({"from": [280, 160], "to": [400, 160], "style": "radial"})).unwrap();
    app.ui.tool = Tool::Gradient;
    frame(&mut app);
    let move_arrow = PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move));
    assert_eq!(hover(&mut app, [280.0, 160.0]), Some(move_arrow.into()), "the centre moves the whole gradient");
    assert_eq!(hover(&mut app, [400.0, 160.0]), Some(Cursor::System(CursorIcon::Default)), "the end point sets the radius");
}
