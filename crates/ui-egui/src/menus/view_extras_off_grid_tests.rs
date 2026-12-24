//! #28098: turning View › Extras off hides the grid and stops its pull; a grid turned on while Extras is already off
//! still shows (#18532).

use egui::{Color32, Modifiers, Pos2, Rect, Shape, vec2};
use photocraft_engine::Session;
use photocraft_engine::prefs::LineStyle;
use serde_json::json;

use crate::canvas::document_display::CanvasHost;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

use super::super::state::checked;
use super::invoke;

const GRID: &str = "view.show.grid";
const EXTRAS: &str = "view.extras";
const SNAP_TO_GRID: &str = "view.snapTo.grid";

fn menu(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap();
}

/// A 1000 x 800 document at 100 % with layer B over (600,400)-(750,520), a grid line every 100 px, and only Snap To ›
/// Grid checked.
fn app_with_b() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.session.prefs.edit(|prefs| {
        prefs.guides_grid_and_slices.grid_color = "#39af42".into();
        prefs.guides_grid_and_slices.grid_style = LineStyle::Lines;
    });
    app.run("prefs.set", json!({"path": "guidesGridAndSlices", "value": {"gridUnit": "pixels", "gridlineEvery": 100, "subdivisions": 1}})).unwrap();
    new_document(&mut app);
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 400, "width": 150, "height": 120})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.view.snap_to = SnapTo { guides: false, grid: true, layers: false, slices: false, document_bounds: false };
    app.ui.view.show.smart_guides = false;
    app.ui.tool_options.move_auto_select = false;
    app
}

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    let view = app.ui.views.last_mut().unwrap();
    view.zoom = 1.0;
    view.center = [500.0, 400.0];
    view.clear_pending();
}

fn shows_color(shape: &Shape, color: Color32) -> bool {
    match shape {
        Shape::Vec(shapes) => shapes.iter().any(|shape| shows_color(shape, color)),
        Shape::PaintChunk(shapes) => shapes.iter().any(|clipped| shows_color(&clipped.shape, color)),
        Shape::LineSegment { stroke, .. } => stroke.color == color,
        Shape::Mesh(mesh) => mesh.vertices.iter().any(|vertex| vertex.color == color),
        _ => false,
    }
}

/// Whether document `idx`'s canvas draws the grid.
fn draws_grid(app: &mut PhotocraftApp, idx: usize) -> bool {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let view = app.ui.views[idx].clone();
    let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| {
        let active = app.session.active_index() == Some(idx);
        crate::canvas::canvas_view(app, ui, CanvasHost::main(idx), rect, view.clone(), active);
    });
    output.textures_delta.clear();
    output.shapes.iter().any(|clipped| shows_color(&clipped.shape, Color32::from_rgb(0x39, 0xaf, 0x42)))
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let m = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: from[0].midpoint(to[0]), y: from[1].midpoint(to[1]), pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

fn layer_b(app: &PhotocraftApp) -> [i32; 2] {
    let st = app.session.active().unwrap();
    let bounds = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "B").unwrap().2.surface().unwrap().content_bounds();
    [bounds.x0, bounds.y0]
}

/// Moves B by (96, 96), to 4 px short of a grid line on both axes, and gives its top left corner; undone after.
fn moved_b(app: &mut PhotocraftApp, transform: bool) -> [i32; 2] {
    app.ui.tool = Tool::Move;
    if transform {
        menu(app, "edit.freeTransform");
    }
    drag(app, [640.0, 440.0], [736.0, 536.0]);
    if transform {
        crate::transform_tool::commit(app);
    }
    let at = layer_b(app);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(layer_b(app), [600, 400], "undone");
    at
}

/// The selection a marquee tool draws from (204,504) to (396,596).
fn marquee(app: &mut PhotocraftApp, tool: Tool) -> [i32; 4] {
    app.ui.tool = tool;
    drag(app, [204.0, 504.0], [396.0, 596.0]);
    let r = app.session.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds();
    app.run("edit.undo", json!({})).unwrap();
    [r.x0, r.y0, r.x1, r.y1]
}

