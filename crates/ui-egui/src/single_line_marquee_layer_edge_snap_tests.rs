//! #28579: with snapping on, a Single Row or Single Column Marquee click or drag beside a layer's edge or centre or the
//! canvas edge or centre selects the line under the pointer, as in the reference application. Only guides and the
//! visible grid pull it.

use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const TOOLS: [Tool; 2] = [Tool::SingleColumnMarquee, Tool::SingleRowMarquee];

/// The issue's document at `zoom`: 800 x 600 with a white Background and an active layer of 200 x 150 px at 100,100.
/// View > Snap is on with Snap To > Guides, Layers and Document Bounds.
fn app(tool: Tool, zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    // The new view's pending open fit would replace `zoom` on the first canvas pass.
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    // The selection's task bar would take presses below the selection.
    app.ui.panels.context_task_bar = false;
    app.ui.tool = tool;
    app.ui.extras.snap = true;
    let to = &app.ui.view.snap_to;
    assert!(to.guides && to.layers && to.document_bounds, "the default Snap To targets");
    app
}

/// The middle of line `at`, away from every target of the other axis.
fn point(tool: Tool, at: i32) -> [f64; 2] {
    let at = f64::from(at) + 0.5;
    if tool == Tool::SingleRowMarquee { [350.0, at] } else { [at, 350.0] }
}

/// The next case of a shared app, without the selection of the one before.
fn deselect(app: &mut PhotocraftApp) {
    if app.session.active().unwrap().doc.selection.is_some() {
        app.run("select.deselect", json!({})).unwrap();
    }
}

/// Clicks line `at`, scrolled to the middle of the canvas so the press is not off its edge.
fn click(app: &mut PhotocraftApp, at: i32, mods: Modifiers) {
    let [x, y] = point(app.ui.tool, at);
    app.ui.views[0].center = [x as f32, y as f32];
    app.ui.views[0].clear_pending();
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y }, mods);
}

/// The selected lines of the active tool, first to last.
fn lines(app: &PhotocraftApp) -> Vec<i32> {
    let Some(selection) = app.session.active().unwrap().doc.selection.as_ref() else { return Vec::new() };
    let row = app.ui.tool == Tool::SingleRowMarquee;
    (0..if row { 600 } else { 800 })
        .filter(|&at| {
            let (x, y) = if row { (350, at) } else { (at, 350) };
            selection.sample_channel(x, y, 0) > 0.5
        })
        .collect()
}

/// Lines beside the layer's edges and centre, the canvas centre and the canvas edges. The snap reaches 7 screen points,
/// 3.5 px at 200 %, so at 200 % the canvas-edge lines lie 2 px from the edge, inside it; at 100 % they lie 4 px away.
fn beside(tool: Tool, zoom: f32) -> &'static [i32] {
    let near = zoom > 1.5;
    match (tool == Tool::SingleRowMarquee, near) {
        (true, false) => &[98, 248, 173, 298, 4, 595],
        (true, true) => &[98, 248, 173, 298, 2, 597],
        (false, false) => &[98, 101, 298, 198, 398, 4, 795],
        (false, true) => &[98, 101, 298, 198, 398, 2, 797],
    }
}

#[test]
fn clicks_beside_layer_and_canvas_lines_select_the_line_under_the_pointer() {
    for tool in TOOLS {
        let mut app = app(tool, 1.0);
        for (zoom, background) in [(1.0, false), (2.0, false), (1.0, true)] {
            app.ui.views[0].zoom = zoom;
            if background {
                let id = app.session.active().unwrap().doc.background().unwrap().id;
                app.run("layer.select", json!({"layer": id.0})).unwrap();
            }
            for &at in beside(tool, zoom) {
                deselect(&mut app);
                click(&mut app, at, Modifiers::NONE);
                assert_eq!(lines(&app), [at], "{tool:?} at zoom {zoom}, Background active: {background}");
            }
        }
    }
}

#[test]
fn a_drag_selects_the_line_at_its_release() {
    let mut app = app(Tool::SingleColumnMarquee, 1.0);
    for (tool, from, to) in [(Tool::SingleColumnMarquee, 322, 98), (Tool::SingleColumnMarquee, 322, 298), (Tool::SingleRowMarquee, 322, 248)] {
        deselect(&mut app);
        app.ui.tool = tool;
        let m = Modifiers::NONE;
        let ([x, y], [to_x, to_y]) = (point(tool, from), point(tool, to));
        app.ui.views[0].center = [x.midpoint(to_x) as f32, y.midpoint(to_y) as f32];
        app.ui.views[0].clear_pending();
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Move { x: x.midpoint(to_x), y: y.midpoint(to_y), pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, m);
        assert_eq!(lines(&app), [to], "{tool:?}");
    }
}

/// A selection over part of every line used below: a click in it selects the line, where one on a whole selected line
/// deselects.
fn select_part(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 760, "height": 560})).unwrap();
}

/// A click inside a selection takes its own path to the line; Add, Subtract and Intersect clicks act on the line under
/// the pointer, and a click on the selected line deselects.
#[test]
fn clicks_with_a_selection_act_on_the_line_under_the_pointer() {
    let shift_alt = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
    for tool in TOOLS {
        let mut app = app(tool, 1.0);
        select_part(&mut app);
        click(&mut app, 98, Modifiers::NONE);
        assert_eq!(lines(&app), [98], "{tool:?}: a click inside the selection");
        click(&mut app, 103, Modifiers::SHIFT);
        assert_eq!(lines(&app), [98, 103], "{tool:?}: Add");
        click(&mut app, 98, Modifiers::ALT);
        assert_eq!(lines(&app), [103], "{tool:?}: Subtract");
        click(&mut app, 98, Modifiers::SHIFT);
        click(&mut app, 103, shift_alt);
        assert_eq!(lines(&app), [103], "{tool:?}: Intersect");
        click(&mut app, 103, Modifiers::NONE);
        assert_eq!(lines(&app), [0; 0], "{tool:?}: a click on the selected line deselects");
    }
}

#[test]
fn guides_and_the_visible_grid_still_pull() {
    for (tool, orientation, guide) in [(Tool::SingleColumnMarquee, "vertical", 500), (Tool::SingleRowMarquee, "horizontal", 450)] {
        let mut app = app(tool, 1.0);
        app.run("view.newGuide", json!({"orientation": orientation, "position": guide})).unwrap();
        for at in [guide - 5, guide + 5] {
            for inside in [false, true] {
                deselect(&mut app);
                if inside {
                    select_part(&mut app);
                }
                click(&mut app, at, Modifiers::NONE);
                assert_eq!(lines(&app), [guide], "{tool:?}: a click on {at}, inside a selection: {inside}");
            }
        }

        app.run("view.clearGuides", json!({})).unwrap();
        deselect(&mut app);
        app.run(
            "prefs.set",
            json!({"values": {"guidesGridAndSlices.gridUnit": "pixels", "guidesGridAndSlices.gridlineEvery": 120.0, "guidesGridAndSlices.subdivisions": 3}}),
        )
        .unwrap();
        app.ui.view.snap_to.grid = true;
        app.ui.extras.grid = true;
        click(&mut app, 443, Modifiers::NONE);
        assert_eq!(lines(&app), [440], "{tool:?}: the grid's subdivision at 440");
    }
}
