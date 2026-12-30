//! #17520: a Gradient tool drag starts only once the pointer has moved at least 4 screen points
//! from the press. A press, a move of 3 pixels and a release change nothing (no layer, no History
//! state), in both the live and the Classic gradient mode; 4 pixels or more draw as before.
//! #17858: the 4 are screen points on any display, not physical pixels.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ToolEvent;
use crate::state::Tool;

/// An 800x600 RGB document with an empty pixel layer "Top" active, the Gradient tool and the
/// view at `zoom` (1 = 100 %).
fn app(classic: bool, zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = classic;
    app.sync_views();
    let v = &mut app.ui.views[0];
    v.zoom = zoom;
    // The press point in the middle of the view, so it is on the canvas at every zoom.
    v.center = [100.0, 300.0];
    v.clear_pending();
    app
}

/// Shows the app on a display of `ppp` pixels per point: the canvas maps the view with it from the next frame on.
fn on_display(app: &mut PhotocraftApp, ppp: f32) {
    crate::canvas::testing::frame(app);
    app.canvas_tools.frames.as_mut().unwrap().pixels_per_point(ppp);
    crate::canvas::testing::frame(app);
    assert_eq!(app.ctx().pixels_per_point(), ppp, "the frames run at {ppp} pixels per point");
}

fn none() -> egui::Modifiers {
    egui::Modifiers::NONE
}

/// Press at (100, 300) in document pixels, move `moves` along x, release at the last one.
fn drag(app: &mut PhotocraftApp, moves: &[f64]) {
    crate::canvas::tool_event(app, ToolEvent::Down { x: 100.0, y: 300.0, pressure: 1.0 }, none());
    for &x in moves {
        crate::canvas::tool_event(app, ToolEvent::Move { x, y: 300.0, pressure: 1.0 }, none());
    }
    let x = moves.last().copied().unwrap_or(100.0);
    crate::canvas::tool_event(app, ToolEvent::Up { x, y: 300.0 }, none());
}

/// (Gradient Fill layer count, History length, the Top layer's pixels as painted bounds). A live
/// gradient drawn on the empty "Top" layer turns that layer into the fill (#12015), so the fills are
/// counted, not the layers.
fn state(app: &PhotocraftApp) -> (usize, usize, photocraft_geom::Rect) {
    let st = app.session.active().unwrap();
    let top = st.doc.layers.iter().find(|l| l.name == "Top").and_then(|l| l.surface()).map_or(photocraft_geom::Rect::EMPTY, |s| s.content_bounds());
    (fills(&st.doc), st.history.past_len(), top)
}

fn fills(doc: &photocraft_doc::Document) -> usize {
    doc.layers.iter().filter(|l| matches!(l.content, photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Gradient { .. }))).count()
}

#[test]
fn a_drag_under_4_pixels_changes_nothing() {
    for classic in [false, true] {
        for moves in [&[101.0][..], &[103.0], &[101.0, 103.0]] {
            let mut app = app(classic, 1.0);
            let before = state(&app);
            drag(&mut app, moves);
            assert_eq!(state(&app), before, "classic {classic}, moves {moves:?}: no layer, no History state, no pixels");
        }
    }
}

#[test]
fn a_drag_of_4_pixels_or_more_draws() {
    for classic in [false, true] {
        for moves in [&[104.0][..], &[105.0], &[110.0], &[103.0, 106.0]] {
            let mut app = app(classic, 1.0);
            let before = state(&app);
            drag(&mut app, moves);
            let after = state(&app);
            assert_eq!(after.1, before.1 + 1, "classic {classic}, moves {moves:?}: one History state");
            if classic {
                assert_ne!(after.2, before.2, "classic {classic}, moves {moves:?}: the Top layer is painted");
            } else {
                assert_eq!(after.0, before.0 + 1, "moves {moves:?}: a Gradient Fill layer");
            }
        }
    }
}

#[test]
fn a_drag_that_started_draws_even_when_it_comes_back() {
    let mut app = app(false, 1.0);
    let before = state(&app);
    drag(&mut app, &[110.0, 102.0]);
    assert_eq!(state(&app).0, before.0 + 1);
}

