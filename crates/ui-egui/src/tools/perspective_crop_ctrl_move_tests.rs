//! #18083: with no quad and no clicked corners, holding ⌘ (Ctrl off the Mac) over the Perspective Crop tool is the
//! temporary Move tool, as with most tools: its cursor, a drag that moves the layer in one "Move" step and a click that
//! picks; the tool and its options bar stay. With a quad or clicked corners ⌘ stays with the tool, and ⌘⌥ keeps
//! drawing a box. These drive the app's canvas, so the press passes the tool host and its stand-ins as a mouse's does.

use craft::behavior::{Cursor, PaintedCursor, PointerGlyph};
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use super::*;
use crate::canvas::testing::{self, ToolEvent, tool_event, tool_event_response};

/// A 400 x 300 document at 100 % with two filled layers: "target" at (300..350, 200..260) and the active "mover" at
/// (40..90, 40..80). Snap and Smart Guides off, so a drag moves by exactly the pointer's offset.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({"name": "target"})).unwrap();
    let target = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", json!({"x": 300, "y": 200, "width": 50, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.new.layer", json!({"name": "mover"})).unwrap();
    let mover = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 50, "height": 40})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    (app, target, mover)
}

fn bounds(app: &PhotocraftApp, id: LayerId) -> photocraft_geom::Rect {
    app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

/// The cursor the canvas asked for in the last frame.
fn cursor(app: &PhotocraftApp) -> Option<Cursor> {
    app.canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

fn move_cursor() -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))))
}

#[test]
fn command_with_nothing_pending_is_the_move_tool_until_released() {
    let (mut app, target, mover) = app();
    let before = bounds(&app, mover);
    let history = steps(&app);
    let own = tool_event_response(&mut app, ToolEvent::Move { x: 60.0, y: 60.0, pressure: 1.0 }, Modifiers::NONE).cursor;
    assert_ne!(own, move_cursor(), "the Perspective Crop tool's own cursor");

    testing::modifiers(&mut app, Modifiers::COMMAND);
    assert_eq!(cursor(&app), move_cursor(), "holding the command key shows the Move cursor");
    drag(&mut app, [60.0, 60.0], [110.0, 90.0], Modifiers::COMMAND);
    let after = bounds(&app, mover);
    assert_eq!((after.x0 - before.x0, after.y0 - before.y0), (50, 30), "the layer moved with the pointer");
    assert_eq!((after.width(), after.height()), (before.width(), before.height()));
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), history + 1, "one history step");
    assert_eq!(st.history.undo_label(), Some("Move"));
    assert!(!pending(&app), "no session");
    assert_eq!(app.ui.tool, Tool::PerspectiveCrop, "the tool and its options bar stay");
    app.run("edit.undo", json!({})).unwrap();

    // The moving layer is no snap target of its own drag, as with the Move tool, also after ⌘ is let go mid-drag.
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    tool_event(&mut app, ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, Modifiers::COMMAND);
    tool_event(&mut app, ToolEvent::Move { x: 85.0, y: 100.0, pressure: 1.0 }, Modifiers::COMMAND);
    tool_event(&mut app, ToolEvent::Move { x: 63.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    assert_eq!(app.canvas_tools.mover.offset().map(|o| o.0), Some(3), "the layer does not snap back to its own edge");
    tool_event(&mut app, ToolEvent::Up { x: 63.0, y: 100.0 }, Modifiers::NONE);
    assert_eq!(bounds(&app, mover).x0, 43);
    app.run("edit.undo", json!({})).unwrap();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;

    // The Move that ⌘ summons takes Auto-Select as it is set (#9619): on, the click picks.
    assert_eq!(app.session.active().unwrap().active_layer, Some(mover));
    app.ui.tool_options.move_auto_select = true;
    testing::click(&mut app, [320.0, 230.0], Modifiers::COMMAND);
    assert_eq!(app.session.active().unwrap().active_layer, Some(target), "the click picked the layer under it");
    assert!(!pending(&app), "and placed no corner");

    // ⌘ with the right button was not measured: it still opens the layer menu, as with the other tools.
    let (placed, history) = (bounds(&app, mover), steps(&app));
    testing::secondary_click(&mut app, [320.0, 230.0], Modifiers::COMMAND);
    let kind = app.ui.canvas_tool_menu.as_ref().map(|menu| &menu.kind);
    assert!(matches!(kind, Some(crate::canvas_tool_menu::MenuKind::Layers { .. })), "{kind:?}");
    assert_eq!((bounds(&app, mover), steps(&app), quad(&app)), (placed, history, None), "and changes nothing else");
    app.ui.canvas_tool_menu = None;
    testing::frame(&mut app);

    testing::modifiers(&mut app, Modifiers::NONE);
    assert_eq!(cursor(&app), own, "letting go of the command key gives the tool's cursor back");
    drag(&mut app, [150.0, 100.0], [250.0, 200.0], Modifiers::NONE);
    assert!(quad(&app).is_some(), "a plain drag draws a quad again");
}

/// With a quad ⌘ goes to the quad, not to the Move tool, even off the quad, where a drag turns the quad as it does
/// without ⌘ (#11801). Clicked corners and ⌘⌥ were not measured and keep the tool's behaviour.
#[test]
fn command_stays_with_a_quad_clicked_corners_and_the_alt_box() {
    let (mut app, _, mover) = app();
    let (before, history) = (bounds(&app, mover), steps(&app));
    let untouched = |app: &PhotocraftApp| assert_eq!((bounds(app, mover), steps(app)), (before, history), "the layer stays");
    drag(&mut app, [150.0, 100.0], [250.0, 200.0], Modifiers::NONE);
    let drawn = *app.canvas_tools.perspective.tool.quad();
    assert!(drawn.is_some());
    drag(&mut app, [60.0, 60.0], [110.0, 90.0], Modifiers::NONE);
    let plain = quad(&app);
    app.canvas_tools.perspective.tool.set(drawn);
    let hover = tool_event_response(&mut app, ToolEvent::Move { x: 60.0, y: 60.0, pressure: 1.0 }, Modifiers::COMMAND).cursor;
    assert_ne!(hover, move_cursor(), "no Move cursor during a session");
    assert_ne!(quad(&app), plain, "the drag off the quad turned it");
    drag(&mut app, [60.0, 60.0], [110.0, 90.0], Modifiers::COMMAND);
    assert_eq!(quad(&app), plain, "⌘ turns it as a plain drag off the quad does");
    untouched(&app);

    cancel(&mut app);
    testing::click(&mut app, [20.0, 20.0], Modifiers::NONE);
    testing::click(&mut app, [60.0, 60.0], Modifiers::COMMAND);
    assert_eq!(app.canvas_tools.perspective.tool.placing(), 2, "a clicked corner pending: the click is a corner");
    untouched(&app);

    cancel(&mut app);
    drag(&mut app, [60.0, 60.0], [110.0, 90.0], Modifiers::COMMAND | Modifiers::ALT);
    assert!(quad(&app).is_some(), "the command and alt keys draw a box");
    untouched(&app);
}
