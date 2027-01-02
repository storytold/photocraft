//! Move tool › Show Previous / Next Layer Boundary (#18432): `]` and `[` step the rollover outline
//! through the visible layers under the pointer, the active layer ends the cycle, and a plain
//! Auto-Select click or drag then takes the layer the outline shows.

use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

struct Stack {
    background: LayerId,
    red: LayerId,
    blue: LayerId,
    green: LayerId,
}

fn paint(app: &mut PhotocraftApp, name: &str, bounds: Rect) -> LayerId {
    let layer = LayerId(app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
    app.session
        .edit("Paint fixture", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    layer
}

/// From the bottom up: Background, Red, Blue, Green (top). At (130, 130) all three have pixels, at
/// (100, 100) Blue and Red, at (70, 70) only Red. The Background is active.
fn stack() -> (Box<PhotocraftApp>, Stack) {
    let mut app = super::move_hover_auto_select_off_tests::app();
    let background = app.session.active().unwrap().doc.layers[0].id;
    let red = paint(&mut app, "Red", Rect::new(60, 60, 140, 140));
    let blue = paint(&mut app, "Blue", Rect::new(90, 90, 170, 170));
    let green = paint(&mut app, "Green", Rect::new(120, 120, 190, 190));
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    (app, Stack { background, red, blue, green })
}

/// The layer the outline shows with the pointer at `at`, as the canvas asks for it in every pass.
fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<LayerId> {
    super::target(app, Some(at), false, false);
    app.canvas_hover_layer
}

/// Show Previous (`]`) or Show Next Layer Boundary (`[`) with the pointer at `at`, then the outline.
fn step(app: &mut PhotocraftApp, previous: bool, at: [f64; 2]) -> Option<LayerId> {
    run(app, previous, json!({"x": at[0], "y": at[1]}));
    hover(app, at)
}

/// The same through the key itself, over the drawn canvas with the pointer where it is.
fn key(app: &mut PhotocraftApp, previous: bool) -> Option<LayerId> {
    testing::key(app, if previous { Key::CloseBracket } else { Key::OpenBracket }, Modifiers::NONE);
    app.canvas_hover_layer
}

fn point(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<LayerId> {
    testing::move_to(app, at, Modifiers::NONE);
    app.canvas_hover_layer
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn active(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().unwrap().active_layer
}

#[test]
fn the_two_commands_are_listed_under_tools_and_run_without_the_shell() {
    let (app, _) = stack();
    let rows = crate::shortcut_dispatch::command_rows(&app);
    for (id, label) in [("move.showPreviousLayerBoundary", "Show Previous Layer Boundary"), ("move.showNextLayerBoundary", "Show Next Layer Boundary")] {
        let row = rows.iter().find(|r| r.command.id == id).unwrap_or_else(|| panic!("{id} has no Keyboard Shortcuts row"));
        assert_eq!(row.paths, [vec!["Tools".to_string(), label.to_string()]], "{id} is filed under Tools");
    }

    // Headless: the engine answers for a pointer position and changes nothing.
    let mut session = photocraft_engine::Session::new();
    let none = session.execute("move.showNextLayerBoundary", json!({"x": 130, "y": 130}));
    assert!(none.is_err(), "no document: refused, not a crash");
    session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut ids = Vec::new();
    for (name, at) in [("Red", 60), ("Blue", 90), ("Green", 120)] {
        ids.push(session.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
        session.execute("select.rect", json!({"x": at, "y": at, "width": 80, "height": 80})).unwrap();
        session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    }
    session.execute("select.deselect", json!({})).unwrap();
    let (red, blue, green) = (ids[0], ids[1], ids[2]);
    let background = session.active().unwrap().doc.layers[0].id;
    session.execute("layer.select", json!({"layer": background.0})).unwrap();
    let before = (session.active().unwrap().revision, session.active().unwrap().active_layer);
    let r = session.execute("move.showPreviousLayerBoundary", json!({"x": 130, "y": 130})).unwrap();
    assert_eq!(r["layers"], json!([green, blue, red]), "the candidates, topmost first, without the Background");
    assert_eq!(r["layer"], json!(red), "one layer up from the topmost wraps to the bottom");
    let r = session.execute("move.showNextLayerBoundary", json!({"x": 130, "y": 130, "from": red})).unwrap();
    assert_eq!(r["layer"], json!(green), "one layer down from the bottom wraps to the top");
    assert_eq!((session.active().unwrap().revision, session.active().unwrap().active_layer), before, "nothing changed");
    session.execute("layer.select", json!({"layer": green})).unwrap();
    let r = session.execute("move.showPreviousLayerBoundary", json!({"x": 130, "y": 130, "from": blue})).unwrap();
    assert_eq!(r["layer"], json!(null), "Green is active: the cycle ends there");
    assert!(session.execute("move.showNextLayerBoundary", json!({"y": 130})).is_err(), "missing x");
    assert!(session.execute("move.showNextLayerBoundary", json!({"x": 1, "y": 1, "from": "Red"})).is_err(), "a bad from");
}

/// Show Previous / Next Layer Boundary run through the shell with these parameters; the layer it
/// gives.
fn run(app: &mut PhotocraftApp, previous: bool, params: serde_json::Value) -> Option<LayerId> {
    let ctx = app.ctx().clone();
    let id = if previous { "move.showPreviousLayerBoundary" } else { "move.showNextLayerBoundary" };
    let out = crate::menus::invoke(app, &ctx, id, params).unwrap();
    out["layer"].as_u64().map(LayerId)
}

const ALL: [f64; 2] = [130.0, 130.0];

#[test]
fn a_given_from_steps_from_that_layer_and_replaces_the_stored_cycle() {
    let (mut app, s) = stack();
    assert_eq!(step(&mut app, true, ALL), Some(s.red), "the stored cycle shows Red");
    // One layer up from Blue is Green; from the stored Red it would be Blue.
    assert_eq!(run(&mut app, true, json!({"x": 130, "y": 130, "from": s.blue.0})), Some(s.green), "the step starts at the given layer");
    assert_eq!(hover(&mut app, ALL), Some(s.green), "the result is the cycle now");
    assert_eq!(step(&mut app, false, ALL), Some(s.blue), "the next step starts from the result, not from the old cycle");
    // Without `from` the stored cycle stays the start: one layer up from Blue.
    assert_eq!(run(&mut app, true, json!({"x": 130, "y": 130})), Some(s.green));
    assert_eq!(run(&mut app, true, json!({"x": 130, "y": 130, "from": null})), Some(s.red), "a null `from` is no `from`");

    // A given layer restarts a cycle the active layer ended.
    let (mut app, s) = stack();
    app.run("layer.select", json!({"layer": s.blue.0})).unwrap();
    assert_eq!([step(&mut app, true, ALL), step(&mut app, true, ALL)], [Some(s.red), None], "Blue is active: the cycle ended");
    assert_eq!(run(&mut app, true, json!({"x": 130, "y": 130})), None, "without `from` the ended cycle stays ended");
    assert_eq!(run(&mut app, true, json!({"x": 130, "y": 130, "from": s.green.0})), Some(s.red), "one layer up from Green wraps to Red");
    assert_eq!(hover(&mut app, ALL), Some(s.red));
    let ctx = app.ctx().clone();
    let bad = crate::menus::invoke(&mut app, &ctx, "move.showNextLayerBoundary", json!({"x": 130, "y": 130, "from": "Red"}));
    assert!(bad.is_err(), "a `from` that is no layer id is refused");
}

/// The one test over the drawn canvas: the keys find the pointer, the outline follows them, and a press takes the layer
/// it shows. The rules of the cycle are the tests below.
#[test]
fn brackets_cycle_the_outline_under_the_pointer_and_a_click_or_drag_takes_the_layer_it_shows() {
    let (mut app, s) = stack();
    assert_eq!(point(&mut app, ALL), Some(s.green), "the outline starts on the topmost layer");
    let h0 = history(&app);
    let brush = app.session.tools.brush.size;
    assert_eq!([key(&mut app, true), key(&mut app, true), key(&mut app, false)], [Some(s.red), Some(s.blue), Some(s.red)]);
    assert_eq!(history(&app), h0, "the keys add no history state");
    assert_eq!(active(&app), Some(s.background), "the keys change no layer");
    assert_eq!(app.session.tools.brush.size, brush, "with the Move tool the keys leave the brush size");

    testing::click(&mut app, ALL, Modifiers::NONE);
    assert_eq!(active(&app), Some(s.red), "the click picks the outlined layer, not the topmost Green");
    assert_eq!(history(&app), h0, "a click adds no history state");

    // A drag after cycling moves the outlined layer.
    app.run("layer.select", json!({"layer": s.background.0})).unwrap();
    assert_eq!(point(&mut app, [70.0, 70.0]), Some(s.red), "the pointer leaves, which ends the cycle");
    assert_eq!(point(&mut app, ALL), Some(s.green));
    assert_eq!(key(&mut app, true), Some(s.red));
    let h0 = history(&app);
    testing::press(&mut app, ALL, Modifiers::NONE);
    for x in [140.0, 170.0] {
        testing::move_to(&mut app, [x, 130.0], Modifiers::NONE);
    }
    testing::release(&mut app, [170.0, 130.0], Modifiers::NONE);
    let st = app.session.active().unwrap();
    let bounds = |id: LayerId| photocraft_compose::bounds::content_bounds(st.doc.layer(id).unwrap().surface().unwrap());
    assert!(bounds(s.red).x0 > 60, "Red moved right: {:?}", bounds(s.red));
    assert_eq!(bounds(s.green).x0, 120, "Green stayed");
    assert_eq!(st.active_layer, Some(s.red));
    assert_eq!(st.history.past_len(), h0 + 1);
    assert_eq!(st.history.entries().pop().as_deref(), Some("Move"));

    // Another tool keeps the keys for its brush size.
    crate::tool_memory::select(&mut app, Tool::Brush);
    let size = app.session.tools.brush.size;
    key(&mut app, true);
    assert!(app.session.tools.brush.size > size, "] grows the brush");
    key(&mut app, false);
    key(&mut app, false);
    assert!(app.session.tools.brush.size < size, "[ shrinks it");
    assert_eq!(active(&app), Some(s.red));
}

#[test]
fn the_cycle_goes_through_the_layers_with_pixels_under_the_pointer_and_wraps_both_ways() {
    let (mut app, s) = stack();
    assert_eq!([true; 4].map(|up| step(&mut app, up, ALL)), [Some(s.red), Some(s.blue), Some(s.green), Some(s.red)]);
    assert_eq!(hover(&mut app, [136.0, 130.0]), Some(s.green), "a pointer move puts the outline back on the topmost layer");
    assert_eq!([false; 3].map(|up| step(&mut app, up, [136.0, 130.0])), [Some(s.blue), Some(s.red), Some(s.green)]);

    // Two layers alternate; with one the outline stays, and the Background is never added.
    let two = [100.0, 100.0];
    assert_eq!(hover(&mut app, two), Some(s.blue));
    assert_eq!([true, true, false].map(|up| step(&mut app, up, two)), [Some(s.red), Some(s.blue), Some(s.red)]);
    let one = [70.0, 70.0];
    assert_eq!(hover(&mut app, one), Some(s.red));
    assert_eq!([true, false].map(|up| step(&mut app, up, one)), [Some(s.red); 2]);

    // A hidden layer is skipped.
    app.run("layer.setProps", json!({"layer": s.blue.0, "visible": false})).unwrap();
    assert_eq!(hover(&mut app, ALL), Some(s.green));
    assert_eq!([true, true].map(|up| step(&mut app, up, ALL)), [Some(s.red), Some(s.green)]);
}

#[test]
fn the_active_layer_ends_the_cycle_until_the_pointer_moves() {
    let (mut app, s) = stack();
    app.run("layer.select", json!({"layer": s.blue.0})).unwrap();
    assert_eq!(hover(&mut app, ALL), Some(s.green));
    assert_eq!([true, true, true, false].map(|up| step(&mut app, up, ALL)), [Some(s.red), None, None, None]);
    assert_eq!(hover(&mut app, [131.0, 130.0]), None, "a 1 px move keeps the ended cycle");
    let moved = [134.0, 130.0];
    assert_eq!(hover(&mut app, moved), Some(s.green), "a 4 px move brings the outline back on the topmost layer");
    assert_eq!(step(&mut app, false, moved), None, "from the topmost, the next layer down is the active one");
}

#[test]
fn a_pointer_leaving_the_cycle_ends_it_while_the_outline_is_off() {
    // A button down, then another tool current: the pointer leaves and comes back to the same pixel.
    let (mut app, s) = stack();
    for case in ["pressed", "other tool"] {
        assert_eq!(hover(&mut app, [130.5, 130.5]), Some(s.green));
        assert_eq!(step(&mut app, true, [130.5, 130.5]), Some(s.red));
        if case == "pressed" {
            assert_eq!(super::target(&mut app, Some([136.5, 130.5]), false, true), None);
        } else {
            app.ui.tool = Tool::Brush;
            assert_eq!(super::target(&mut app, Some([136.5, 130.5]), false, false), None);
            app.ui.tool = Tool::Move;
        }
        assert_eq!(hover(&mut app, [130.5, 130.5]), Some(s.green), "{case}: back on the pixel, the outline starts on the topmost layer");
    }
}

#[test]
fn a_tool_switch_ends_the_cycle() {
    let (mut app, s) = stack();
    assert_eq!(step(&mut app, true, ALL), Some(s.red));
    crate::tool_memory::select(&mut app, Tool::Brush);
    crate::tool_memory::select(&mut app, Tool::Move);
    assert_eq!(hover(&mut app, ALL), Some(s.green), "the pointer never moved, yet the outline starts on the topmost layer");
}

#[test]
fn a_cycled_layer_with_no_pixels_under_the_pointer_gives_way_to_the_topmost() {
    let (mut app, s) = stack();
    // Red ends at x = 140: at (139, 139) it has pixels, at (140, 140), one pixel on, it has none.
    assert_eq!(step(&mut app, true, [139.5, 139.5]), Some(s.red));
    assert_eq!(hover(&mut app, [140.5, 140.5]), Some(s.green), "the outline shows the layer a click there picks");
    assert_eq!(hover(&mut app, [139.5, 139.5]), Some(s.green), "the dropped cycle doesn't come back");
}
