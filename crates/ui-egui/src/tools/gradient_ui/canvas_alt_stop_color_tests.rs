//! Real canvas Alt input edits a selected live colour stop, never its location or the foreground (#17501).
use super::canvas_testing::{click, document, get, label, settle, states};
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, key, move_to, press, raw_frame, release, to_screen};
use egui::{Event, Modifiers, PointerButton};
use photocraft_doc::{Fill, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::{Value, json};

const ALT: Modifiers = Modifiers { alt: true, ..Modifiers::NONE };
const STOP: [f64; 2] = [250.0, 300.0];
const PICK: [f64; 2] = [400.0, 300.0];
/// Off the line and every control, with a colour the foreground does not have.
const BESIDE: [f64; 2] = [400.0, 200.0];

/// The gradient from (100, 300) to (700, 300) with a green stop on [`STOP`], none selected.
fn setup() -> (Box<PhotocraftApp>, LayerId) {
    document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [0.25, "#00ff00"], [1, "#ffffff"]]))
}
fn stop_rgb(app: &PhotocraftApp) -> [f32; 3] {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let Fill::Gradient { stops, .. } = cmds::source_view(crate::gradient_ui::fill_of(layer).unwrap()) else { panic!("gradient") };
    stops[1].1.to_rgb()
}
fn expected(app: &mut PhotocraftApp, at: [f64; 2]) -> [f32; 3] {
    crate::canvas::sampling::composite_color(app, at[0], at[1]).unwrap()
}
fn same_rgb(a: [f32; 3], b: [f32; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        assert!((a - b).abs() < 1e-5, "selected stop must take the release composite: {a} != {b}");
    }
}
fn geometry(value: &Value) -> Value {
    json!({"from":value["from"],"to":value["to"],"locations": value["stops"].as_array().unwrap().iter().map(|stop| stop[0].clone()).collect::<Vec<_>>()})
}

/// What a sample must leave alone, and the undo that takes it back.
struct Before {
    states: usize,
    gradient: Value,
    foreground: [f32; 4],
    label: Option<String>,
}

fn before(app: &mut PhotocraftApp) -> Before {
    Before { states: states(app), gradient: get(app), foreground: app.session.tools.foreground, label: label(app) }
}

/// The gesture that ended sampled `rgb` into the stop as one state; undo then gives the old gradient back.
fn sampled(app: &mut PhotocraftApp, before: &Before, rgb: [f32; 3], what: &str) {
    same_rgb(stop_rgb(app), rgb);
    assert_eq!(geometry(&get(app)), geometry(&before.gradient), "{what}: the stop stays where it is");
    assert_eq!(states(app), before.states + 1, "{what}: one History state");
    assert_eq!(label(app).as_deref(), Some("Change color stop color"), "{what}");
    assert_eq!(app.session.tools.foreground, before.foreground, "{what}: not the foreground eyedropper");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(get(app), before.gradient, "{what}: undo gives the gradient back");
    settle(app);
}

/// The gesture that ended changed nothing and renamed no state.
fn unchanged(app: &mut PhotocraftApp, before: &Before, what: &str) {
    assert_eq!(get(app), before.gradient, "{what}: the gradient");
    assert_eq!(app.session.tools.foreground, before.foreground, "{what}: the foreground");
    assert_eq!(states(app), before.states, "{what}: no History state");
    assert_eq!(label(app), before.label, "{what}: the state before keeps its name");
    settle(app);
}

#[test]
fn an_alt_click_or_drag_samples_its_release_into_the_selected_stop_as_one_state() {
    let (mut app, _) = setup();
    click(&mut app, STOP);
    let was = before(&mut app);
    let rgb = expected(&mut app, PICK);
    assert_ne!(rgb, stop_rgb(&app), "a sample changes the stop");

    press(&mut app, PICK, ALT);
    unchanged(&mut app, &was, "the press alone");
    release(&mut app, PICK, ALT);
    sampled(&mut app, &was, rgb, "a click");

    press(&mut app, STOP, ALT);
    move_to(&mut app, [325.0, 300.0], ALT);
    move_to(&mut app, PICK, ALT);
    unchanged(&mut app, &was, "a drag from the stop itself, still held");
    release(&mut app, PICK, ALT);
    sampled(&mut app, &was, rgb, "a drag from the stop itself");

    press(&mut app, STOP, ALT);
    move_to(&mut app, PICK, Modifiers::NONE);
    release(&mut app, PICK, Modifiers::NONE);
    sampled(&mut app, &was, rgb, "Alt released during the drag");

    // The whole click in one frame's events, Alt going up after the button and before it.
    for alt_up_first in [false, true] {
        let at = to_screen(&app, PICK);
        let button = |pressed, modifiers| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers };
        let mut events = vec![Event::ModifiersChanged(ALT), Event::PointerMoved(at), button(true, ALT)];
        if alt_up_first {
            events.push(Event::ModifiersChanged(Modifiers::NONE));
        }
        events.push(button(false, if alt_up_first { Modifiers::NONE } else { ALT }));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        raw_frame(&mut app, events);
        for _ in 0..4 {
            frame(&mut app);
        }
        sampled(&mut app, &was, rgb, &format!("a click in one batch, Alt up first: {alt_up_first}"));
    }
}