/// The rectangle the Rectangle tool draws from (204,504) to (396,596).
fn rectangle(app: &mut PhotocraftApp) -> [f64; 4] {
    app.ui.tool = Tool::Rectangle;
    drag(app, [204.0, 504.0], [396.0, 596.0]);
    let id = app.session.active().unwrap().active_layer.unwrap();
    let info = app.session.execute("shape.info", json!({"layer": id.0})).unwrap();
    let [x, y, w, h]: [f64; 4] = serde_json::from_value(info["live"]["rect"].clone()).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    [x, y, x + w, y + h]
}

/// Every drag with Extras `on`: the grid pulls each one with Extras on and none with Extras off.
fn assert_pull(app: &mut PhotocraftApp, on: bool) {
    // A new selection turns Extras back on by itself (#5597), so each drag starts from the wanted state.
    let set = |app: &mut PhotocraftApp| {
        if app.ui.view.extras != on {
            menu(app, EXTRAS);
        }
    };
    let corner = if on { [700, 500] } else { [696, 496] };
    let drawn = if on { [200, 500, 400, 600] } else { [204, 504, 396, 596] };
    set(app);
    assert_eq!(moved_b(app, false), corner, "Extras {on}: Move tool");
    assert_eq!(moved_b(app, true), corner, "Extras {on}: Free Transform");
    assert_eq!(rectangle(app), drawn.map(f64::from), "Extras {on}: Rectangle");
    assert_eq!(checked(app, SNAP_TO_GRID), Some(true), "Extras {on}: Snap To › Grid keeps its check");
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee] {
        set(app);
        assert_eq!(marquee(app, tool), drawn, "Extras {on}: {tool:?}");
    }
}

#[test]
fn the_grid_pulls_only_while_extras_is_on() {
    let mut app = app_with_b();
    menu(&mut app, GRID);
    for on in [true, false, true] {
        assert_pull(&mut app, on);
    }
}

#[test]
fn turning_extras_off_hides_the_grid_until_it_is_back_on() {
    let mut app = app_with_b();
    menu(&mut app, GRID);
    assert!(draws_grid(&mut app, 0));
    menu(&mut app, EXTRAS);
    assert!(!draws_grid(&mut app, 0), "Extras off hides the grid");
    assert_eq!(checked(&app, GRID), Some(true), "Show › Grid stays on");
    menu(&mut app, EXTRAS);
    assert!(draws_grid(&mut app, 0), "and Extras on shows it again");

    // A grid turned on while Extras is off shows, but the next Extras off hides it as any other.
    menu(&mut app, EXTRAS);
    menu(&mut app, GRID);
    menu(&mut app, GRID);
    assert_eq!(checked(&app, EXTRAS), Some(false));
    assert!(draws_grid(&mut app, 0), "turned on after Extras went off");
    menu(&mut app, EXTRAS);
    menu(&mut app, EXTRAS);
    assert!(!draws_grid(&mut app, 0), "Extras turned off after it");
}

#[test]
fn a_grid_turned_on_with_extras_off_shows_in_its_own_document_only() {
    let mut app = app_with_b();
    menu(&mut app, GRID);
    menu(&mut app, EXTRAS);
    new_document(&mut app);
    assert!(!draws_grid(&mut app, 1), "a new document's inherited grid is hidden too");
    menu(&mut app, GRID);
    menu(&mut app, GRID);
    assert!(draws_grid(&mut app, 1));
    assert!(!draws_grid(&mut app, 0), "the other document's grid stays hidden");
}

#[test]
fn a_restart_keeps_which_grid_shows_without_extras() {
    for turned_on_after in [false, true] {
        let mut app = app_with_b();
        menu(&mut app, if turned_on_after { EXTRAS } else { GRID });
        menu(&mut app, if turned_on_after { GRID } else { EXTRAS });
        let ctx = app.ctx().clone();
        crate::view_cmds::persist(&mut app, &ctx);
        let saved = app.session.prefs().view_extras.clone();

        let mut session = Session::new();
        session.edit_prefs(|prefs| prefs.view_extras = saved);
        let mut next = PhotocraftApp::new(session, Services::default());
        new_document(&mut next);
        let id = next.session.active().unwrap().doc.id;
        assert_eq!(checked(&next, GRID), Some(true));
        assert_eq!(next.grid_visible(Some(id)), turned_on_after, "Grid turned on after Extras went off: {turned_on_after}");
    }
}
