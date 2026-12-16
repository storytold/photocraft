//! #13317: with the Polygon tool, ⌥ (Alt) held at the press with no shape layer active picks the
//! colour under the pointer as the foreground and the tool's Fill instead of drawing or opening
//! the Create dialog; ⇧⌥ does the same. ⌥ pressed only after the drag started still draws from the
//! centre.

use egui::Modifiers;
use photocraft_doc::{Fill, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::in_gesture;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const RED: [u8; 3] = [220, 30, 30];
const BLACK: [u8; 3] = [0, 0, 0];
/// A point on the red layer.
const ON_RED: [f64; 2] = [200.0, 175.0];

/// The issue's test document: 800 × 600, white Background, a red (220,30,30) pixel layer at
/// 100,100 to 300,250 (active), black foreground, the Polygon tool in Shape mode.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Polygon;
    app
}

/// What a press could change: history states, layers, open dialogs and colour samplers.
fn document_state(app: &PhotocraftApp) -> (usize, usize, usize, usize) {
    let st = app.session.active().unwrap();
    (st.history.past_len(), st.doc.layers.len(), app.framework.dialogs.stack().ids().count(), st.color_samplers.len())
}

/// The foreground colour in 8-bit RGB.
fn foreground(app: &PhotocraftApp) -> [u8; 3] {
    let c = app.session.tools.foreground;
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

/// The tool's Fill colour: a solid Fill follows the foreground (`vector_ui::shapes::tool_paint`).
fn tool_fill(app: &PhotocraftApp) -> [u8; 3] {
    let o = &app.ui.tool_options;
    assert!(o.shape_fill && o.shape_fill_gradient.is_none(), "a solid Fill");
    foreground(app)
}

/// Press at `from` with `press` held, move to `to` with `rest`, release there with `rest`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

/// The active layer's Fill colour in 8-bit RGB, which must be a shape layer with a solid Fill.
fn active_shape_fill(app: &PhotocraftApp) -> [u8; 3] {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("a shape layer, not {:?}", layer.name) };
    let Some(Fill::Solid(c)) = &shape.fill else { panic!("a solid Fill, not {:?}", shape.fill) };
    let [r, g, b, _] = c.to_rgba8();
    [r, g, b]
}

#[test]
fn alt_click_on_the_red_layer_picks_it_as_foreground_and_fill() {
    for press in [Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
        let mut app = app();
        let before = document_state(&app);
        drag(&mut app, ON_RED, ON_RED, press, press);
        assert_eq!(foreground(&app), RED, "{press:?}: foreground #DC1E1E");
        assert_eq!(tool_fill(&app), RED, "{press:?}: Fill 220,30,30");
        assert_eq!(document_state(&app), before, "{press:?}: no History state, layer, dialog or colour sampler");
        assert!(!in_gesture(&app), "{press:?}: the release ends the sampling");
        // The next shape is drawn in that Fill.
        drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::NONE);
        assert_eq!(active_shape_fill(&app), RED, "{press:?}: the next polygon's Fill");
    }
}

#[test]
fn alt_pressed_after_the_drag_started_still_draws_from_the_centre() {
    let mut app = app();
    let layers = document_state(&app).1;
    drag(&mut app, [400.0, 300.0], [500.0, 350.0], Modifiers::NONE, Modifiers::ALT);
    assert_eq!(foreground(&app), BLACK, "nothing sampled");
    assert_eq!(document_state(&app).1, layers + 1, "a polygon was drawn");
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("a shape layer") };
    // The polygon fills the dragged box (#16066), so the centre of the box is the middle of the anchors' extent; the
    // mean of a pentagon's anchors is not.
    let knots = &shape.path.subpaths[0].knots;
    let mid = |f: fn(&photocraft_doc::vector::Knot) -> f64| {
        let (lo, hi) = knots.iter().map(f).fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        (lo + hi) / 2.0
    };
    let (cx, cy) = (mid(|k| k.anchor.x), mid(|k| k.anchor.y));
    assert!((cx - 400.0).abs() < 1e-6 && (cy - 300.0).abs() < 1e-6, "centred on the press: ({cx}, {cy})");
}
