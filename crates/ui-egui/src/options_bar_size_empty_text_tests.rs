//! #28401: Enter over the emptied font size takes 0.01 pt and over the Line tool's emptied W takes 1 px, both with no
//! alert. Enter over an emptied H, and leaving any of these fields emptied, keep the value.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over an 800 x 600 document with a live 200 px long, 8 px thick line, the type size 50 pt.
fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [250, 300], "weight": 8})).unwrap();
    app.ui.tool_options.type_size = 50.0;
    app.sync_views();
    app.ui.tool = tool;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(2400.0, 300.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Empties the field named `label` (its caption's colon aside) and ends the edit with `end`.
fn empty(h: &mut H, label: &str, end: Key) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.key_press(Key::Backspace);
    h.run_steps(1);
    h.key_press(end);
    h.run_steps(4);
}

/// The live line's length and thickness.
fn line(h: &H) -> (f64, f64) {
    let doc = h.state().session.active().unwrap();
    match &doc.doc.layer(doc.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::Line { from, to, weight }) => ((to[0] - from[0]).hypot(to[1] - from[1]), *weight),
            other => panic!("a live line, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= 1e-6 && (a.1 - b.1).abs() <= 1e-6
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn alerts(h: &H) -> usize {
    crate::dialogs::alerts::alerts(h.state()).len()
}

#[test]
fn enter_over_an_emptied_font_size_takes_the_smallest_and_leaving_it_keeps_the_size() {
    for (end, want) in [(Key::Enter, 0.01), (Key::Tab, 50.0)] {
        let mut h = bar(Tool::Type);
        empty(&mut h, "Set font size", end);
        assert_eq!(h.state().ui.tool_options.type_size, want, "{end:?}");
        assert_eq!(alerts(&h), 0, "{end:?}: no alert");
    }
}

#[test]
fn enter_over_an_emptied_w_makes_the_line_one_pixel_long_in_one_undo_step() {
    let mut h = bar(Tool::Line);
    let (before, states) = (line(&h), steps(&h));
    empty(&mut h, "W", Key::Enter);
    assert!(near(line(&h), (1.0, before.1)), "{:?}: 1 px long, as thick as before", line(&h));
    assert_eq!((steps(&h), alerts(&h)), (states + 1, 0), "one step, no alert");
    h.state_mut().session.undo();
    h.run_steps(2);
    assert!(near(line(&h), before), "{:?}: one undo brings the length back", line(&h));
}

#[test]
fn an_emptied_h_and_a_w_left_emptied_keep_the_line() {
    for (label, end) in [("H", Key::Enter), ("H", Key::Tab), ("W", Key::Tab)] {
        let mut h = bar(Tool::Line);
        let (before, states) = (line(&h), steps(&h));
        empty(&mut h, label, end);
        assert_eq!(line(&h), before, "{label}, {end:?}");
        assert_eq!((steps(&h), alerts(&h)), (states, 0), "{label}, {end:?}: no step, no alert");
    }
}