#[test]
fn a_drag_that_started_and_ends_on_the_press_point_changes_nothing() {
    // A zero-length gradient has no direction; main drew nothing for it either.
    for classic in [false, true] {
        let mut app = app(classic, 1.0);
        let before = state(&app);
        drag(&mut app, &[110.0, 100.0]);
        assert_eq!(state(&app), before, "classic {classic}: no layer, no History state, no pixels");
    }
}

#[test]
fn the_threshold_is_in_screen_pixels_at_other_zooms() {
    // At 200 % two document pixels are 4 screen pixels: the drag starts.
    let mut app = app(false, 2.0);
    let before = state(&app);
    drag(&mut app, &[102.0]);
    assert_eq!(state(&app).0, before.0 + 1, "200 %: 2 px = 4 screen pixels draws");
    // At 50 % six document pixels are 3 screen pixels: nothing happens.
    let mut app = self::app(false, 0.5);
    let before = state(&app);
    drag(&mut app, &[106.0]);
    assert_eq!(state(&app), before, "50 %: 6 px = 3 screen pixels changes nothing");
}

/// Whether a press at (100, 300) and a move along x to each of `moves`, released at the last, draws in `classic` or
/// Gradient mode with the view at `zoom` on a display of `ppp` pixels per point.
fn draws(classic: bool, zoom: f32, ppp: f32, moves: &[f64]) -> bool {
    let mut app = app(classic, zoom);
    on_display(&mut app, ppp);
    let before = state(&app);
    drag(&mut app, moves);
    let after = state(&app);
    assert!(after.1 <= before.1 + 1, "at most one History state");
    after.1 == before.1 + 1
}

/// #17858: the threshold is 4 screen points, whatever the display's pixels per point, in both modes. 100 % shows one
/// document pixel per screen pixel, so at 2 pixels per point a point is 2 document pixels at 100 % and 1 at 200 %.
#[test]
fn the_threshold_is_4_screen_points_on_any_display() {
    for classic in [false, true] {
        for (zoom, ppp, under, at) in [(1.0, 1.0, 103.0, 104.0), (2.0, 1.0, 101.5, 102.0), (1.0, 2.0, 107.0, 108.0), (2.0, 2.0, 103.0, 104.0)] {
            let case = format!("classic {classic}, zoom {zoom}, {ppp} pixels per point");
            assert!(!draws(classic, zoom, ppp, &[under]), "{case}: a move to {under} is under 4 points and changes nothing");
            assert!(draws(classic, zoom, ppp, &[at]), "{case}: a move to {at} is 4 points and draws");
        }
    }
}

/// #17858: the live fill layer appears at the first move at least 4 points from the press, not before, and the drawn
/// line runs from the press to that move, in both modes (#17522 measured the start at the press point).
#[test]
fn the_gradient_appears_at_the_first_move_4_points_from_the_press() {
    for classic in [false, true] {
        for (zoom, ppp, under, at) in [(1.0, 1.0, 103.0, 104.0), (2.0, 2.0, 103.0, 104.0)] {
            let case = format!("classic {classic}, zoom {zoom}, {ppp} pixels per point");
            let mut app = app(classic, zoom);
            on_display(&mut app, ppp);
            let layers = state(&app).0;
            let shown = |app: &mut PhotocraftApp| crate::gradient_ui::display_doc(app, 0, None).map(|(doc, _)| fills(&doc));
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 300.0, pressure: 1.0 }, none());
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: under, y: 300.0, pressure: 1.0 }, none());
            assert!(!app.canvas_tools.gradient.started, "{case}: {under} has not started the drag");
            assert_eq!(shown(&mut app), None, "{case}: no live layer before the drag starts");
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: at, y: 300.0, pressure: 1.0 }, none());
            let draw = &app.canvas_tools.gradient;
            assert!(draw.started, "{case}: {at} starts the drag");
            assert_eq!((draw.from, draw.to), (Some([100.0, 300.0]), [at as f32, 300.0]), "{case}: the line");
            let expected = if classic { None } else { Some(layers + 1) };
            assert_eq!(shown(&mut app), expected, "{case}: the live fill layer is shown at that move (Gradient mode)");
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: at, y: 300.0 }, none());
        }
    }
}