#[test]
fn a_sample_that_is_cancelled_or_whose_target_changed_edits_nothing() {
    let (mut app, layer) = setup();
    click(&mut app, STOP);
    let was = before(&mut app);
    assert_ne!(stop_rgb(&app), expected(&mut app, PICK), "a sample would change the stop");

    press(&mut app, STOP, ALT);
    move_to(&mut app, PICK, ALT);
    key(&mut app, egui::Key::Escape, ALT);
    release(&mut app, PICK, ALT);
    unchanged(&mut app, &was, "Escape");

    press(&mut app, STOP, ALT);
    release(&mut app, [810.0, 300.0], ALT);
    unchanged(&mut app, &was, "released outside the image");

    // The layer selection goes away and comes back during the gesture.
    app.run("layer.new.layer", json!({})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": layer.0})).unwrap();
    frame(&mut app);
    let was = before(&mut app);
    assert!(super::sample_target(&app).is_some(), "the stop is still selected");
    press(&mut app, STOP, ALT);
    for id in [other, layer] {
        app.run("layer.select", json!({"layer": id.0})).unwrap();
    }
    release(&mut app, PICK, ALT);
    unchanged(&mut app, &was, "another layer selected and back");

    // Another document comes to the front during the gesture.
    assert!(super::sample_target(&app).is_some(), "the stop is still selected");
    let first = app.session.active_index().unwrap();
    press(&mut app, STOP, ALT);
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    frame(&mut app);
    release(&mut app, PICK, ALT);
    app.session.set_active(first);
    frame(&mut app);
    unchanged(&mut app, &was, "another document");

    // The stop's own colour: a command that changes nothing keeps the state before it, name and all.
    app.run(cmds::STOP, json!({"action": "color", "index": 1, "color": "#000000"})).unwrap();
    click(&mut app, STOP);
    // A state with another name than the sample's, so a rename by the sample shows. The stop stays selected.
    app.run("layer.renameLayer", json!({"name": "Before no-op sample"})).unwrap();
    frame(&mut app);
    assert_ne!(label(&app).as_deref(), Some("Change color stop color"), "the state before has its own name");
    let at = [50.0, 200.0]; // Before the gradient's start the composite is black too.
    assert_eq!(expected(&mut app, at), stop_rgb(&app));
    assert!(super::sample_target(&app).is_some(), "the selected stop takes the sample");
    let was = before(&mut app);
    press(&mut app, at, ALT);
    release(&mut app, at, ALT);
    assert!(!app.ui.status_error, "the command succeeds: {}", app.ui.status);
    unchanged(&mut app, &was, "the colour it has");

    // The stop is deleted during the gesture: its index now names another one.
    press(&mut app, STOP, ALT);
    app.run(cmds::STOP, json!({"action": "delete", "index": 1})).unwrap();
    let was = before(&mut app);
    release(&mut app, PICK, ALT);
    unchanged(&mut app, &was, "the stop deleted");
}

#[test]
fn without_a_selected_colour_stop_alt_keeps_the_foreground_eyedropper() {
    let (mut app, _) = setup();
    let picks_foreground = |app: &mut PhotocraftApp, what: &str| {
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        let rgb = expected(app, BESIDE);
        let was = before(app);
        press(app, BESIDE, ALT);
        release(app, BESIDE, ALT);
        same_rgb(app.session.tools.foreground[..3].try_into().unwrap(), rgb);
        assert_eq!(states(app), was.states, "{what}: no History state");
        settle(app);
        was.gradient
    };
    let gradient = picks_foreground(&mut app, "nothing selected");
    assert_eq!(get(&mut app), gradient);

    // The midpoint of the 25 % to 100 % segment, its diamond 18 px above the line.
    click(&mut app, [475.0, 282.0]);
    let gradient = picks_foreground(&mut app, "a midpoint selected");
    assert_eq!(get(&mut app), gradient);

    // Shift+Alt places a colour sampler, also with a stop selected.
    click(&mut app, STOP);
    // A colour the picture does not have at BESIDE, so a pick into the foreground shows.
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let was = before(&mut app);
    let samplers = app.session.active().unwrap().color_samplers.len();
    press(&mut app, BESIDE, Modifiers::ALT | Modifiers::SHIFT);
    release(&mut app, BESIDE, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(app.session.active().unwrap().color_samplers.len(), samplers + 1);
    assert_eq!(get(&mut app), was.gradient);
    assert_eq!(app.session.tools.foreground, was.foreground);
    settle(&mut app);

    // The selected stop is deleted by a command: its index does not name the next one.
    assert!(super::sample_target(&app).is_some(), "the stop is selected");
    app.run(cmds::STOP, json!({"action": "delete", "index": 1})).unwrap();
    frame(&mut app);
    let gradient = picks_foreground(&mut app, "the selected stop deleted");
    assert_eq!(get(&mut app), gradient);
}

#[test]
fn alt_over_the_image_shows_the_pipette_while_a_stop_is_selected() {
    use craft::behavior::{Cursor, IconId, PaintedCursor};
    use craft::ui::runtime::cursor::current;
    const OUTSIDE: [f64; 2] = [400.0, -20.0];
    let (mut app, _) = setup();
    move_to(&mut app, OUTSIDE, ALT);
    let outside = current(app.ctx());
    click(&mut app, STOP);
    let was = before(&mut app);
    let normal = current(app.ctx());
    move_to(&mut app, STOP, ALT);
    assert!(matches!(current(app.ctx()), Some(Cursor::Painted(PaintedCursor::Tool { icon, .. })) if icon == IconId::new("eyedropper")));
    move_to(&mut app, STOP, Modifiers::NONE);
    // The injected event used the last pass's tool-region parts; let the restored overlay publish its hover.
    frame(&mut app);
    assert_eq!(current(app.ctx()), normal);
    move_to(&mut app, OUTSIDE, ALT);
    assert_eq!(current(app.ctx()), outside, "off the image the cursor is as with no stop selected");
    unchanged(&mut app, &was, "hovering with Alt");
}
